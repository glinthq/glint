//! Small tinted chips: problem counters in the editor header (`▲ 2`, `✓ 0`), "default" labels.
//!
//! ```ignore
//! use glint_ui::{Chip, Tone};
//! Chip::new("▲ 2").tone(Tone::Warning)
//! ```

use glint_kit::badge::Badge;
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Window};

use crate::style::Tone;

/// A rounded label with a tinted background.
///
/// shadcn: the kit's `Badge`; this only maps Glint's [`Tone`]s onto its variants, so callers
/// keep one name for a tone everywhere.
#[derive(IntoElement, Clone, Debug)]
pub struct Chip {
    label: SharedString,
    tone: Tone,
}

impl Chip {
    /// A neutral chip.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            tone: Tone::Neutral,
        }
    }

    /// Sets the color tone.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let badge = Badge::new().child(self.label);
        match self.tone {
            Tone::Neutral => badge.secondary(),
            Tone::Accent => badge,
            Tone::Error => badge.danger(),
            // shadcn has a tint for what went wrong only; a state's own is made the same way.
            tone => badge.tint(tone.foreground(glint_theme::theme(cx))),
        }
    }
}
