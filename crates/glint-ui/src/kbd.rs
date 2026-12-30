//! Keyboard shortcut chips.
//!
//! Keystrokes use GPUI/VS Code syntax (`"cmd-shift-p"`, `"enter"`, chords
//! separated by spaces: `"cmd-k cmd-s"`). Each platform writes them its way: macOS
//! with symbols in the system order ⌃⌥⇧⌘, Windows and Linux in words
//! (`Ctrl+Shift+P`). The chips follow the application's platform
//! ([`glint_theme::platform`]).
//!
//! A shortcut written in the interface's own code, rather than taken from the
//! keymap, names the everyday modifier `secondary`: ⌘ on macOS, Ctrl elsewhere.
//! `cmd` always means the ⌘ key itself (the Windows / Super key off macOS).
//!
//! ```
//! use glint_ui::{Kbd, KeyChord, KeyStyle, format_keystroke, resolve_keys};
//! let enter = Kbd::keystroke("secondary-enter"); // "⌘↵" on macOS, "Ctrl+Enter" elsewhere
//! let chord = KeyChord::new("cmd-shift-g");      // one chip per key: "⇧" "⌘" "G"
//! let esc = Kbd::new("esc");                     // a literal label
//! assert_eq!(chord.len(), 3);
//! assert_eq!(format_keystroke("cmd-shift-p", KeyStyle::Mac), "⇧⌘P");
//! assert_eq!(format_keystroke("ctrl-shift-p", KeyStyle::Windows), "Ctrl+Shift+P");
//! assert_eq!(format_keystroke("secondary-s", KeyStyle::Linux), "Ctrl+S");
//! assert_eq!(resolve_keys("secondary-enter", KeyStyle::Mac), "cmd-enter");
//! assert_eq!(resolve_keys("secondary-enter", KeyStyle::Windows), "ctrl-enter");
//! # let _ = (enter, esc);
//! ```

use glint_kit::kbd as kit;
use glint_theme::Platform;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, prelude::FluentBuilder as _,
};
use smallvec::SmallVec;

/// How keystrokes are spelled: as a platform spells them (macOS symbols `⇧⌘P`;
/// Windows and Linux words `Ctrl+Shift+P`, with `Win` or `Super` for the logo key).
pub type KeyStyle = Platform;

#[derive(Default)]
struct Modifiers {
    ctrl: bool,
    alt: bool,
    shift: bool,
    /// The ⌘ key, or the Windows / Super key.
    logo: bool,
    function: bool,
}

/// Splits one keystroke into its modifiers and its key, resolving `secondary` for
/// `style` (⌘ on macOS, Ctrl elsewhere).
fn split(keystroke: &str, style: KeyStyle) -> (Modifiers, &str) {
    let mut mods = Modifiers::default();
    let mut rest = keystroke.trim();
    while let Some((head, tail)) = rest.split_once('-') {
        // A trailing "-" is the minus key itself ("cmd--").
        if tail.is_empty() {
            break;
        }
        match head.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "super" | "win" | "platform" => mods.logo = true,
            "secondary" | "primary" => {
                if style.is_mac() {
                    mods.logo = true
                } else {
                    mods.ctrl = true
                }
            }
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "option" | "opt" => mods.alt = true,
            "shift" => mods.shift = true,
            "fn" => mods.function = true,
            _ => break,
        }
        rest = tail;
    }
    (mods, rest)
}

/// Splits one keystroke (`"cmd-shift-p"`) into display parts in platform order.
pub fn keystroke_parts(keystroke: &str, style: KeyStyle) -> SmallVec<[String; 4]> {
    let (mods, key) = split(keystroke, style);
    let mut parts: SmallVec<[String; 4]> = SmallVec::new();
    let mut push = |on: bool, label: &str| {
        if on {
            parts.push(label.to_string());
        }
    };
    match style {
        // The order of macOS menus.
        Platform::Mac => {
            push(mods.function, "fn");
            push(mods.ctrl, "⌃");
            push(mods.alt, "⌥");
            push(mods.shift, "⇧");
            push(mods.logo, "⌘");
        }
        // The order VS Code and Windows menus use.
        Platform::Windows | Platform::Linux => {
            push(mods.function, "Fn");
            push(mods.ctrl, "Ctrl");
            push(mods.shift, "Shift");
            push(mods.alt, "Alt");
            push(mods.logo, style.pick3("⌘", "Win", "Super"));
        }
    }
    if !key.is_empty() {
        parts.push(key_label(key, style));
    }
    parts
}

/// The display label of a single key name.
pub fn key_label(key: &str, style: KeyStyle) -> String {
    let mac = style.is_mac();
    let lower = key.to_ascii_lowercase();
    let named = match lower.as_str() {
        "enter" | "return" => Some(if mac { "↵" } else { "Enter" }),
        "tab" => Some(if mac { "⇥" } else { "Tab" }),
        "escape" | "esc" => Some(if mac { "esc" } else { "Esc" }),
        "backspace" => Some(if mac { "⌫" } else { "Backspace" }),
        "delete" => Some(if mac { "⌦" } else { "Delete" }),
        "insert" => Some("Insert"),
        "up" => Some("↑"),
        "down" => Some("↓"),
        "left" => Some("←"),
        "right" => Some("→"),
        "space" => Some("Space"),
        "pageup" => Some("PgUp"),
        "pagedown" => Some("PgDn"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "cmd" => Some(style.pick3("⌘", "Win", "Super")),
        "secondary" => Some(if mac { "⌘" } else { "Ctrl" }),
        "shift" => Some(if mac { "⇧" } else { "Shift" }),
        "ctrl" => Some(if mac { "⌃" } else { "Ctrl" }),
        "alt" => Some(if mac { "⌥" } else { "Alt" }),
        _ => None,
    };
    if let Some(named) = named {
        return named.to_string();
    }
    if lower.len() > 1 && lower.starts_with('f') && lower[1..].chars().all(|c| c.is_ascii_digit()) {
        return lower.to_ascii_uppercase();
    }
    if key.chars().count() == 1 {
        return key.to_uppercase();
    }
    key.to_string()
}

/// Formats a keystroke or chord as one string: `"⇧⌘P"`, `"⌘K ⌘S"`,
/// `"Ctrl+K Ctrl+S"`.
pub fn format_keystroke(keystrokes: &str, style: KeyStyle) -> String {
    let separator = if style.is_mac() { "" } else { "+" };
    keystrokes
        .split_whitespace()
        .map(|stroke| keystroke_parts(stroke, style).join(separator))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A keystroke or chord in GPUI's own spelling for `platform`, with `secondary`
/// resolved to `cmd` (macOS) or `ctrl`: what to bind for a shortcut the interface
/// writes itself (`"secondary-enter"` → `"cmd-enter"` / `"ctrl-enter"`).
pub fn resolve_keys(keystrokes: &str, platform: Platform) -> String {
    keystrokes
        .split_whitespace()
        .map(|stroke| {
            let (mods, key) = split(stroke, platform);
            let mut out = String::new();
            for (on, name) in [
                (mods.function, "fn-"),
                (mods.ctrl, "ctrl-"),
                (mods.alt, "alt-"),
                (mods.shift, "shift-"),
                (mods.logo, "cmd-"),
            ] {
                if on {
                    out.push_str(name);
                }
            }
            out.push_str(key);
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A shortcut of the interface's own, as a chip label for this application's
/// platform: `key_text("secondary-enter", cx)` is `⌘↵` or `Ctrl+Enter`.
pub fn key_text(keystrokes: &str, cx: &App) -> String {
    format_keystroke(keystrokes, glint_theme::platform(cx))
}

/// How the host application finds the key bound to a command.
static COMMAND_KEYS: std::sync::OnceLock<fn(&str, &App) -> Option<String>> =
    std::sync::OnceLock::new();

/// Tells the components how to find the key a command is bound to (the application's
/// keymap, user changes included): `lookup(command id, cx)` returns the keys in GPUI
/// spelling. Set once at start-up; later calls are ignored.
pub fn set_command_key_lookup(lookup: fn(&str, &App) -> Option<String>) {
    COMMAND_KEYS.set(lookup).ok();
}

/// Whether [`set_command_key_lookup`] was called (a tool shown on its own, in a
/// gallery or a test, has no keymap to ask).
pub fn has_command_key_lookup() -> bool {
    COMMAND_KEYS.get().is_some()
}

/// The keys the application binds `command` to, in GPUI spelling (`"ctrl-shift-p"`);
/// `None` when it has no key, or no keymap was registered.
pub fn command_key(command: &str, cx: &App) -> Option<String> {
    COMMAND_KEYS.get().and_then(|lookup| lookup(command, cx))
}

/// [`command_key`] as the application's platform writes it: `⇧⌘P`, `Ctrl+Shift+P`.
pub fn command_key_text(command: &str, cx: &App) -> Option<String> {
    command_key(command, cx).map(|keys| key_text(&keys, cx))
}

/// A keystroke as plain text in the surrounding text style, written as the
/// application's platform writes it (`⇧⌘P`, `Ctrl+Shift+P`): the shortcut beside a
/// menu row or on a button. For a chip, use [`Kbd`].
///
/// shadcn: none: the words a menu or a button has at its end, for the keys they are given.
#[derive(IntoElement, Clone, Debug)]
pub struct KeyText(SharedString);

impl KeyText {
    /// The text of `keystrokes` (GPUI spelling; `secondary` is ⌘ or Ctrl).
    pub fn new(keystrokes: impl AsRef<str>) -> Self {
        Self(SharedString::from(keystrokes.as_ref().to_string()))
    }
}

impl RenderOnce for KeyText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div().child(key_text(&self.0, cx))
    }
}

/// What a chip shows.
#[derive(Clone, Debug)]
enum Content {
    /// This text.
    Label(SharedString),
    /// These keystrokes, written as the application's platform writes them.
    Keys(SharedString),
}

/// One key chip.
///
/// shadcn: the kit's `Kbd`; this writes the keys as the application's platform does.
#[derive(IntoElement, Clone, Debug)]
pub struct Kbd {
    content: Content,
    on_selected: bool,
    hover_group: Option<SharedString>,
}

impl Kbd {
    /// A chip with a literal label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            content: Content::Label(label.into()),
            on_selected: false,
            hover_group: None,
        }
    }

    /// Draws the chip for a row whose background is already `surface.selected`
    /// (a selected list row): the chip takes the raised surface so it stays visible.
    pub fn on_selected(mut self, on_selected: bool) -> Self {
        self.on_selected = on_selected;
        self
    }

    /// Draws the chip as [`on_selected`](Self::on_selected) while the element of
    /// GPUI group `group` (a clickable row) is hovered: its hover fill would hide
    /// the plain chip.
    pub fn raised_on_hover(mut self, group: impl Into<SharedString>) -> Self {
        self.hover_group = Some(group.into());
        self
    }

    /// A chip showing a keystroke as the platform writes it:
    /// `Kbd::keystroke("cmd-k")` → "⌘K", `Kbd::keystroke("ctrl-k")` → "Ctrl+K" on
    /// Windows and Linux.
    pub fn keystroke(keystroke: &str) -> Self {
        Self {
            content: Content::Keys(SharedString::from(keystroke.to_string())),
            on_selected: false,
            hover_group: None,
        }
    }

    /// The text on the chip for `style`.
    pub fn text(&self, style: KeyStyle) -> SharedString {
        match &self.content {
            Content::Label(label) => label.clone(),
            Content::Keys(keys) => format_keystroke(keys, style).into(),
        }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let text = self.text(glint_theme::platform(cx));
        // On a selected row the kit's fill would vanish into the row's, so there the chip sits
        // one step raised.
        let (bg, fg) = (crate::style::raised(t), t.text.secondary);
        kit::Kbd::new()
            .when(self.on_selected, |chip| chip.bg(bg).text_color(fg))
            .when_some(self.hover_group, |chip, group| {
                chip.group_hover(group, move |s| s.bg(bg).text_color(fg))
            })
            .child(text)
    }
}

/// A shortcut drawn as one chip per key (FleetWelcome: `⌘` `O`).
///
/// shadcn: the kit's `KbdGroup`; this splits the keys as the application's platform does.
#[derive(IntoElement, Clone, Debug)]
pub struct KeyChord {
    keys: SharedString,
    on_selected: bool,
    hover_group: Option<SharedString>,
}

impl KeyChord {
    /// Chips for every part of `keystroke` (`"cmd-shift-g"` → ⇧ ⌘ G).
    pub fn new(keystroke: &str) -> Self {
        Self {
            keys: SharedString::from(keystroke.to_string()),
            on_selected: false,
            hover_group: None,
        }
    }

    /// Chips for a selected row (see [`Kbd::on_selected`]).
    pub fn on_selected(mut self, on_selected: bool) -> Self {
        self.on_selected = on_selected;
        self
    }

    /// Chips raised while `group` is hovered (see [`Kbd::raised_on_hover`]).
    pub fn raised_on_hover(mut self, group: impl Into<SharedString>) -> Self {
        self.hover_group = Some(group.into());
        self
    }

    /// The chips' labels for `style`.
    pub fn parts(&self, style: KeyStyle) -> SmallVec<[String; 4]> {
        self.keys
            .split_whitespace()
            .flat_map(|stroke| keystroke_parts(stroke, style))
            .collect()
    }

    /// Number of chips (the same on every platform).
    pub fn len(&self) -> usize {
        self.parts(KeyStyle::Mac).len()
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl RenderOnce for KeyChord {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let parts = self.parts(glint_theme::platform(cx));
        kit::KbdGroup::new().children(parts.into_iter().map(|part| {
            let chip = Kbd::new(part).on_selected(self.on_selected);
            match &self.hover_group {
                Some(group) => chip.raised_on_hover(group.clone()),
                None => chip,
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_written_as_each_platform_writes_it() {
        #[rustfmt::skip]
        let rows = [
            // Modifiers stand in the system's order, however they are given.
            ("cmd-shift-p", "⇧⌘P", "Shift+Win+P", "Shift+Super+P"),
            ("ctrl-alt-shift-x", "⌃⌥⇧X", "Ctrl+Shift+Alt+X", "Ctrl+Shift+Alt+X"),
            ("ctrl-alt-shift-cmd-x", "⌃⌥⇧⌘X", "Ctrl+Shift+Alt+Win+X", "Ctrl+Shift+Alt+Super+X"),
            // The modifier of everyday shortcuts.
            ("secondary-enter", "⌘↵", "Ctrl+Enter", "Ctrl+Enter"),
            ("secondary-k secondary-s", "⌘K ⌘S", "Ctrl+K Ctrl+S", "Ctrl+K Ctrl+S"),
            ("tab", "⇥", "Tab", "Tab"),
            ("escape", "esc", "Esc", "Esc"),
            ("ctrl-backspace", "⌃⌫", "Ctrl+Backspace", "Ctrl+Backspace"),
            ("alt-down", "⌥↓", "Alt+↓", "Alt+↓"),
            ("f12", "F12", "F12", "F12"),
            ("ctrl--", "⌃-", "Ctrl+-", "Ctrl+-"),
            ("ctrl-,", "⌃,", "Ctrl+,", "Ctrl+,"),
            // Not a modifier, so a part of the key's name.
            ("ctrl-page-x", "⌃page-x", "Ctrl+page-x", "Ctrl+page-x"),
            ("", "", "", ""),
        ];
        for (keys, mac, windows, linux) in rows {
            let styles = [KeyStyle::Mac, KeyStyle::Windows, KeyStyle::Linux];
            let written = styles.map(|style| format_keystroke(keys, style));
            assert_eq!(written, [mac, windows, linux], "{keys:?}");
            let chips = styles.map(|style| Kbd::keystroke(keys).text(style).to_string());
            assert_eq!(chips, written, "{keys:?}");
        }
        // One chip a key, or words of a hint as they are.
        let chord = KeyChord::new("secondary-shift-g");
        assert_eq!(chord.parts(KeyStyle::Mac).as_slice(), ["⇧", "⌘", "G"]);
        assert_eq!(
            chord.parts(KeyStyle::Linux).as_slice(),
            ["Ctrl", "Shift", "G"]
        );
        assert_eq!((chord.len(), chord.is_empty()), (3, false));
        assert!(KeyChord::new("").is_empty());
        assert_eq!(Kbd::new("esc").text(KeyStyle::Windows).as_ref(), "esc");

        // The key as GPUI reads it, in its order of modifiers.
        for (keys, style, resolved) in [
            ("secondary-shift-p", KeyStyle::Mac, "shift-cmd-p"),
            ("secondary-shift-p", KeyStyle::Linux, "ctrl-shift-p"),
            (
                "secondary-k secondary-s",
                KeyStyle::Windows,
                "ctrl-k ctrl-s",
            ),
            ("shift-tab", KeyStyle::Windows, "shift-tab"),
            ("cmd--", KeyStyle::Mac, "cmd--"),
            ("", KeyStyle::Mac, ""),
        ] {
            assert_eq!(resolve_keys(keys, style), resolved, "{keys:?} {style:?}");
        }
    }
}
