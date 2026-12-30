//! The audio player of the media viewer: the file's waveform (click or drag to
//! seek, the played part in the accent), play/pause, back/forward 10 s, the
//! time and the volume. Space plays and pauses, ← / → seek 5 s, M mutes.
//! The volume carries over to the next file played in this session.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use glint_media::audio::{AudioPlayer, Waveform};
use glint_platform::num::saturate;
use glint_ui::Says as _;
use glint_ui::{IconButton, IconName, icon};
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, canvas, div, fill, point, px, size,
};

use super::MediaItem;

/// The session's volume (f32 bits) and mute, shared by every audio and video tab.
static VOLUME: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
static MUTED: AtomicBool = AtomicBool::new(false);

pub(super) fn session_volume() -> (f32, bool) {
    (
        f32::from_bits(VOLUME.load(Ordering::Relaxed)),
        MUTED.load(Ordering::Relaxed),
    )
}

pub(super) fn remember_volume(volume: f32, muted: bool) {
    VOLUME.store(volume.to_bits(), Ordering::Relaxed);
    MUTED.store(muted, Ordering::Relaxed);
}

/// Width of a waveform bar and the step between bars.
const BAR: f32 = 2.;
const BAR_STEP: f32 = 3.5;
const WAVE_HEIGHT: f32 = 96.;
/// A click on ⟲ / ⟳ jumps this far; ← / → half of it.
const SKIP: Duration = Duration::from_secs(10);

/// What a drag started on keeps adjusting until the button is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Drag {
    Seek,
    Volume,
}

pub(super) struct AudioState {
    pub(super) player: Result<AudioPlayer, SharedString>,
    waveform: Option<Arc<Waveform>>,
    /// Why playback failed (no output device, …).
    error: Option<SharedString>,
    wave_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) drag: Option<Drag>,
    /// The waveform position under the mouse (0–1).
    hover: Option<f32>,
    _waveform_task: Option<Task<()>>,
}

impl AudioState {
    pub(super) fn new(path: &Path, cx: &mut Context<MediaItem>) -> Self {
        let player = AudioPlayer::open(path).map(|mut player| {
            let (volume, muted) = session_volume();
            player.set_volume(volume);
            player.set_muted(muted);
            player
        });
        let task = player.is_ok().then(|| {
            let path = path.to_path_buf();
            let measured = cx.background_spawn(async move { glint_media::audio::waveform(&path) });
            cx.spawn(async move |this, cx| {
                let result = measured.await;
                this.update(cx, |this, cx| {
                    let Some(audio) = this.audio.as_mut() else {
                        return;
                    };
                    match result {
                        Ok(waveform) => {
                            if let Ok(player) = &mut audio.player {
                                player.set_duration(waveform.duration);
                            }
                            audio.waveform = Some(Arc::new(waveform));
                        }
                        Err(error) => log::warn!("waveform: {error}"),
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        Self {
            player: player.map_err(|error| error.to_string().into()),
            waveform: None,
            error: None,
            wave_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            drag: None,
            hover: None,
            _waveform_task: task,
        }
    }

    /// The format line of the toolbar: "3:15 · 44.1 kHz · Stereo".
    pub(super) fn details(&self) -> Vec<String> {
        let Ok(player) = &self.player else {
            return Vec::new();
        };
        let info = player.info();
        let mut parts = Vec::new();
        if let Some(duration) = player.duration() {
            parts.push(format_time(duration));
        }
        let khz = info.sample_rate as f32 / 1000.;
        parts.push(if khz.fract() == 0. {
            format!("{khz:.0} kHz")
        } else {
            format!("{khz:.1} kHz")
        });
        parts.push(match info.channels {
            1 => "Mono".to_string(),
            2 => "Stereo".to_string(),
            n => format!("{n} channels"),
        });
        parts
    }
}

/// "m:ss", or "h:mm:ss" from an hour.
pub(super) fn format_time(time: Duration) -> String {
    let total = time.as_secs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Where `x` falls across `bounds`, 0–1.
fn fraction(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0.;
    }
    (f32::from(x - bounds.origin.x) / width).clamp(0., 1.)
}

impl MediaItem {
    /// A playable audio file's playhead and length (the length once measured or
    /// read from the file).
    pub fn audio_position(&self) -> Option<(Duration, Option<Duration>)> {
        let player = self.audio.as_ref()?.player.as_ref().ok()?;
        Some((player.position(), player.duration()))
    }

    /// Whether the waveform has been measured.
    pub fn has_waveform(&self) -> bool {
        self.audio.as_ref().is_some_and(|a| a.waveform.is_some())
    }

    fn audio_player(&mut self) -> Option<&mut AudioPlayer> {
        self.audio.as_mut()?.player.as_mut().ok()
    }

    pub(super) fn toggle_audio(&mut self, cx: &mut Context<Self>) {
        let Some(audio) = self.audio.as_mut() else {
            return;
        };
        if let Ok(player) = &mut audio.player {
            audio.error = player.toggle().err().map(|e| e.to_string().into());
        }
        cx.notify();
    }

    fn skip_audio(&mut self, forward: bool, by: Duration, cx: &mut Context<Self>) {
        if let Some(player) = self.audio_player() {
            let now = player.position();
            player.seek(if forward {
                now + by
            } else {
                now.saturating_sub(by)
            });
        }
        cx.notify();
    }

    fn seek_audio_to(&mut self, at: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.audio_player()
            && let Some(duration) = player.duration()
        {
            player.seek(duration.mul_f32(at.clamp(0., 1.)));
        }
        cx.notify();
    }

    fn set_audio_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.audio_player() {
            player.set_volume(volume);
            // Dragging the volume up unmutes, as in a browser's player.
            if volume > 0. {
                player.set_muted(false);
            }
            remember_volume(player.volume(), player.muted());
        }
        cx.notify();
    }

    fn toggle_audio_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.audio_player() {
            let muted = !player.muted();
            player.set_muted(muted);
            remember_volume(player.volume(), muted);
        }
        cx.notify();
    }

    /// Continues a drag started on the waveform or the volume bar (the whole tab
    /// listens, so the drag goes on past the control's edges).
    pub(super) fn audio_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(audio) = self.audio.as_ref() else {
            return;
        };
        let Some(drag) = audio.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.audio_drag_end(cx);
            return;
        }
        match drag {
            Drag::Seek => {
                let at = fraction(audio.wave_bounds.get(), event.position.x);
                self.seek_audio_to(at, cx);
            }
            Drag::Volume => {
                let at = fraction(audio.volume_bounds.get(), event.position.x);
                self.set_audio_volume(at, cx);
            }
        }
    }

    pub(super) fn audio_drag_end(&mut self, cx: &mut Context<Self>) {
        if let Some(audio) = self.audio.as_mut()
            && audio.drag.take().is_some()
        {
            cx.notify();
        }
    }

    /// Space, ← / →, M while the tab has focus.
    pub(super) fn audio_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if self.audio.is_none() || m.control || m.alt || m.platform || m.function {
            return false;
        }
        match keystroke.key.as_str() {
            "space" if !m.shift => self.toggle_audio(cx),
            "left" => self.skip_audio(false, SKIP / 2, cx),
            "right" => self.skip_audio(true, SKIP / 2, cx),
            "m" if !m.shift => self.toggle_audio_mute(cx),
            _ => return false,
        }
        true
    }

    pub(super) fn render_audio(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(audio) = self.audio.as_ref() else {
            return div().into_any_element();
        };
        let player = match &audio.player {
            Ok(player) => player,
            Err(error) => {
                return glint_ui::EmptyState::new("Cannot play this file")
                    .icon(IconName::Music)
                    .description(error.clone())
                    .into_any_element();
            }
        };
        let playing = player.is_playing();
        if playing || audio.drag.is_some() {
            // The playhead and the time move every frame while playing.
            window.request_animation_frame();
        }
        let position = player.position();
        let duration = player.duration();
        let played = duration.filter(|d| !d.is_zero()).map_or(0., |d| {
            (position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
        });
        let (volume, muted) = (player.volume(), player.muted());
        let ended = player.ended();

        // ---- waveform ----
        let waveform = audio.waveform.clone();
        let hover = audio.hover;
        let wave_bounds = audio.wave_bounds.clone();
        let (played_color, base_color, hover_color) = (
            t.accent.primary,
            t.text.faint.opacity(0.45),
            t.accent.primary.opacity(0.45),
        );
        let wave = canvas(
            move |bounds, _, _| wave_bounds.set(bounds),
            move |bounds, _, window, _| {
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                let count =
                    saturate::<usize>(((width + BAR_STEP - BAR) / BAR_STEP).floor().max(1.));
                let bars = waveform.as_ref().map(|w| w.bars(count));
                let middle = f32::from(bounds.origin.y) + height / 2.;
                for i in 0..count {
                    // Square root lifts quiet passages so they stay visible.
                    let level = bars.as_ref().map_or(0., |bars| bars[i].sqrt());
                    let bar_height = (level * height).max(2.);
                    let at = (i as f32 + 0.5) / count as f32;
                    let color = if at <= played {
                        played_color
                    } else if hover.is_some_and(|hover| at <= hover) {
                        hover_color
                    } else {
                        base_color
                    };
                    let origin = point(
                        bounds.origin.x + px(i as f32 * BAR_STEP),
                        px(middle - bar_height / 2.),
                    );
                    window.paint_quad(
                        fill(Bounds::new(origin, size(px(BAR), px(bar_height))), color)
                            .corner_radii(px(BAR / 2.)),
                    );
                }
            },
        )
        .size_full();
        let wave = div()
            .id("audio-waveform")
            .relative()
            .w_full()
            .h(px(WAVE_HEIGHT))
            .cursor_pointer()
            .child(wave)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    let Some(audio) = this.audio.as_mut() else {
                        return;
                    };
                    audio.drag = Some(Drag::Seek);
                    let at = fraction(audio.wave_bounds.get(), event.position.x);
                    this.seek_audio_to(at, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(audio) = this.audio.as_mut() {
                    let bounds = audio.wave_bounds.get();
                    let inside = bounds.contains(&event.position);
                    audio.hover = inside.then(|| fraction(bounds, event.position.x));
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && let Some(audio) = this.audio.as_mut() {
                    audio.hover = None;
                    cx.notify();
                }
            }));

        let hover_time = hover
            .zip(duration)
            .map(|(at, d)| format_time(d.mul_f32(at)));
        let times = div()
            .flex()
            .justify_between()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(div().child(format_time(position)))
            .when_some(hover_time, |row, time| {
                row.child(div().text_color(t.accent.primary).child(time))
            })
            .child(div().child(duration.map_or("–:––".to_string(), format_time)));

        // ---- transport ----
        // Kit's primary button, round and as big as the player's centre.
        let play = glint_kit::button::Button::new("audio-play")
            .size(glint_kit::button::ButtonSize::Icon)
            .primary()
            .w(px(44.))
            .h(px(44.))
            .rounded(px(22.))
            .says(if playing {
                "Pause (Space)"
            } else {
                "Play (Space)"
            })
            .icon(if playing {
                IconName::Pause
            } else if ended {
                IconName::RotateCcw
            } else {
                IconName::Play
            })
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.toggle_audio(cx);
            }));
        let back = IconButton::new("audio-back", IconName::RotateCcw)
            .size(glint_ui::IconButtonSize::Large)
            .tooltip("Back 10 Seconds (←: 5 s)")
            .on_click(cx.listener(|this, _, _, cx| this.skip_audio(false, SKIP, cx)));
        let forward = IconButton::new("audio-forward", IconName::RotateCw)
            .size(glint_ui::IconButtonSize::Large)
            .tooltip("Forward 10 Seconds (→: 5 s)")
            .on_click(cx.listener(|this, _, _, cx| this.skip_audio(true, SKIP, cx)));

        // ---- volume ----
        let shown_volume = if muted { 0. } else { volume };
        let volume_icon = if muted || volume == 0. {
            IconName::VolumeX
        } else if volume < 0.5 {
            IconName::Volume1
        } else {
            IconName::Volume2
        };
        let mute = IconButton::new("audio-mute", volume_icon)
            .size(glint_ui::IconButtonSize::Large)
            .tooltip(if muted { "Unmute (M)" } else { "Mute (M)" })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_audio_mute(cx)));
        let volume_bounds = audio.volume_bounds.clone();
        let (track, level) = (t.border.strong, t.text.secondary);
        let volume_bar = div()
            .id("audio-volume")
            .relative()
            .flex_none()
            .w(px(88.))
            .h(px(20.))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| volume_bounds.set(bounds),
                    move |bounds, _, window, _| {
                        let middle = bounds.center().y;
                        let track_bounds = Bounds::new(
                            point(bounds.origin.x, middle - px(2.)),
                            size(bounds.size.width, px(4.)),
                        );
                        window.paint_quad(fill(track_bounds, track).corner_radii(px(2.)));
                        let filled = bounds.size.width * shown_volume;
                        window.paint_quad(
                            fill(
                                Bounds::new(track_bounds.origin, size(filled, px(4.))),
                                level,
                            )
                            .corner_radii(px(2.)),
                        );
                        let knob = px(12.);
                        let center = point(bounds.origin.x + filled, middle);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(center.x - knob / 2., center.y - knob / 2.),
                                    size(knob, knob),
                                ),
                                level,
                            )
                            .corner_radii(knob / 2.),
                        );
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    let Some(audio) = this.audio.as_mut() else {
                        return;
                    };
                    audio.drag = Some(Drag::Volume);
                    let at = fraction(audio.volume_bounds.get(), event.position.x);
                    this.set_audio_volume(at, cx);
                }),
            );

        let file_name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let card = glint_ui::Card::new("media-audio-card")
            .gap(px(14.))
            .max_w(px(760.))
            .p(px(20.))
            .bg(t.surface.panel)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .rounded(t.radius.md)
                            .bg(t.accent.soft)
                            .child(icon(IconName::Music, px(18.), t.accent.primary)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_color(t.text.primary)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.font.ui_size_sm)
                                    .text_color(t.text.faint)
                                    .child(self.info(None)),
                            ),
                    ),
            )
            .child(div().flex().flex_col().gap(px(6.)).child(wave).child(times))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(back)
                    .child(play)
                    .child(forward)
                    .child(div().flex_1())
                    .child(mute)
                    .child(volume_bar),
            )
            .when_some(audio.error.clone(), |card, error| {
                card.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(error),
                )
            });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(32.))
            .bg(t.surface.editor)
            .child(card)
            .into_any_element()
    }
}

use gpui_kit::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(format_time(Duration::ZERO), "0:00");
        assert_eq!(format_time(Duration::from_millis(65_900)), "1:05");
        assert_eq!(format_time(Duration::from_secs(3 * 3600 + 7)), "3:00:07");
    }
}
