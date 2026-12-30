//! The video player of the media viewer. Frames come from `glint-video` as
//! CVPixelBuffers GPUI paints directly (no copy). The picture fills the tab above
//! the controls (letterboxed on black); a click plays or pauses. The controls bar
//! has the seek bar (hover previews the time, click or drag seeks), back/forward
//! 10 s, play/pause, the time, loop, mute + volume. Space, ← / → (5 s), M and L
//! work while the tab has focus.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_kit::button::{Button, ButtonSize};
use glint_ui::Says as _;
use glint_ui::{IconName, icon};
use glint_video::{Player, State};
use gpui_kit::{
    AnyElement, Bounds, Context, ElementId, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, size,
};

use super::MediaItem;
use super::audio::{Drag, format_time, remember_volume, session_volume};

const SKIP: Duration = Duration::from_secs(10);
/// After a seek or a load the next frame arrives asynchronously; poll this long.
const FRAME_WAIT: Duration = Duration::from_millis(600);

pub(super) struct VideoState {
    player: Result<Player, SharedString>,
    /// The frame painted last (kept while no newer one is ready).
    frame: Option<glint_video::Frame>,
    track_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) drag: Option<Drag>,
    hover: Option<f32>,
    /// Keep polling for frames until then (a seek while paused).
    poll_until: Option<Instant>,
    looping: bool,
}

impl VideoState {
    pub(super) fn new(path: &Path) -> Self {
        let player = Player::open(path).inspect(|player| {
            let (volume, muted) = session_volume();
            player.set_volume(volume);
            player.set_muted(muted);
        });
        Self {
            player: player.map_err(|error| error.to_string().into()),
            frame: None,
            track_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            drag: None,
            hover: None,
            poll_until: Some(Instant::now() + FRAME_WAIT),
            looping: false,
        }
    }

    /// Whether the file opened (it may still fail while loading).
    pub(super) fn playable(&self) -> bool {
        self.player
            .as_ref()
            .is_ok_and(|player| !matches!(player.state(), State::Failed(_)))
    }

    /// The format details of the toolbar: "1920 × 1080 · 0:42 · 30 fps · H.264 · AAC".
    pub(super) fn details(&self) -> (Option<(u32, u32)>, Vec<String>) {
        let Some(info) = self.player.as_ref().ok().and_then(Player::info) else {
            return (None, Vec::new());
        };
        let mut parts = vec![format_time(info.duration)];
        if info.frame_rate > 0. {
            let fps = info.frame_rate;
            parts.push(if (fps - fps.round()).abs() < 0.01 {
                format!("{fps:.0} fps")
            } else {
                format!("{fps:.2} fps")
            });
        }
        if !info.video_codec.is_empty() {
            parts.push(info.video_codec.clone());
        }
        if let Some(audio) = info.audio_codec.as_ref().filter(|c| !c.is_empty()) {
            parts.push(audio.clone());
        }
        (Some((info.width, info.height)), parts)
    }
}

/// The largest rectangle of `aspect` (width, height) centered in `bounds`.
fn contain(bounds: Bounds<Pixels>, (width, height): (u32, u32)) -> Bounds<Pixels> {
    let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    if width == 0 || height == 0 || bw <= 0. || bh <= 0. {
        return bounds;
    }
    let scale = (bw / width as f32).min(bh / height as f32);
    let (w, h) = (width as f32 * scale, height as f32 * scale);
    Bounds::new(
        point(
            bounds.origin.x + px((bw - w) / 2.),
            bounds.origin.y + px((bh - h) / 2.),
        ),
        size(px(w), px(h)),
    )
}

/// Paints `frame` stretched to `bounds` (the engine's frames already have the
/// display size; a stream that changes resolution still fills the box).
#[cfg(target_os = "macos")]
fn paint_frame(bounds: Bounds<Pixels>, frame: glint_video::Frame, window: &mut Window) {
    window.paint_surface(bounds, frame);
}

#[cfg(not(target_os = "macos"))]
fn paint_frame(_: Bounds<Pixels>, frame: glint_video::Frame, _: &mut Window) {
    match frame {}
}

/// A round, white icon button for the controls over the picture: kit's `Button` in the
/// player's own colors, white over any frame in either theme.
fn overlay_button(
    id: impl Into<ElementId>,
    name: IconName,
    tip: &'static str,
    active: Option<gpui_kit::Hsla>,
) -> Button {
    let white = gpui_kit::white();
    Button::new(id)
        .size(ButtonSize::Icon)
        .colors(gpui_kit::transparent_black(), white.opacity(0.14), white)
        .w(px(30.))
        .h(px(30.))
        .rounded(px(15.))
        .says(tip)
        .child(icon(name, px(16.), active.unwrap_or(white)))
}

fn fraction(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0.;
    }
    (f32::from(x - bounds.origin.x) / width).clamp(0., 1.)
}

impl MediaItem {
    /// A video's playhead and length, once it loaded.
    pub fn video_position(&self) -> Option<(Duration, Duration)> {
        let player = self.video.as_ref()?.player.as_ref().ok()?;
        Some((player.position(), player.info()?.duration))
    }

    fn video_player(&self) -> Option<&Player> {
        self.video.as_ref()?.player.as_ref().ok()
    }

    pub(super) fn toggle_video(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player() {
            if player.is_playing() {
                player.pause();
            } else {
                if player.ended() {
                    player.seek(Duration::ZERO);
                }
                player.play();
            }
        }
        cx.notify();
    }

    /// The frame at a new position arrives asynchronously: poll for it.
    fn await_video_frame(&mut self) {
        if let Some(video) = self.video.as_mut() {
            video.poll_until = Some(Instant::now() + FRAME_WAIT);
        }
    }

    fn skip_video(&mut self, forward: bool, by: Duration, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player() {
            let now = player.position();
            let to = if forward {
                now + by
            } else {
                now.saturating_sub(by)
            };
            let end = player.info().map_or(to, |info| info.duration);
            player.seek(to.min(end));
        }
        self.await_video_frame();
        cx.notify();
    }

    fn seek_video_to(&mut self, at: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player()
            && let Some(info) = player.info()
        {
            player.seek(info.duration.mul_f32(at.clamp(0., 1.)));
        }
        self.await_video_frame();
        cx.notify();
    }

    fn set_video_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player() {
            let volume = volume.clamp(0., 1.);
            player.set_volume(volume);
            if volume > 0. {
                player.set_muted(false);
            }
            remember_volume(volume, player.muted());
        }
        cx.notify();
    }

    fn toggle_video_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player() {
            let muted = !player.muted();
            player.set_muted(muted);
            remember_volume(player.volume(), muted);
        }
        cx.notify();
    }

    fn toggle_video_loop(&mut self, cx: &mut Context<Self>) {
        if let Some(video) = self.video.as_mut() {
            video.looping = !video.looping;
            if let Ok(player) = &video.player {
                player.set_looping(video.looping);
            }
        }
        cx.notify();
    }

    pub(super) fn video_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(video) = self.video.as_ref() else {
            return;
        };
        let Some(drag) = video.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.video_drag_end(cx);
            return;
        }
        match drag {
            Drag::Seek => {
                let at = fraction(video.track_bounds.get(), event.position.x);
                self.seek_video_to(at, cx);
            }
            Drag::Volume => {
                let at = fraction(video.volume_bounds.get(), event.position.x);
                self.set_video_volume(at, cx);
            }
        }
    }

    pub(super) fn video_drag_end(&mut self, cx: &mut Context<Self>) {
        if let Some(video) = self.video.as_mut()
            && video.drag.take().is_some()
        {
            cx.notify();
        }
    }

    pub(super) fn video_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if self.video.is_none() || m.control || m.alt || m.platform || m.function || m.shift {
            return false;
        }
        match keystroke.key.as_str() {
            "space" | "k" => self.toggle_video(cx),
            "left" => self.skip_video(false, SKIP / 2, cx),
            "right" => self.skip_video(true, SKIP / 2, cx),
            "m" => self.toggle_video_mute(cx),
            "l" => self.toggle_video_loop(cx),
            _ => return false,
        }
        true
    }

    pub(super) fn render_video(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(video) = self.video.as_mut() else {
            return div().into_any_element();
        };
        let player = match &mut video.player {
            Ok(player) => player,
            Err(error) => {
                return glint_ui::EmptyState::new("Cannot play this video")
                    .icon(IconName::Film)
                    .description(error.clone())
                    .into_any_element();
            }
        };
        match player.state() {
            State::Failed(error) => {
                return glint_ui::EmptyState::new("Cannot play this video")
                    .icon(IconName::Film)
                    .description(error)
                    .into_any_element();
            }
            State::Loading => {
                // Poll until the asset loaded.
                window.request_animation_frame();
            }
            State::Ready => {}
        }
        if let Some(frame) = player.frame() {
            video.frame = Some(frame);
        }
        let playing = player.is_playing();
        let ended = player.ended();
        let position = player.position();
        let duration = player.info().map(|info| info.duration);
        let (volume, muted) = (player.volume(), player.muted());
        let now = Instant::now();
        let awaiting = video.poll_until.is_some_and(|until| until > now);
        // Frames while playing, dragging, or awaiting one (load, seek).
        if playing || video.drag.is_some() || video.frame.is_none() || awaiting {
            window.request_animation_frame();
        }
        let played = duration.filter(|d| !d.is_zero()).map_or(0., |d| {
            (position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
        });
        let hover = video.hover;
        let display = player.info().map(|info| (info.width, info.height));

        let frame = video.frame.clone();
        let loading = video.frame.is_none();
        let picture = div()
            .id("video-picture")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        if let Some(frame) = frame {
                            let aspect = display.unwrap_or((16, 9));
                            paint_frame(contain(bounds, aspect), frame, window);
                        }
                    },
                )
                .size_full(),
            )
            .when(loading, |picture| {
                picture.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.text.muted)
                        .child("Loading…"),
                )
            })
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.toggle_video(cx);
            }));

        // ---- seek bar ----
        let track_bounds = video.track_bounds.clone();
        let (track, played_color, hover_color) = (
            gpui_kit::white().opacity(0.25),
            t.accent.primary,
            gpui_kit::white().opacity(0.45),
        );
        let seek = div()
            .id("video-seek")
            .relative()
            .w_full()
            .h(px(16.))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| track_bounds.set(bounds),
                    move |bounds, _, window, _| {
                        let thick = if hover.is_some() { px(6.) } else { px(4.) };
                        let middle = bounds.center().y;
                        let bar = |from: f32, to: f32| {
                            Bounds::new(
                                point(
                                    bounds.origin.x + bounds.size.width * from,
                                    middle - thick / 2.,
                                ),
                                size(bounds.size.width * (to - from).max(0.), thick),
                            )
                        };
                        window.paint_quad(fill(bar(0., 1.), track).corner_radii(thick / 2.));
                        if let Some(hover) = hover.filter(|h| *h > played) {
                            window.paint_quad(
                                fill(bar(0., hover), hover_color).corner_radii(thick / 2.),
                            );
                        }
                        window.paint_quad(
                            fill(bar(0., played), played_color).corner_radii(thick / 2.),
                        );
                        let knob = px(12.);
                        let x = bounds.origin.x + bounds.size.width * played;
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x - knob / 2., middle - knob / 2.),
                                    size(knob, knob),
                                ),
                                played_color,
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
                    let Some(video) = this.video.as_mut() else {
                        return;
                    };
                    video.drag = Some(Drag::Seek);
                    let at = fraction(video.track_bounds.get(), event.position.x);
                    this.seek_video_to(at, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(video) = this.video.as_mut() {
                    let bounds = video.track_bounds.get();
                    video.hover = bounds
                        .contains(&event.position)
                        .then(|| fraction(bounds, event.position.x));
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && let Some(video) = this.video.as_mut() {
                    video.hover = None;
                    cx.notify();
                }
            }));

        // ---- buttons ----
        let on_dark = gpui_kit::white();
        let play_icon = if playing {
            IconName::Pause
        } else if ended {
            IconName::RotateCcw
        } else {
            IconName::Play
        };
        let play = overlay_button(
            "video-play",
            play_icon,
            if playing {
                "Pause (Space)"
            } else {
                "Play (Space)"
            },
            None,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.toggle_video(cx);
        }));
        let back = overlay_button(
            "video-back",
            IconName::RotateCcw,
            "Back 10 Seconds (←: 5 s)",
            None,
        )
        .on_click(cx.listener(|this, _, _, cx| this.skip_video(false, SKIP, cx)));
        let forward = overlay_button(
            "video-forward",
            IconName::RotateCw,
            "Forward 10 Seconds (→: 5 s)",
            None,
        )
        .on_click(cx.listener(|this, _, _, cx| this.skip_video(true, SKIP, cx)));
        let looping = video.looping;
        let repeat = overlay_button(
            "video-loop",
            IconName::Repeat,
            "Loop (L)",
            looping.then_some(t.accent.primary),
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_video_loop(cx)));
        let volume_icon = if muted || volume == 0. {
            IconName::VolumeX
        } else if volume < 0.5 {
            IconName::Volume1
        } else {
            IconName::Volume2
        };
        let mute = overlay_button(
            "video-mute",
            volume_icon,
            if muted { "Unmute (M)" } else { "Mute (M)" },
            None,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_video_mute(cx)));
        let shown_volume = if muted { 0. } else { volume };
        let volume_bounds = video.volume_bounds.clone();
        let volume_bar = div()
            .id("video-volume")
            .relative()
            .flex_none()
            .w(px(72.))
            .h(px(16.))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| volume_bounds.set(bounds),
                    move |bounds, _, window, _| {
                        let middle = bounds.center().y;
                        let line = Bounds::new(
                            point(bounds.origin.x, middle - px(2.)),
                            size(bounds.size.width, px(4.)),
                        );
                        window.paint_quad(fill(line, track).corner_radii(px(2.)));
                        let filled = bounds.size.width * shown_volume;
                        window.paint_quad(
                            fill(Bounds::new(line.origin, size(filled, px(4.))), on_dark)
                                .corner_radii(px(2.)),
                        );
                        let knob = px(10.);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(bounds.origin.x + filled - knob / 2., middle - knob / 2.),
                                    size(knob, knob),
                                ),
                                on_dark,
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
                    let Some(video) = this.video.as_mut() else {
                        return;
                    };
                    video.drag = Some(Drag::Volume);
                    let at = fraction(video.volume_bounds.get(), event.position.x);
                    this.set_video_volume(at, cx);
                }),
            );
        let hover_time = hover
            .zip(duration)
            .map(|(at, d)| format_time(d.mul_f32(at)));
        let time = format!(
            "{} / {}",
            format_time(position),
            duration.map_or("–:––".to_string(), format_time)
        );

        let controls = div()
            .id("video-controls")
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .px(px(16.))
            .pt(px(6.))
            .pb(px(10.))
            .border_t_1()
            .border_color(gpui_kit::white().opacity(0.08))
            .text_color(on_dark)
            .text_size(t.font.ui_size_sm)
            .child(seek)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(back)
                    .child(play)
                    .child(forward)
                    .child(div().ml(px(8.)).child(time))
                    .when_some(hover_time, |row, at| {
                        row.child(div().ml(px(8.)).text_color(t.accent.secondary).child(at))
                    })
                    .child(div().flex_1())
                    .child(repeat)
                    .child(mute)
                    .child(volume_bar),
            );

        div()
            .id("video-view")
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(gpui_kit::black())
            .child(picture)
            .child(controls)
            .into_any_element()
    }
}
