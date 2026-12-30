//! shadcn/ui themes as CSS: the `:root { --background: …; --primary: …; }`
//! and `.dark { … }` blocks that ui.shadcn.com/themes, shadcn's Create and
//! tweakcn hand out, read into Glint themes.
//!
//! A file gives a light theme (`:root`) and a dark one (`.dark`), each named
//! after the file and how it looks: `catppuccin.css` → "Catppuccin Light",
//! "Catppuccin Dark". Each starts from the Nova theme of its appearance and
//! takes the file's colors where shadcn's variables say what they are for:
//!
//! | shadcn variable | Glint |
//! |---|---|
//! | `background` | the window behind the islands |
//! | `card` | islands, the editor, the terminal |
//! | `popover` | popups and menus |
//! | `foreground`, `muted-foreground` | text, from primary to faint |
//! | `accent` (shadcn's hover fill) | selected rows |
//! | `border`, `input`, `ring` | borders and the focus ring |
//! | `primary`, `primary-foreground` | the accent: buttons, caret, selection, matches |
//! | `destructive` | errors and deleted lines |
//! | `radius` | corner radii |
//!
//! The syntax and terminal palettes stay Nova's. Colors may be written as
//! `oklch()`, `hsl()` (or shadcn v3's bare `240 10% 3.9%`), `rgb()` or hex.

use std::collections::HashMap;

use gpui_kit::{Hsla, Rgba, px};

use crate::{Appearance, Theme};

/// The variables of one block (`--primary: …` as `primary` → its color), and
/// the radius when the block has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    /// Colors by variable name (without `--`).
    pub colors: HashMap<String, Hsla>,
    /// `--radius`, in pixels.
    pub radius: Option<f32>,
}

/// The themes a shadcn CSS file named `stem` holds: its light (`:root`) and
/// dark (`.dark`) blocks, each that has a background. Each is named after
/// the file and the appearance its background has.
pub fn themes(stem: &str, css: &str) -> Vec<Theme> {
    let name = title(stem);
    let mut themes: Vec<Theme> = Vec::new();
    for selector in [":root", ".dark"] {
        let Some(block) = block(css, selector) else {
            continue;
        };
        let Some(background) = block.colors.get("background").copied() else {
            continue;
        };
        let appearance = if luminance(background) < 0.5 {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        // A file with two blocks of one appearance: the first is it.
        if themes.iter().any(|theme| theme.appearance == appearance) {
            continue;
        }
        themes.push(theme(
            &format!("{name} {}", appearance.word()),
            appearance,
            &block,
        ));
    }
    themes
}

/// "catppuccin-mocha" → "Catppuccin Mocha".
fn title(stem: &str) -> String {
    stem.split(['-', '_', ' ', '.'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

/// The Glint theme `block` describes, named `name`: the Nova theme of
/// `appearance` with the block's colors where they say what they are for.
pub fn theme(name: &str, appearance: Appearance, block: &Block) -> Theme {
    let mut t = match appearance {
        Appearance::Dark => Theme::dark(),
        Appearance::Light => Theme::light(),
    };
    t.name = name.to_string().into();
    let get = |key: &str| block.colors.get(key).copied();

    if let Some(background) = get("background") {
        t.surface.canvas = background;
    }
    let card = get("card").or(get("background"));
    if let Some(card) = card {
        t.surface.panel = card;
        t.surface.editor = card;
        t.editor.background = card;
        t.editor.gutter = card;
        t.terminal.background = card;
    }
    let foreground = get("foreground");
    if let Some(popover) = get("popover").or(card) {
        t.surface.elevated = popover;
        if let Some(foreground) = get("popover-foreground").or(foreground) {
            t.surface.elevated_hover = mix(popover, foreground, 0.07);
        }
    }
    if let Some(foreground) = foreground {
        t.text.primary = foreground;
        t.editor.line_number_active = foreground;
    }
    if let Some(text) = get("card-foreground").or(foreground) {
        t.terminal.foreground = text;
    }
    if let Some(muted) = get("muted-foreground") {
        t.text.muted = muted;
        t.terminal.dim_foreground = muted;
        if let Some(foreground) = foreground {
            t.text.secondary = mix(foreground, muted, 0.5);
        }
        let ground = card.unwrap_or(t.surface.panel);
        t.text.faint = mix(muted, ground, 0.35);
        t.editor.line_number = t.text.faint;
        t.editor.hint = t.text.faint;
    }
    if let Some(selected) = get("accent").or(get("muted")) {
        t.surface.selected = selected;
    }
    if let Some(border) = get("border") {
        t.border.subtle = border;
        t.border.divider = border;
    }
    if let Some(input) = get("input").or(get("border")) {
        t.border.strong = input;
    }
    if let Some(ring) = get("ring") {
        t.border.focus = alpha(ring, 0.5);
    }
    if let Some(primary) = get("primary") {
        t.accent.primary = primary;
        t.accent.fill = primary;
        t.accent.soft = alpha(primary, 0.14);
        t.accent.glow = alpha(primary, 0.2);
        if let Some(foreground) = foreground {
            t.accent.secondary = mix(primary, foreground, 0.3);
        }
        t.text.matched = primary;
        t.editor.caret_top = primary;
        t.editor.caret_bottom = primary;
        t.editor.selection = alpha(primary, 0.22);
        t.editor.bracket_match = alpha(primary, 0.55);
        t.editor.linked_editing = alpha(primary, 0.12);
        t.terminal.cursor = primary;
        t.terminal.selection = alpha(primary, 0.24);
        for glow in &mut t.shadow.glow {
            glow.color = alpha(primary, 0.12);
        }
    }
    if let Some(on_primary) = get("primary-foreground") {
        t.accent.on_fill = on_primary;
        t.text.on_accent = on_primary;
    }
    if let Some(destructive) = get("destructive") {
        t.status.error = destructive;
        t.git.deleted = destructive;
        t.editor.diff_deleted = alpha(destructive, 0.1);
        t.editor.diff_deleted_word = alpha(destructive, 0.3);
    }
    if let Some(radius) = block.radius {
        // shadcn's scale: sm = r − 4, md = r − 2, lg = r, xl = r + 4.
        let r = radius.max(0.);
        t.radius.base = px(r);
        t.radius.xs = px((r - 6.).max(0.));
        t.radius.sm = px((r - 4.).max(0.));
        t.radius.md = px((r - 2.).max(0.));
        t.radius.lg = px(r);
        t.radius.xl = px(r + 4.);
        t.radius.panel = px(r + 4.);
    }
    t.shadcn.take(block);
    t
}

/// The block whose selector is `selector` (alone or in a list), inside any
/// `@layer` or `@media` around it: its variables.
pub fn block(css: &str, selector: &str) -> Option<Block> {
    let css = strip_comments(css);
    let bytes = css.as_bytes();
    let mut boundary = 0;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'{' => {
                let head = css[boundary..at].trim();
                let end = matching_brace(&css, at)?;
                let matches = head.split(',').any(|part| part.trim() == selector);
                if matches {
                    return Some(declarations(&css[at + 1..end]));
                }
                // Look inside at-rules (`@layer base { :root { … } }`).
                if head.starts_with('@') {
                    boundary = at + 1;
                    at += 1;
                    continue;
                }
                at = end + 1;
                boundary = at;
                continue;
            }
            b'}' | b';' => boundary = at + 1,
            _ => {}
        }
        at += 1;
    }
    None
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn matching_brace(css: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in css.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The `--name: value;` declarations of a block's body.
fn declarations(body: &str) -> Block {
    let mut block = Block::default();
    for declaration in body.split(';') {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let Some(name) = name.trim().strip_prefix("--") else {
            continue;
        };
        let value = value.trim();
        if name == "radius" {
            block.radius = length(value);
        } else if let Some(color) = color(value) {
            block.colors.insert(name.to_string(), color);
        }
    }
    block
}

/// `0.625rem`, `10px` → pixels (a rem is 16 px).
fn length(value: &str) -> Option<f32> {
    let value = value.trim();
    if let Some(rem) = value.strip_suffix("rem") {
        return rem.trim().parse::<f32>().ok().map(|rem| rem * 16.);
    }
    if let Some(px) = value.strip_suffix("px") {
        return px.trim().parse().ok();
    }
    value.parse::<f32>().ok().filter(|v| *v == 0.)
}

/// A CSS color: `oklch(…)`, `hsl(…)`, bare `H S% L%`, `rgb(…)` or hex.
pub fn color(value: &str) -> Option<Hsla> {
    let value = value.trim().trim_end_matches("!important").trim();
    let lower = value.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        return hex_color(hex);
    }
    let call = |name: &str| {
        lower
            .strip_prefix(name)
            .and_then(|rest| rest.trim_start().strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
            .map(str::to_string)
    };
    if let Some(args) = call("oklch") {
        let (parts, a) = arguments(&args)?;
        let [l, c, h] = parts[..] else { return None };
        let l = number(l, 1.)?;
        let c = number(c, 0.4)?;
        let h = if h == "none" { 0. } else { number(h, 360.)? };
        return Some(oklch(l, c, h, a));
    }
    if let Some(args) = call("hsla").or_else(|| call("hsl")) {
        let (parts, a) = arguments(&args)?;
        let [h, s, l] = parts[..] else { return None };
        return Some(hsl(number(h, 360.)?, number(s, 1.)?, number(l, 1.)?, a));
    }
    if let Some(args) = call("rgba").or_else(|| call("rgb")) {
        let (parts, a) = arguments(&args)?;
        let [r, g, b] = parts[..] else { return None };
        return Some(
            Rgba {
                r: number(r, 255.)? / 255.,
                g: number(g, 255.)? / 255.,
                b: number(b, 255.)? / 255.,
                a,
            }
            .into(),
        );
    }
    // shadcn v3: `240 10% 3.9%`.
    let parts: Vec<&str> = lower.split_whitespace().collect();
    if let [h, s, l] = parts[..]
        && s.ends_with('%')
        && l.ends_with('%')
    {
        return Some(hsl(number(h, 360.)?, number(s, 1.)?, number(l, 1.)?, 1.));
    }
    None
}

/// A function's arguments (comma or space separated) and its alpha (`/ a`
/// or a fourth argument; 1 when none).
fn arguments(args: &str) -> Option<(Vec<&str>, f32)> {
    let (main, alpha) = match args.split_once('/') {
        Some((main, alpha)) => (main, Some(alpha.trim())),
        None => (args, None),
    };
    let mut parts: Vec<&str> = main
        .split([',', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let alpha = match alpha {
        Some(alpha) => number(alpha, 1.)?,
        None if parts.len() == 4 => number(parts.pop()?, 1.)?,
        None => 1.,
    };
    Some((parts, alpha.clamp(0., 1.)))
}

/// A number, or a percentage of `whole` (`50%` of 1 is 0.5). Angles may
/// carry `deg`.
fn number(text: &str, whole: f32) -> Option<f32> {
    let text = text.trim();
    if let Some(percent) = text.strip_suffix('%') {
        return percent.trim().parse::<f32>().ok().map(|p| p / 100. * whole);
    }
    text.trim_end_matches("deg").parse().ok()
}

fn hex_color(hex: &str) -> Option<Hsla> {
    let digit = |i: usize| u8::from_str_radix(hex.get(i..i + 1)?, 16).ok();
    let pair = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    let (r, g, b, a) = match hex.len() {
        3 | 4 => (
            digit(0)? * 17,
            digit(1)? * 17,
            digit(2)? * 17,
            if hex.len() == 4 { digit(3)? * 17 } else { 255 },
        ),
        6 | 8 => (
            pair(0)?,
            pair(2)?,
            pair(4)?,
            if hex.len() == 8 { pair(6)? } else { 255 },
        ),
        _ => return None,
    };
    Some(
        Rgba {
            r: r as f32 / 255.,
            g: g as f32 / 255.,
            b: b as f32 / 255.,
            a: a as f32 / 255.,
        }
        .into(),
    )
}

/// OKLCH → sRGB, each channel clipped (as a browser on an sRGB display).
pub fn oklch(l: f32, c: f32, h: f32, alpha: f32) -> Hsla {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let bl = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    let encode = |x: f32| {
        let x = x.clamp(0., 1.);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    Rgba {
        r: encode(r),
        g: encode(g),
        b: encode(bl),
        a: alpha,
    }
    .into()
}

fn hsl(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla {
        h: (h.rem_euclid(360.)) / 360.,
        s: s.clamp(0., 1.),
        l: l.clamp(0., 1.),
        a,
    }
}

/// Relative lightness, 0 (black) … 1 (white).
fn luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    0.2126 * rgba.r + 0.7152 * rgba.g + 0.0722 * rgba.b
}

pub(crate) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.,
    }
    .into()
}

pub(crate) fn alpha(color: Hsla, a: f32) -> Hsla {
    Hsla { a, ..color }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;
    use glint_platform::num::saturate;

    fn rgb(color: Hsla) -> (u8, u8, u8) {
        let rgba = Rgba::from(color);
        (
            saturate::<u8>((rgba.r * 255.).round()),
            saturate::<u8>((rgba.g * 255.).round()),
            saturate::<u8>((rgba.b * 255.).round()),
        )
    }

    #[test]
    fn colors_in_every_form_shadcn_writes() {
        // Tailwind v4's emerald-500 and neutral-900, as the palette has them.
        assert_eq!(
            rgb(color("oklch(69.6% 0.17 162.48)").unwrap()),
            (0x00, 0xBC, 0x7D)
        );
        assert_eq!(rgb(color("oklch(0.205 0 0)").unwrap()), (0x17, 0x17, 0x17));
        let border = color("oklch(1 0 0 / 10%)").unwrap();
        assert_eq!(rgb(border), (255, 255, 255));
        assert!((border.a - 0.1).abs() < 1e-4);
        // shadcn v3's bare HSL, and hsl().
        assert_eq!(rgb(color("240 10% 3.9%").unwrap()), (9, 9, 11));
        assert_eq!(rgb(color("hsl(0 0% 100%)").unwrap()), (255, 255, 255));
        assert_eq!(rgb(color("hsl(240, 5.9%, 10%)").unwrap()), (24, 24, 27));
        assert_eq!(rgb(color("#09090b").unwrap()), (9, 9, 11));
        assert_eq!(rgb(color("#fff").unwrap()), (255, 255, 255));
        assert_eq!(rgb(color("rgb(10 20 30)").unwrap()), (10, 20, 30));
        assert!((color("rgba(10, 20, 30, 0.5)").unwrap().a - 0.5).abs() < 1e-4);
        for not_a_color in ["", "0.5rem", "var(--x)", "Inter, sans-serif", "1px solid"] {
            assert_eq!(color(not_a_color), None, "{not_a_color:?}");
        }
    }

    const ZINC: &str = r#"
/* shadcn's zinc theme, as ui.shadcn.com/themes gives it */
@layer base {
  :root {
    --background: oklch(1 0 0);
    --foreground: oklch(0.141 0.005 285.823);
    --card: oklch(1 0 0);
    --primary: oklch(0.21 0.006 285.885);
    --primary-foreground: oklch(0.985 0 0);
    --muted-foreground: oklch(0.552 0.016 285.938);
    --border: oklch(0.92 0.004 286.32);
    --destructive: oklch(0.577 0.245 27.325);
    --radius: 0.625rem;
  }
  .dark {
    --background: oklch(0.141 0.005 285.823);
    --foreground: oklch(0.985 0 0);
    --card: oklch(0.21 0.006 285.885);
    --popover: oklch(0.21 0.006 285.885);
    --primary: oklch(0.92 0.004 286.32);
    --primary-foreground: oklch(0.21 0.006 285.885);
    --accent: oklch(0.274 0.006 286.033);
    --border: oklch(1 0 0 / 10%);
    --ring: oklch(0.552 0.016 285.938);
  }
}
@theme inline { --color-background: var(--background); }
"#;

    #[test]
    fn a_file_gives_its_light_and_dark_themes() {
        let zinc = themes("zinc-tweak", ZINC);
        let names: Vec<&str> = zinc.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, ["Zinc Tweak Light", "Zinc Tweak Dark"]);
        let (light, dark) = (&zinc[0], &zinc[1]);
        assert_eq!(light.appearance, Appearance::Light);
        assert_eq!(dark.appearance, Appearance::Dark);
        // Where shadcn's variables say.
        assert_eq!(rgb(dark.surface.canvas), (9, 9, 11), "background");
        assert_eq!(
            rgb(dark.surface.panel),
            rgb(dark.terminal.background),
            "card"
        );
        assert_eq!(rgb(dark.surface.elevated), (24, 24, 27), "popover");
        assert_eq!(rgb(dark.text.primary), (250, 250, 250), "foreground");
        // The kit's own colors, as the file says; what it leaves out, from what it has.
        assert_eq!(rgb(dark.shadcn.popover), (24, 24, 27), "popover");
        assert_eq!(rgb(dark.shadcn.accent), (39, 39, 42), "accent");
        assert_eq!(rgb(dark.shadcn.muted), (39, 39, 42), "muted, as accent");
        assert_eq!(rgb(light.shadcn.popover), (255, 255, 255), "as card");
        assert_eq!(
            rgb(dark.accent.primary),
            rgb(dark.editor.caret_top),
            "primary"
        );
        assert_eq!(rgb(dark.accent.on_fill), (24, 24, 27), "primary-foreground");
        assert_eq!(
            rgb(dark.editor.linked_editing),
            rgb(dark.accent.primary),
            "linked tag names in primary"
        );
        assert_eq!(rgb(dark.surface.selected), (39, 39, 42), "accent");
        assert!((dark.border.subtle.a - 0.1).abs() < 1e-3, "border");
        assert_eq!(rgb(light.surface.canvas), (255, 255, 255));
        assert_eq!(
            rgb(light.status.error),
            rgb(light.git.deleted),
            "destructive"
        );
        assert_eq!(light.radius.lg, px(10.), "radius");
        assert_eq!(light.radius.sm, px(6.));
        // What a block does not set stays Nova's: the dark block has no radius.
        assert_eq!(dark.radius.lg, Theme::dark().radius.lg);
        assert_eq!(dark.syntax.keyword, Theme::dark().syntax.keyword);
        // No block, or one without a background: no theme.
        assert!(themes("x", ".other { --background: #000; }").is_empty());
        assert!(themes("x", ":root { --primary: #000; }").is_empty());
        // One block of each look: a dark :root is the dark theme.
        let only_dark = themes("night", ":root { --background: #000; }");
        assert_eq!(only_dark.len(), 1);
        assert_eq!(only_dark[0].name.as_ref(), "Night Dark");
        assert_eq!(hex(0x000000), only_dark[0].surface.canvas);
    }
}
