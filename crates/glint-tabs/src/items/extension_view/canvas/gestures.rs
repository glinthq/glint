//! A middle-button or Space drag is the camera's. Every other left drag
//! belongs to the guest, even on an empty part of the picture.

use glint_extension_host::{Button, Cursor, Event, Phase, Pointer};
use glint_platform::num::saturate;
use gpui_kit::{
    Context, CursorStyle, DispatchPhase, Hitbox, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point,
    ScrollEvent, WeakEntity, Window, px,
};

use super::super::toolbar;
use super::{Canvas, ExtensionView, Zoom};

pub(super) fn cursor(value: Cursor) -> CursorStyle {
    match value {
        Cursor::Default => CursorStyle::Arrow,
        Cursor::Pointer => CursorStyle::PointingHand,
        Cursor::Move | Cursor::Grab => CursorStyle::OpenHand,
        Cursor::Grabbing => CursorStyle::ClosedHand,
        Cursor::Text => CursorStyle::IBeam,
        Cursor::Crosshair => CursorStyle::Crosshair,
        Cursor::ResizeEw => CursorStyle::ResizeLeftRight,
        Cursor::ResizeNs => CursorStyle::ResizeUpDown,
        Cursor::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        Cursor::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Drawing,
    Camera(MouseButton, Point<Pixels>),
}

impl Drag {
    fn button(self) -> MouseButton {
        match self {
            Self::Drawing => MouseButton::Left,
            Self::Camera(button, _) => button,
        }
    }
}

impl Canvas {
    pub(super) fn pointer(&self) -> CursorStyle {
        match self.drag {
            Some(Drag::Camera(..)) => CursorStyle::ClosedHand,
            None if self.space => CursorStyle::OpenHand,
            _ => self.cursor,
        }
    }

    fn pointer_event(
        &self,
        phase: Phase,
        button: Button,
        position: Point<Pixels>,
        m: Modifiers,
        clicks: usize,
    ) -> Event {
        let local = position - self.viewport.get().origin;
        let (x, y) = self.camera.drawing(local.x.into(), local.y.into());
        Event::Pointer(Pointer {
            phase,
            button,
            x,
            y,
            shift: m.shift,
            alt: m.alt,
            command: m.platform,
            control: m.control,
            clicks: saturate(clicks),
            units_per_pixel: self.camera.scale.recip(),
        })
    }
}

impl ExtensionView {
    /// Closes the field first. With no field the guest cancels the current
    /// gesture, or clears its selection if no gesture is under way.
    pub fn cancel_canvas(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        let dragging = edit.canvas.drag.take().is_some();
        edit.canvas.space = false;
        if edit.canvas.style_open && !dragging {
            edit.canvas.style_open = false;
        } else if self.field_open() {
            self.end_typing(cx);
        } else if !dragging
            && let Some(action) = self.view.actions.iter().flatten().find(|a| {
                a.key
                    .iter()
                    .chain(&a.alternate_keys)
                    .any(|key| key == "escape")
                    && glint_base::config::key_for_command(&a.id, cx).is_none()
                    && self.action_enabled(&a.id, cx)
            })
        {
            // Between clicks the finished vertices can be a complete path.
            // A lost pointer during a drag must still discard the preview.
            self.send_event(Event::Action(action.id.clone()), cx);
        } else {
            self.send_event(Event::Cancelled, cx);
        }
        cx.notify();
    }

    pub(super) fn lost_focus(&mut self, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.editing {
            edit.canvas.space = false;
            if edit.canvas.drag.is_some() || self.field_open() {
                self.cancel_canvas(cx);
            }
            cx.notify();
        }
    }

    pub(in super::super) fn canvas_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trouble.is_some() || !self.focus_handle.is_focused(window) {
            return;
        }
        let Some(edit) = &mut self.editing else {
            return;
        };
        let key = &event.keystroke;
        match key.key.as_str() {
            "space" if key.modifiers == Modifiers::default() => edit.canvas.space = true,
            "escape" if key.modifiers == Modifiers::default() => self.cancel_canvas(cx),
            // The viewer's bare digits are also tool shortcuts in some
            // editable views. Let the view's action handler see them.
            digit @ ("0" | "1")
                if key.modifiers == Modifiers::default()
                    && self.view.actions.iter().flatten().any(|a| {
                        toolbar::claims_key(a, digit)
                            && glint_base::config::key_for_command(&a.id, cx).is_none()
                    }) =>
            {
                return;
            }
            _ if self.viewer.zoom_key(event) => {}
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub(in super::super) fn canvas_key_up(
        &mut self,
        event: &KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(edit) = &mut self.editing
            && event.keystroke.key == "space"
            && edit.canvas.space
        {
            edit.canvas.space = false;
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(event.button, MouseButton::Left | MouseButton::Middle) {
            return;
        }
        if self.field_open() {
            self.end_typing(cx);
        }
        let Some(edit) = &mut self.editing else {
            return;
        };
        let canvas = &mut edit.canvas;
        if canvas.drag.is_some() || canvas.camera.scale <= 0. {
            return;
        }
        self.focus_handle.focus(window, cx);
        if canvas.space || event.button == MouseButton::Middle {
            canvas.drag = Some(Drag::Camera(event.button, event.position));
        } else {
            canvas.drag = Some(Drag::Drawing);
            let pointer = canvas.pointer_event(
                Phase::Down,
                Button::Left,
                event.position,
                event.modifiers,
                event.click_count,
            );
            self.send_event(pointer, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn moved(&mut self, event: &MouseMoveEvent, hovered: bool, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        let canvas = &mut edit.canvas;
        if canvas.camera.scale <= 0. || canvas.field.is_some() {
            return;
        }
        if let Some(drag) = canvas.drag {
            if event.pressed_button != Some(drag.button()) {
                self.cancel_canvas(cx);
                return;
            }
            cx.stop_propagation();
            if let Drag::Camera(button, previous) = drag {
                let delta = event.position - previous;
                canvas.camera.pan(delta.x.into(), delta.y.into());
                canvas.drag = Some(Drag::Camera(button, event.position));
                cx.notify();
                return;
            }
        } else if !hovered || event.pressed_button.is_some() || canvas.space {
            return;
        }
        let button = if canvas.drag.is_some() {
            Button::Left
        } else {
            Button::None
        };
        let pointer = canvas.pointer_event(Phase::Move, button, event.position, event.modifiers, 0);
        self.send_event(pointer, cx);
    }

    fn release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        let canvas = &mut edit.canvas;
        if canvas.drag.map(Drag::button) != Some(event.button) {
            return;
        }
        if let Some(Drag::Drawing) = canvas.drag.take() {
            let pointer = canvas.pointer_event(
                Phase::Up,
                Button::Left,
                event.position,
                event.modifiers,
                event.click_count,
            );
            self.send_event(pointer, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }

    /// The viewer sets the limits and the step, the canvas determines
    /// which point stays fixed at the new scale.
    fn zoom_about(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.editing
            && let Zoom::Scale(scale) = self.viewer.zoom()
        {
            let canvas = &mut edit.canvas;
            if canvas.camera.scale > 0. {
                let at = position - canvas.viewport.get().origin;
                canvas
                    .camera
                    .zoom(f64::from(scale), at.x.into(), at.y.into());
                cx.notify();
            }
        }
    }
}

/// Listen at the window so a gesture can leave the canvas without losing
/// the release. Only the press and a move at rest need to hit the canvas.
pub(super) fn listen(view: WeakEntity<ExtensionView>, hitbox: Hitbox, window: &mut Window) {
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                view.update(cx, |this, cx| this.press(event, window, cx))
                    .ok();
            }
        }
    });
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let hovered = hitbox.is_hovered(window);
                view.update(cx, |this, cx| this.moved(event, hovered, cx))
                    .ok();
            }
        }
    });
    window.on_mouse_event({
        let view = view.clone();
        move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                view.update(cx, |this, cx| this.release(event, cx)).ok();
            }
        }
    });
    window.on_mouse_event({
        let view = view.clone();
        move |_: &MouseExitEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                view.update(cx, |this, cx| {
                    if this
                        .editing
                        .as_ref()
                        .is_some_and(|edit| edit.canvas.drag.is_some())
                    {
                        this.cancel_canvas(cx);
                    }
                })
                .ok();
            }
        }
    });
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                view.update(cx, |this, cx| {
                    if event.modifiers.platform || event.modifiers.control {
                        this.viewer.wheel_zoom(event, this.canvas_size());
                        this.zoom_about(event.position, cx);
                    } else if let Some(edit) = &mut this.editing
                        && edit.canvas.camera.scale > 0.
                    {
                        let delta = event.delta.pixel_delta(px(20.));
                        edit.canvas.camera.pan(delta.x.into(), delta.y.into());
                        cx.notify();
                    }
                })
                .ok();
                cx.stop_propagation();
            }
        }
    });
    window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
            view.update(cx, |this, cx| {
                this.viewer.pinch(event, this.canvas_size());
                this.zoom_about(event.position, cx);
            })
            .ok();
            cx.stop_propagation();
        }
    });
}
