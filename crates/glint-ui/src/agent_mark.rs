//! The marks of the coding agents Glint talks to: Claude, OpenAI (Codex) and
//! Cursor, as their makers publish them (`assets/agents/`, see its README).
//! They name the agent a chat would talk to; each is drawn unchanged, in the
//! variant its maker gives for the theme's look.

use gpui_kit::{Hsla, IntoElement, Pixels, Styled, img, rgb};

use glint_theme::Appearance;

/// An agent's maker's mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentMark {
    /// Anthropic's Claude Spark.
    Claude,
    /// OpenAI's Blossom (Codex).
    OpenAi,
    /// Cursor's cube.
    Cursor,
}

const CLAUDE: &str = "agents/claude-spark.svg";
const OPENAI_BLACK: &str = "agents/openai-blossom-black.svg";
const OPENAI_WHITE: &str = "agents/openai-blossom-white.svg";
const CURSOR_LIGHT: &str = "agents/cursor-cube-light.svg";
const CURSOR_DARK: &str = "agents/cursor-cube-dark.svg";

/// The mark files served by [`crate::Assets`].
pub(crate) const FILES: &[(&str, &[u8])] = &[
    (
        CLAUDE,
        include_bytes!("../../../assets/agents/claude-spark.svg"),
    ),
    (
        OPENAI_BLACK,
        include_bytes!("../../../assets/agents/openai-blossom-black.svg"),
    ),
    (
        OPENAI_WHITE,
        include_bytes!("../../../assets/agents/openai-blossom-white.svg"),
    ),
    (
        CURSOR_LIGHT,
        include_bytes!("../../../assets/agents/cursor-cube-light.svg"),
    ),
    (
        CURSOR_DARK,
        include_bytes!("../../../assets/agents/cursor-cube-dark.svg"),
    ),
];

/// The bytes of the mark file at `path`, if it is one.
pub(crate) fn file(path: &str) -> Option<&'static [u8]> {
    FILES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, bytes)| *bytes)
}

impl AgentMark {
    /// The file of the mark for a theme of `appearance` (a dark mark on light
    /// themes, a light one on dark themes; Claude's Spark is the same on both).
    pub fn path(self, appearance: Appearance) -> &'static str {
        match (self, appearance) {
            (AgentMark::Claude, _) => CLAUDE,
            (AgentMark::OpenAi, Appearance::Dark) => OPENAI_WHITE,
            (AgentMark::OpenAi, Appearance::Light) => OPENAI_BLACK,
            (AgentMark::Cursor, Appearance::Dark) => CURSOR_DARK,
            (AgentMark::Cursor, Appearance::Light) => CURSOR_LIGHT,
        }
    }

    /// How much of its file's box the drawing fills: OpenAI's file keeps the
    /// Blossom's clear space around it.
    fn fill(self) -> f32 {
        match self {
            AgentMark::OpenAi => 0.49,
            AgentMark::Claude | AgentMark::Cursor => 1.,
        }
    }

    /// The maker's colour, as the mark's file draws it for a theme of
    /// `appearance`: Claude's Clay (the Spark's one colour), and OpenAI's and
    /// Cursor's black and white (their marks have no other).
    pub fn color(self, appearance: Appearance) -> Hsla {
        let hex = match (self, appearance) {
            (AgentMark::Claude, _) => 0xD97757,
            (AgentMark::OpenAi, Appearance::Dark) => 0xFFFFFF,
            (AgentMark::OpenAi, Appearance::Light) => 0x000000,
            (AgentMark::Cursor, Appearance::Dark) => 0xEDECEC,
            (AgentMark::Cursor, Appearance::Light) => 0x26251E,
        };
        rgb(hex).into()
    }

    /// The mark, its drawing about `size` across (the file's own clear space
    /// may spill around it, transparent).
    pub fn render(self, size: Pixels, appearance: Appearance) -> impl IntoElement {
        let box_size = size / self.fill();
        img(self.path(appearance)).flex_none().size(box_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::num::saturate;

    /// Each colour is the one its mark's file is drawn in.
    #[test]
    fn each_colour_is_its_marks() {
        for mark in [AgentMark::Claude, AgentMark::OpenAi, AgentMark::Cursor] {
            for look in [Appearance::Dark, Appearance::Light] {
                let text = std::str::from_utf8(file(mark.path(look)).unwrap()).unwrap();
                let color = gpui_kit::Rgba::from(mark.color(look));
                let hex = format!(
                    "{:02x}{:02x}{:02x}",
                    saturate::<u8>((color.r * 255.).round()),
                    saturate::<u8>((color.g * 255.).round()),
                    saturate::<u8>((color.b * 255.).round())
                );
                let named = match hex.as_str() {
                    "000000" => "black",
                    "ffffff" => "white",
                    _ => "",
                };
                let lower = text.to_lowercase();
                assert!(
                    lower.contains(&format!("#{hex}"))
                        || (!named.is_empty() && lower.contains(&format!("\"{named}\""))),
                    "{mark:?} {look:?}: #{hex} is not in its file"
                );
            }
        }
    }
}
