//! What the Machines page and the list of what is left on a machine both draw: a machine's state, and
//! whether Auto may start tasks there.

use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};

use crate::machine_setup::{Left, Reach, Report};

/// The colour of the dot before a machine's state.
fn state_color(report: &Report, t: &glint_theme::Theme) -> Hsla {
    match (&report.reach, report.left()) {
        (Reach::Unchecked | Reach::Checking, _) | (Reach::Online, Left::Asking) => t.text.faint,
        (Reach::Unreachable(_) | Reach::VersionsDiffer(_), _) => t.status.error,
        (Reach::Online, Left::Things(0)) => t.status.success,
        (Reach::Online, Left::Things(_)) => t.status.warning,
    }
}

/// A state with its dot.
pub(crate) fn state_line(
    report: &Report,
    text: impl Into<SharedString>,
    t: &glint_theme::Theme,
) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .child(
            div()
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(state_color(report, t)),
        )
        .child(div().min_w_0().child(text.into()))
}

/// The two values of New tasks for a machine: the select, and beside it why it cannot be changed.
pub(crate) fn auto_select(
    id: &'static str,
    auto: bool,
    locked: Option<String>,
    locale: Locale,
    on_pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let values = [
        tr!(locale, "Only when I choose it"),
        tr!(locale, "Auto may start them here"),
    ];
    let select = Select::new(id)
        .size(SelectSize::Sm)
        .accessibility_label(tr!(locale, "New tasks"))
        .options(values.map(SelectOption::new))
        .selected(usize::from(auto))
        .disabled(locked.is_some())
        .on_change(move |ix, window, cx| on_pick(*ix == 1, window, cx));
    div()
        .id(SharedString::from(format!("{id}-why")))
        .flex()
        .child(select)
        .when_some(locked, |cell, why| {
            cell.tip(move |_, _| glint_ui::tooltip(why.clone()))
        })
        .into_any_element()
}

/// Why the New tasks of a machine cannot be changed: it is the last one, or the project chose.
pub(crate) fn auto_locked(by_project: bool, last: bool, locale: Locale) -> Option<String> {
    if by_project {
        return Some(tr!(locale, "This project's own settings choose the machines.").to_owned());
    }
    last.then(|| tr!(locale, "Auto needs one machine").to_owned())
}
