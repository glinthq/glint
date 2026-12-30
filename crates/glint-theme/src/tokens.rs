//! shadcn/ui's own colors, by its own names.
//!
//! `glint-kit` draws shadcn's components from them; everything else in Glint reads the fields
//! of [`Theme`]. The preset has them as shadcn's CSS does, a shadcn file as the file says
//! ([`crate::shadcn`]), and a VS Code theme from Glint's own tokens ([`ShadcnColors::of`]).

use gpui_kit::Hsla;

use crate::Theme;
use crate::shadcn::{Block, alpha, oklch};

/// The colors of a shadcn theme: `--background` is `background`, and so on.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadcnColors {
    /// The page.
    pub background: Hsla,
    /// Text on it.
    pub foreground: Hsla,
    /// Cards: Glint's islands.
    pub card: Hsla,
    /// Text on `card`.
    pub card_foreground: Hsla,
    /// Menus, popovers, dialogs, the ⌘P window.
    pub popover: Hsla,
    /// Text on `popover`.
    pub popover_foreground: Hsla,
    /// A filled button.
    pub primary: Hsla,
    /// Text on `primary`.
    pub primary_foreground: Hsla,
    /// A quieter button.
    pub secondary: Hsla,
    /// Text on `secondary`.
    pub secondary_foreground: Hsla,
    /// A quiet fill.
    pub muted: Hsla,
    /// Quiet text.
    pub muted_foreground: Hsla,
    /// The row under the pointer or the keyboard.
    pub accent: Hsla,
    /// Text on `accent`.
    pub accent_foreground: Hsla,
    /// What removes something, and an error.
    pub destructive: Hsla,
    /// Lines and outlines.
    pub border: Hsla,
    /// The outline of a field.
    pub input: Hsla,
    /// The keyboard's focus.
    pub ring: Hsla,
    /// shadcn's `--chart-1`.
    pub chart_1: Hsla,
    /// shadcn's `--chart-2`.
    pub chart_2: Hsla,
    /// shadcn's `--chart-3`.
    pub chart_3: Hsla,
    /// shadcn's `--chart-4`.
    pub chart_4: Hsla,
    /// shadcn's `--chart-5`.
    pub chart_5: Hsla,
    /// A sidebar's own colors.
    pub sidebar: Hsla,
    /// Text on `sidebar`.
    pub sidebar_foreground: Hsla,
    /// shadcn's `--sidebar-primary`.
    pub sidebar_primary: Hsla,
    /// Text on `sidebar_primary`.
    pub sidebar_primary_foreground: Hsla,
    /// shadcn's `--sidebar-accent`.
    pub sidebar_accent: Hsla,
    /// Text on `sidebar_accent`.
    pub sidebar_accent_foreground: Hsla,
    /// shadcn's `--sidebar-border`.
    pub sidebar_border: Hsla,
    /// shadcn's `--sidebar-ring`.
    pub sidebar_ring: Hsla,
}

impl ShadcnColors {
    /// The preset `b2BVC6P0i` in the dark.
    pub fn dark() -> Self {
        Self {
            background: oklch(0.145, 0., 0., 1.),
            foreground: oklch(0.985, 0., 0., 1.),
            card: oklch(0.205, 0., 0., 1.),
            card_foreground: oklch(0.985, 0., 0., 1.),
            popover: oklch(0.205, 0., 0., 1.),
            popover_foreground: oklch(0.985, 0., 0., 1.),
            primary: oklch(0.432, 0.095, 166.913, 1.),
            primary_foreground: oklch(0.979, 0.021, 166.113, 1.),
            secondary: oklch(0.274, 0.006, 286.033, 1.),
            secondary_foreground: oklch(0.985, 0., 0., 1.),
            muted: oklch(0.269, 0., 0., 1.),
            muted_foreground: oklch(0.708, 0., 0., 1.),
            accent: oklch(0.269, 0., 0., 1.),
            accent_foreground: oklch(0.985, 0., 0., 1.),
            destructive: oklch(0.704, 0.191, 22.216, 1.),
            border: oklch(1., 0., 0., 0.1),
            input: oklch(1., 0., 0., 0.15),
            ring: oklch(0.556, 0., 0., 1.),
            chart_1: oklch(0.845, 0.143, 164.978, 1.),
            chart_2: oklch(0.696, 0.17, 162.48, 1.),
            chart_3: oklch(0.596, 0.145, 163.225, 1.),
            chart_4: oklch(0.508, 0.118, 165.612, 1.),
            chart_5: oklch(0.432, 0.095, 166.913, 1.),
            sidebar: oklch(0.205, 0., 0., 1.),
            sidebar_foreground: oklch(0.985, 0., 0., 1.),
            sidebar_primary: oklch(0.696, 0.17, 162.48, 1.),
            sidebar_primary_foreground: oklch(0.262, 0.051, 172.552, 1.),
            sidebar_accent: oklch(0.269, 0., 0., 1.),
            sidebar_accent_foreground: oklch(0.985, 0., 0., 1.),
            sidebar_border: oklch(1., 0., 0., 0.1),
            sidebar_ring: oklch(0.556, 0., 0., 1.),
        }
    }

    /// The preset `b2BVC6P0i` in the light.
    pub fn light() -> Self {
        Self {
            background: oklch(1., 0., 0., 1.),
            foreground: oklch(0.145, 0., 0., 1.),
            card: oklch(1., 0., 0., 1.),
            card_foreground: oklch(0.145, 0., 0., 1.),
            popover: oklch(1., 0., 0., 1.),
            popover_foreground: oklch(0.145, 0., 0., 1.),
            primary: oklch(0.508, 0.118, 165.612, 1.),
            primary_foreground: oklch(0.979, 0.021, 166.113, 1.),
            secondary: oklch(0.967, 0.001, 286.375, 1.),
            secondary_foreground: oklch(0.21, 0.006, 285.885, 1.),
            muted: oklch(0.97, 0., 0., 1.),
            muted_foreground: oklch(0.556, 0., 0., 1.),
            accent: oklch(0.97, 0., 0., 1.),
            accent_foreground: oklch(0.205, 0., 0., 1.),
            destructive: oklch(0.577, 0.245, 27.325, 1.),
            border: oklch(0.922, 0., 0., 1.),
            input: oklch(0.922, 0., 0., 1.),
            ring: oklch(0.708, 0., 0., 1.),
            chart_1: oklch(0.845, 0.143, 164.978, 1.),
            chart_2: oklch(0.696, 0.17, 162.48, 1.),
            chart_3: oklch(0.596, 0.145, 163.225, 1.),
            chart_4: oklch(0.508, 0.118, 165.612, 1.),
            chart_5: oklch(0.432, 0.095, 166.913, 1.),
            sidebar: oklch(0.985, 0., 0., 1.),
            sidebar_foreground: oklch(0.145, 0., 0., 1.),
            sidebar_primary: oklch(0.596, 0.145, 163.225, 1.),
            sidebar_primary_foreground: oklch(0.979, 0.021, 166.113, 1.),
            sidebar_accent: oklch(0.97, 0., 0., 1.),
            sidebar_accent_foreground: oklch(0.205, 0., 0., 1.),
            sidebar_border: oklch(0.922, 0., 0., 1.),
            sidebar_ring: oklch(0.708, 0., 0., 1.),
        }
    }

    /// What a theme that has no shadcn colors of its own shows for them: `t`'s nearest tokens.
    pub fn of(t: &Theme) -> Self {
        let (s, b, x, a) = (&t.surface, &t.border, &t.text, &t.accent);
        Self {
            background: s.panel,
            foreground: x.primary,
            card: s.panel,
            card_foreground: x.primary,
            popover: s.elevated,
            popover_foreground: x.primary,
            primary: a.fill,
            primary_foreground: a.on_fill,
            secondary: s.selected,
            secondary_foreground: x.primary,
            muted: s.selected,
            muted_foreground: x.muted,
            accent: s.selected,
            accent_foreground: x.primary,
            destructive: t.status.error,
            border: b.subtle,
            input: b.strong,
            ring: b.focus,
            chart_1: a.primary,
            chart_2: t.status.info,
            chart_3: t.syntax.r#type,
            chart_4: t.status.warning,
            chart_5: t.status.error,
            sidebar: s.panel,
            sidebar_foreground: x.primary,
            sidebar_primary: a.primary,
            sidebar_primary_foreground: x.on_accent,
            sidebar_accent: s.selected,
            sidebar_accent_foreground: x.primary,
            sidebar_border: b.subtle,
            sidebar_ring: b.focus,
        }
    }

    /// Every color with shadcn's name for it (`card-foreground`).
    pub fn named_mut(&mut self) -> [(&'static str, &mut Hsla); 31] {
        [
            ("background", &mut self.background),
            ("foreground", &mut self.foreground),
            ("card", &mut self.card),
            ("card-foreground", &mut self.card_foreground),
            ("popover", &mut self.popover),
            ("popover-foreground", &mut self.popover_foreground),
            ("primary", &mut self.primary),
            ("primary-foreground", &mut self.primary_foreground),
            ("secondary", &mut self.secondary),
            ("secondary-foreground", &mut self.secondary_foreground),
            ("muted", &mut self.muted),
            ("muted-foreground", &mut self.muted_foreground),
            ("accent", &mut self.accent),
            ("accent-foreground", &mut self.accent_foreground),
            ("destructive", &mut self.destructive),
            ("border", &mut self.border),
            ("input", &mut self.input),
            ("ring", &mut self.ring),
            ("chart-1", &mut self.chart_1),
            ("chart-2", &mut self.chart_2),
            ("chart-3", &mut self.chart_3),
            ("chart-4", &mut self.chart_4),
            ("chart-5", &mut self.chart_5),
            ("sidebar", &mut self.sidebar),
            ("sidebar-foreground", &mut self.sidebar_foreground),
            ("sidebar-primary", &mut self.sidebar_primary),
            (
                "sidebar-primary-foreground",
                &mut self.sidebar_primary_foreground,
            ),
            ("sidebar-accent", &mut self.sidebar_accent),
            (
                "sidebar-accent-foreground",
                &mut self.sidebar_accent_foreground,
            ),
            ("sidebar-border", &mut self.sidebar_border),
            ("sidebar-ring", &mut self.sidebar_ring),
        ]
    }

    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut Hsla> {
        self.named_mut().into_iter().map(|(_, color)| color)
    }

    /// The colors that are the accent's.
    pub(crate) fn accents_mut(&mut self) -> impl Iterator<Item = &mut Hsla> {
        self.named_mut()
            .into_iter()
            .filter(|(name, _)| name.contains("primary") || name.starts_with("chart"))
            .map(|(_, color)| color)
    }

    /// Takes what a shadcn file's `block` says. A color it leaves out is the one shadcn's
    /// files repeat for it (`popover` is `card`, `card` is `background`), else it stays.
    pub(crate) fn take(&mut self, block: &Block) {
        let get = |name: &str| block.colors.get(name).copied();
        let first = |names: &[&str]| names.iter().find_map(|name| get(name));
        for (name, color) in self.named_mut() {
            let found = match name {
                "card" => first(&["card", "background"]),
                "popover" => first(&["popover", "card", "background"]),
                "card-foreground"
                | "popover-foreground"
                | "accent-foreground"
                | "secondary-foreground" => first(&[name, "foreground"]),
                "muted" | "accent" | "secondary" => first(&[name, "accent", "muted", "secondary"]),
                "input" => first(&["input", "border"]),
                "sidebar" => first(&["sidebar", "sidebar-background", "card", "background"]),
                "sidebar-foreground" => first(&["sidebar-foreground", "foreground"]),
                "sidebar-primary" => first(&["sidebar-primary", "primary"]),
                "sidebar-primary-foreground" => {
                    first(&["sidebar-primary-foreground", "primary-foreground"])
                }
                "sidebar-accent" => first(&["sidebar-accent", "accent", "muted"]),
                "sidebar-accent-foreground" => first(&[name, "accent-foreground", "foreground"]),
                "sidebar-border" => first(&["sidebar-border", "border"]),
                "sidebar-ring" => first(&["sidebar-ring", "ring"]),
                _ => get(name),
            };
            if let Some(found) = found {
                *color = found;
            }
        }
        if get("muted-foreground").is_none()
            && let Some(foreground) = get("foreground")
        {
            self.muted_foreground = alpha(foreground, 0.7);
        }
    }
}
