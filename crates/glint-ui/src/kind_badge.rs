//! Symbol-kind badges: a letter in a tinted 16px square (`f`, `S`, `I`, `c`…),
//! used by the Structure island, completion and the ⌘K symbol mode.
//!
//! ```ignore
//! use glint_ui::{KindBadge, SymbolKind};
//! KindBadge::new(SymbolKind::Function)            // sky "f"
//! KindBadge::custom("R", t.status.error)          // anything else
//! ```

use glint_theme::Theme;
use gpui_kit::{
    App, FontWeight, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div,
};

use crate::style::{sizes, tint};

/// Kinds of code symbols (LSP `SymbolKind` / `CompletionItemKind`, plus Rust's
/// `impl` and `macro`).
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    File,
    Module,
    Namespace,
    Package,
    Class,
    Struct,
    Enum,
    EnumMember,
    Interface,
    Trait,
    Impl,
    TypeAlias,
    TypeParameter,
    Function,
    Method,
    Constructor,
    Field,
    Property,
    Variable,
    Constant,
    Macro,
    Keyword,
    Snippet,
    Text,
}

impl SymbolKind {
    /// The badge letter.
    pub fn letter(self) -> &'static str {
        match self {
            SymbolKind::File => "F",
            SymbolKind::Module | SymbolKind::Namespace => "M",
            SymbolKind::Package => "P",
            SymbolKind::Class => "C",
            SymbolKind::Struct => "S",
            SymbolKind::Enum => "E",
            SymbolKind::EnumMember => "e",
            SymbolKind::Interface | SymbolKind::Trait => "T",
            SymbolKind::Impl => "I",
            SymbolKind::TypeAlias => "t",
            SymbolKind::TypeParameter => "T",
            SymbolKind::Function => "f",
            SymbolKind::Method => "m",
            SymbolKind::Constructor => "n",
            SymbolKind::Field | SymbolKind::Property => "p",
            SymbolKind::Variable => "v",
            SymbolKind::Constant => "c",
            SymbolKind::Macro => "!",
            SymbolKind::Keyword => "k",
            SymbolKind::Snippet => "s",
            SymbolKind::Text => "a",
        }
    }

    /// The badge color (letter; the square is the same color at 14%).
    pub fn color(self, t: &Theme) -> Hsla {
        let s = &t.syntax;
        match self {
            SymbolKind::Function | SymbolKind::Method | SymbolKind::Constructor => s.function,
            SymbolKind::Class
            | SymbolKind::Struct
            | SymbolKind::Enum
            | SymbolKind::TypeAlias
            | SymbolKind::TypeParameter => s.r#type,
            SymbolKind::Interface | SymbolKind::Trait => t.accent.secondary,
            // FleetMain: `impl` and constants are amber.
            SymbolKind::Impl | SymbolKind::Constant => t.status.warning,
            SymbolKind::EnumMember => s.constant,
            SymbolKind::Field | SymbolKind::Property => s.parameter,
            SymbolKind::Variable => s.variable_builtin,
            SymbolKind::Macro => s.macro_,
            SymbolKind::Keyword => s.keyword,
            SymbolKind::Module | SymbolKind::Namespace | SymbolKind::Package => t.text.secondary,
            SymbolKind::File | SymbolKind::Snippet | SymbolKind::Text => t.text.muted,
        }
    }

    /// Every kind, for galleries and tests.
    pub const ALL: [SymbolKind; 24] = [
        SymbolKind::File,
        SymbolKind::Module,
        SymbolKind::Namespace,
        SymbolKind::Package,
        SymbolKind::Class,
        SymbolKind::Struct,
        SymbolKind::Enum,
        SymbolKind::EnumMember,
        SymbolKind::Interface,
        SymbolKind::Trait,
        SymbolKind::Impl,
        SymbolKind::TypeAlias,
        SymbolKind::TypeParameter,
        SymbolKind::Function,
        SymbolKind::Method,
        SymbolKind::Constructor,
        SymbolKind::Field,
        SymbolKind::Property,
        SymbolKind::Variable,
        SymbolKind::Constant,
        SymbolKind::Macro,
        SymbolKind::Keyword,
        SymbolKind::Snippet,
        SymbolKind::Text,
    ];
}

#[derive(Clone, Debug)]
enum Look {
    Kind(SymbolKind),
    Custom(SharedString, Hsla),
}

/// A 16×16 rounded square with a symbol letter (`.kind` in the mockups).
///
/// shadcn: none: the colored letter of a symbol's kind.
#[derive(IntoElement, Clone, Debug)]
pub struct KindBadge {
    look: Look,
}

impl KindBadge {
    /// Badge for a symbol kind.
    pub fn new(kind: SymbolKind) -> Self {
        Self {
            look: Look::Kind(kind),
        }
    }

    /// Badge with any letter and color (the square uses the color at 14%).
    pub fn custom(letter: impl Into<SharedString>, color: Hsla) -> Self {
        Self {
            look: Look::Custom(letter.into(), color),
        }
    }
}

impl RenderOnce for KindBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let (letter, color): (SharedString, Hsla) = match self.look {
            Look::Kind(kind) => (kind.letter().into(), kind.color(t)),
            Look::Custom(letter, color) => (letter, color),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(sizes::KIND_BADGE)
            .rounded(t.radius.xs)
            .bg(tint(color))
            .text_color(color)
            .text_size(sizes::KIND_BADGE_TEXT)
            .line_height(sizes::KIND_BADGE)
            .font_weight(FontWeight::SEMIBOLD)
            .child(letter)
    }
}
