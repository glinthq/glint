//! Esc closes the topmost modal or popup, wherever the keyboard is.
//!
//! The owner's rule: every modal, dialog, popover, menu, picker and popup closes on
//! Esc. A layer that takes the keyboard (a picker, a kit menu or popover) gets Esc
//! through its own key binding. A layer that does not take it, such as a title-bar
//! menu opened by a button that leaves the keyboard in the editor, would never see
//! Esc that way: the editor's own Esc binding sits deeper in the focus path, handles
//! the key and stops it. A dialog whose card holds the focus has the same problem
//! when its own Esc handler listens only to a text field.
//!
//! So each layer that can be open while the keyboard is elsewhere registers here
//! with [`register`]. Glint looks at every Esc before any key binding sees it (a
//! GPUI keystroke interceptor) and asks the window's layers, newest first, to close
//! the topmost one they have open. The first that closes something ends the key
//! press. When none is open, Esc goes on as it always did.
//!
//! The exception is a layer that has the keyboard and handles Esc itself (a kit
//! menu, popover or a Glint picker, see [`OWN_ESCAPE_CONTEXTS`]). It sits on top of
//! everything else, so Esc is left to it.
//!
//! Layers register when they are made: a dialog entity when it opens (it is newer,
//! so it is asked first), an owner of menus (a pane, the workspace) once, when it is
//! made. A registration ends by itself when its entity is dropped.

use std::rc::Rc;

use gpui_kit::{
    AnyWindowHandle, App, Context, Global, KeystrokeEvent, WeakEntity, Window, WindowId,
};

/// Key contexts whose element handles Esc itself while it has the keyboard: the
/// kit's menus, popovers and open lists of a select, and Glint's pickers. While the focus is inside one of
/// them, Esc is left to its own binding.
pub const OWN_ESCAPE_CONTEXTS: &[&str] = &[
    glint_kit::menu::KEY_CONTEXT,
    "PopoverContent",
    glint_kit::select::LIST_CONTEXT,
    crate::picker::KEY_CONTEXT,
];

/// One registered layer: closes what it has open and says whether it closed
/// anything; `None` once its entity is gone.
type Closer = Rc<dyn Fn(&mut Window, &mut App) -> Option<bool>>;

struct Layer {
    window: WindowId,
    /// Whether its entity still exists.
    alive: Box<dyn Fn() -> bool>,
    close: Closer,
}

/// The registered layers of every window, oldest first.
#[derive(Default)]
struct Layers {
    layers: Vec<Layer>,
    installed: bool,
}

impl Global for Layers {}

/// Registers `entity` (a weak handle, so a view can register itself while it is
/// being made) as a layer that Esc closes in `window`.
///
/// `close` closes the topmost thing the entity has open (a menu, a dialog) and
/// returns `true`, or returns `false` when nothing of its is open, and then the
/// next older layer is asked. Call it when the entity is made; it ends when the
/// entity is dropped.
pub fn register<T: 'static>(
    entity: WeakEntity<T>,
    window: &Window,
    cx: &mut App,
    close: impl Fn(&mut T, &mut Window, &mut Context<T>) -> bool + 'static,
) {
    install(cx);
    prune(cx);
    let weak = entity;
    let probe = weak.clone();
    let close = Rc::new(close);
    let closer: Closer = Rc::new(move |window, cx| {
        let entity = weak.upgrade()?;
        let close = close.clone();
        Some(entity.update(cx, |this, cx| close(this, window, cx)))
    });
    cx.default_global::<Layers>().layers.push(Layer {
        window: window.window_handle().window_id(),
        alive: Box::new(move || probe.upgrade().is_some()),
        close: closer,
    });
}

/// Whether the keyboard is in a menu, popover or picker that is open (one of
/// [`OWN_ESCAPE_CONTEXTS`]). Opening one moves the focus into it, and the island it
/// was opened from must not take that as the person turning to that island.
pub fn focus_is_in_popup(window: &Window) -> bool {
    window.context_stack().iter().any(|context| {
        OWN_ESCAPE_CONTEXTS
            .iter()
            .any(|name| context.contains(name))
    })
}

/// Whether `event` is a bare Esc.
fn is_escape(event: &KeystrokeEvent) -> bool {
    event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
}

/// Whether the keyboard is in an element that handles Esc itself.
fn focus_handles_escape(event: &KeystrokeEvent) -> bool {
    event.context_stack.iter().any(|context| {
        OWN_ESCAPE_CONTEXTS
            .iter()
            .any(|name| context.contains(name))
    })
}

/// Puts the interceptor in place once per application.
fn install(cx: &mut App) {
    if cx.default_global::<Layers>().installed {
        return;
    }
    cx.global_mut::<Layers>().installed = true;
    cx.intercept_keystrokes(|event, window, cx| {
        if !is_escape(event) || focus_handles_escape(event) {
            return;
        }
        if close_topmost(window.window_handle(), window, cx) {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Asks the window's layers, newest first, to close their topmost one, and
/// forgets the layers whose entity is gone. Returns whether one closed.
pub fn close_topmost(handle: AnyWindowHandle, window: &mut Window, cx: &mut App) -> bool {
    let id = handle.window_id();
    let closers: Vec<Closer> = match cx.try_global::<Layers>() {
        Some(layers) => layers
            .layers
            .iter()
            .rev()
            .filter(|layer| layer.window == id)
            .map(|layer| layer.close.clone())
            .collect(),
        None => return false,
    };
    let closed = closers
        .into_iter()
        .any(|close| close(window, cx) == Some(true));
    prune(cx);
    closed
}

/// Forgets the layers whose entity was dropped.
fn prune(cx: &mut App) {
    cx.default_global::<Layers>()
        .layers
        .retain(|layer| (layer.alive)());
}
