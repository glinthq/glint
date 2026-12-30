//! Lucide icons tinted with a theme color.
//!
//! ```ignore
//! use glint_ui::{icon, IconName};
//! div().child(icon(IconName::Search, px(16.), t.text.muted))
//! ```
//!
//! Icons are monochrome SVGs from [`crate::Assets`]; the color is the text color
//! of the SVG element.

use gpui_kit::{Hsla, Pixels, Styled, Svg, svg};

use crate::assets::IconNamed;

/// A square Lucide icon of `size`, tinted `color`.
pub fn icon(name: impl IconNamed, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .flex_none()
        .size(size)
        .text_color(color)
}
