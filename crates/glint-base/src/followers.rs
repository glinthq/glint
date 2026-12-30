//! What follows a change in a lower module. The module where something changes does not know the
//! ones above it that act on it: it calls [`Followers`], which `glint_app::app::init` fills. The
//! settings have hooks of their own ([`crate::config::Hooks`]).

use gpui_kit::{App, Global};

/// A step to run after a change.
pub type Then = fn(&mut App);

/// The steps, by what changed. Without them (a unit test) a change stays where it is.
#[derive(Clone, Copy)]
pub struct Followers {
    /// The interface's language, before the windows are drawn again.
    pub language: Then,
    /// Which of Glint's extensions are installed and on.
    pub extensions: Then,
    /// What the extensions' code may be asked: one is going, or came back.
    pub extension_code: Then,
    /// Glint's extensions were read, after everything else followed.
    pub extensions_read: Then,
    /// The list of the extension store.
    pub store_index: Then,
    /// Which MCP servers' addresses are signed in to.
    pub sign_ins: Then,
}

impl Global for Followers {}

/// Runs the step `which` names.
pub fn tell(which: fn(&Followers) -> Then, cx: &mut App) {
    if let Some(then) = cx.try_global::<Followers>().map(which) {
        then(cx);
    }
}
