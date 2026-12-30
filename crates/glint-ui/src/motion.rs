//! Enter animations that respect `theme.motion.animations` and the OS
//! reduce-motion preference.
//!
//! ```ignore
//! use glint_ui::motion;
//! motion::popup_enter(div().child(popup), ("popup", entity_id), cx)
//! ```

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, IntoElement, ParentElement as _,
    Styled, div, ease_out_quint, px,
};

use crate::style::animations_enabled;

/// Vertical distance a popup rises while it fades in (DESIGN.md: 4px).
pub const POPUP_ENTER_OFFSET: f32 = 4.;

/// Fades `element` in over `theme.motion.base` (100 ms) while it rises
/// [`POPUP_ENTER_OFFSET`] px into place. Without animations (theme switch or
/// OS reduce motion) the element is returned in its final state.
///
/// The animation runs once per mount: keep `id` stable while the popup is open.
/// While animating, `element` sits in a column wrapper that passes its size
/// limits through (`min_h_0`, `max_w_full`), so a popup can still shrink to
/// fit a short window.
pub fn popup_enter<E>(element: E, id: impl Into<ElementId>, cx: &App) -> AnyElement
where
    E: IntoElement + 'static,
{
    let t = glint_theme::theme(cx);
    if !animations_enabled(t, cx) {
        return element.into_any_element();
    }
    let animation = Animation::new(t.motion.base).with_easing(ease_out_quint());
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .max_w_full()
        .child(element)
        .with_animation(id, animation, |el, progress| {
            let p = progress.clamp(0., 1.);
            el.opacity(p)
                .relative()
                .top(px((1. - p) * POPUP_ENTER_OFFSET))
        })
        .into_any_element()
}

/// Fades `element` in over `theme.motion.fast` (80 ms), for hover cards and
/// small reveals.
pub fn fade_in<E>(element: E, id: impl Into<ElementId>, cx: &App) -> AnyElement
where
    E: IntoElement + 'static,
{
    let t = glint_theme::theme(cx);
    if !animations_enabled(t, cx) {
        return element.into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .max_w_full()
        .child(element)
        .with_animation(id, Animation::new(t.motion.fast), |el, p| el.opacity(p))
        .into_any_element()
}
