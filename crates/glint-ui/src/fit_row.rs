//! A row of a summary and its actions that fits any width by one rule.
//!
//! Wide, everything shows whole: "1 file changed +8 −0", then buttons with icon and
//! label. As the row narrows it gives way in steps, each tried only when the one before
//! does not fit:
//!
//! 1. the summary takes its short form ("+8 −0");
//! 2. the buttons show only their icons, their labels in tooltips;
//! 3. buttons leave from the end into a "…" menu, where they keep their labels.
//!
//! The steps are a pure function, [`fit`], over the widths the row measured, so every
//! place that has such a row narrows the same way, and the rule is tested apart from
//! drawing. T3 Code's composer controls narrow by the same steps.
//!
//! ```ignore
//! FitRow::new("agent-worktree-bar")
//!     .leading(IconName::GitBranch)
//!     .lead(vec![("1 file changed".into(), muted), ("+8".into(), green)])
//!     .lead_short(vec![("+8".into(), green)])
//!     .action(RowAction::new("review", IconName::FileDiff, "Review", on_review))
//!     .action(RowAction::new("merge", IconName::GitMerge, "Merge", on_merge).primary())
//! ```

use std::cell::Cell;
use std::rc::Rc;

use crate::Says as _;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Styled, TextRun, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::{IconName, icon};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The space between the row's parts.
pub const FIT_GAP: Pixels = px(6.);
/// The kit's `xs` button with only an icon is this wide.
const ICON_BUTTON: Pixels = px(21.);
/// The kit's `xs` button with icon and label: 1px borders, its padding beside the icon and
/// beside the words, the icon, and the gap between the two.
const BUTTON_CHROME: Pixels = px(2. + 5.25 + 7. + 10.5 + 3.5);
/// How big its words are.
const BUTTON_TEXT: Pixels = px(10.5);
/// Rounding in the measured widths, so a row that just fits is not drawn clipped.
const SLACK: Pixels = px(2.);

/// How much of a row shows, from [`fit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The summary and every button whole.
    Whole,
    /// The summary's short form, every button whole.
    Short,
    /// The summary's short form, the buttons as icons.
    Icons,
    /// The summary's short form, the first `n` buttons as icons, the rest in "…".
    Overflow(usize),
}

impl Fit {
    /// Whether the summary shows its short form.
    pub fn short(self) -> bool {
        self != Fit::Whole
    }

    /// Whether the buttons show their labels.
    pub fn labels(self) -> bool {
        matches!(self, Fit::Whole | Fit::Short)
    }

    /// How many of `count` buttons show in the row; the rest are in "…".
    pub fn shown(self, count: usize) -> usize {
        match self {
            Fit::Overflow(n) => n.min(count),
            _ => count,
        }
    }
}

/// The widths [`fit`] weighs. Each part's own width, without the gaps between parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FitWidths {
    /// The summary, whole (its leading icon included).
    pub lead: Pixels,
    /// The summary's short form (its leading icon included).
    pub lead_short: Pixels,
    /// Each button: whole, and as an icon only.
    pub actions: Vec<(Pixels, Pixels)>,
    /// What always shows after the buttons (a checks icon, "Auto-merge"), gaps included.
    pub fixed: Pixels,
    /// The space between two parts of the row.
    pub gap: Pixels,
    /// The "…" button's width.
    pub more: Pixels,
}

/// What of a row shows in `room`: the first of the steps in the module's doc that fits.
/// A row that fits nothing still shows its short summary and the "…" menu. The buttons
/// stay in the order given: the last ones leave first.
pub fn fit(room: Pixels, widths: &FitWidths) -> Fit {
    let parts = |lead: Pixels, buttons: Pixels, count: usize| {
        lead + buttons + widths.fixed + widths.gap * count as f32 + SLACK
    };
    let count = widths.actions.len();
    let whole: Pixels = widths.actions.iter().map(|(whole, _)| *whole).sum();
    if parts(widths.lead, whole, count) <= room {
        return Fit::Whole;
    }
    if parts(widths.lead_short, whole, count) <= room {
        return Fit::Short;
    }
    let icons: Pixels = widths.actions.iter().map(|(_, icon)| *icon).sum();
    if parts(widths.lead_short, icons, count) <= room {
        return Fit::Icons;
    }
    for shown in (0..count).rev() {
        let icons: Pixels = widths.actions[..shown].iter().map(|(_, icon)| *icon).sum();
        if parts(widths.lead_short, icons + widths.more, shown + 1) <= room {
            return Fit::Overflow(shown);
        }
    }
    Fit::Overflow(0)
}

/// One button of a [`FitRow`]: an icon and a label, whole, as an icon or as a row of the
/// "…" menu.
pub struct RowAction {
    id: SharedString,
    icon: IconName,
    label: SharedString,
    primary: bool,
    disabled: Option<SharedString>,
    tooltip: Option<SharedString>,
    loading: bool,
    on_click: ClickHandler,
}

impl RowAction {
    /// A button whose element id and debug selector are `id`.
    pub fn new(
        id: impl Into<SharedString>,
        icon: IconName,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            primary: false,
            disabled: None,
            tooltip: None,
            loading: false,
            on_click: Rc::new(on_click),
        }
    }

    /// Kit's primary fill, for the row's main step; the others are outlined.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Dimmed, with why in its tooltip.
    pub fn disabled_because(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        self.disabled = reason.map(Into::into);
        self
    }

    /// Dimmed with no reason given.
    pub fn disabled(mut self, disabled: bool) -> Self {
        if disabled && self.disabled.is_none() {
            self.disabled = Some(SharedString::default());
        }
        self
    }

    /// A tooltip of its own; an icon-only button shows its label otherwise.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Kit's spinner in place of the icon.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    fn render(self, labels: bool) -> AnyElement {
        let id = self.id.clone();
        let tooltip = match (&self.disabled, &self.tooltip) {
            (Some(reason), _) if !reason.is_empty() => Some(reason.clone()),
            (_, Some(tooltip)) => Some(tooltip.clone()),
            _ if !labels => Some(self.label.clone()),
            _ => None,
        };
        let on_click = self.on_click.clone();
        let button = Button::new(ElementId::Name(self.id.clone()))
            .size(if labels {
                ButtonSize::Xs
            } else {
                ButtonSize::IconXs
            })
            .icon(self.icon)
            .loading(self.loading)
            .when(self.primary, |button| button.primary())
            .when(!self.primary, |button| button.outline())
            .when(labels, |button| button.label(self.label.clone()))
            .when(!labels, |button| {
                button.accessibility_label(self.label.clone())
            })
            .disabled(self.disabled.is_some())
            .when_some(tooltip, |button, tooltip| button.says(tooltip))
            .on_click(move |event, window, cx| on_click(event, window, cx));
        div()
            .debug_selector(move || id.to_string())
            .flex_none()
            .child(button)
            .into_any_element()
    }
}

/// A summary with its actions, as one line that narrows by [`fit`]: the bar over a
/// chat's field (what its worktree changed: Review, Merge, Pull Request) and any other
/// row of a status and its buttons.
///
/// shadcn: none: the kit's `Button`s and a `DropdownMenu` in a row; shadcn has no
/// component that narrows a row of buttons to icons and a "…" menu.
#[derive(IntoElement)]
pub struct FitRow {
    id: ElementId,
    leading: Option<(IconName, Hsla)>,
    lead: Vec<(SharedString, Hsla)>,
    lead_short: Option<Vec<(SharedString, Hsla)>>,
    actions: Vec<RowAction>,
    extras: Vec<(AnyElement, Pixels)>,
    more_tooltip: SharedString,
}

impl FitRow {
    /// An empty row; `id` names its measured width and its "…" menu.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            leading: None,
            lead: Vec::new(),
            lead_short: None,
            actions: Vec::new(),
            extras: Vec::new(),
            more_tooltip: "More Actions".into(),
        }
    }

    /// A 12px icon before the summary.
    pub fn leading(mut self, name: IconName, color: Hsla) -> Self {
        self.leading = Some((name, color));
        self
    }

    /// The summary, as runs of text in their colors. The first run gives way with "…"
    /// when even the short form does not fit.
    pub fn lead(mut self, runs: Vec<(SharedString, Hsla)>) -> Self {
        self.lead = runs;
        self
    }

    /// The summary's short form; the whole one when not set.
    pub fn lead_short(mut self, runs: Vec<(SharedString, Hsla)>) -> Self {
        self.lead_short = Some(runs);
        self
    }

    /// A button, after those added before it. The last ones go into "…" first.
    pub fn action(mut self, action: RowAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Buttons, after those added before them.
    pub fn actions(mut self, actions: impl IntoIterator<Item = RowAction>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// Something that always shows after the buttons, `width` wide.
    pub fn extra(mut self, element: AnyElement, width: Pixels) -> Self {
        self.extras.push((element, width));
        self
    }

    /// The "…" button's tooltip (translated by the caller).
    pub fn more_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.more_tooltip = tooltip.into();
        self
    }
}

/// The width of `text` drawn at `size` in the window's current font.
pub fn text_width(text: &str, size: Pixels, window: &Window) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let style = window.text_style();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), size, &[run], None)
        .width
}

/// The width of a summary's runs, `gap` apart, after its leading icon.
fn runs_width(
    runs: &[(SharedString, Hsla)],
    leading: bool,
    size: Pixels,
    window: &Window,
) -> Pixels {
    let words: Pixels = runs
        .iter()
        .map(|(text, _)| text_width(text, size, window))
        .sum();
    let gaps = px(4.) * runs.len().saturating_sub(1) as f32;
    let icon = if leading { px(12.) + FIT_GAP } else { px(0.) };
    icon + words + gaps
}

impl RenderOnce for FitRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let size = t.font.ui_size_sm;
        let short = self.lead_short.clone().unwrap_or_else(|| self.lead.clone());
        let leading = self.leading.is_some();
        let widths = FitWidths {
            lead: runs_width(&self.lead, leading, size, window),
            lead_short: runs_width(&short, leading, size, window),
            actions: self
                .actions
                .iter()
                .map(|action| {
                    let label = text_width(&action.label, BUTTON_TEXT, window);
                    (BUTTON_CHROME + label, ICON_BUTTON)
                })
                .collect(),
            fixed: self.extras.iter().map(|(_, width)| *width + FIT_GAP).sum(),
            gap: FIT_GAP,
            more: ICON_BUTTON,
        };
        // The room the row had when last drawn: the first frame shows it whole, the
        // next one fits it to what it measured.
        let room = window.use_keyed_state(
            ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "room".into()),
            cx,
            |_, _| Rc::new(Cell::new(Pixels::MAX)),
        );
        let measured = room.read(cx).clone();
        let shown = fit(measured.get(), &widths);
        let runs = if shown.short() { short } else { self.lead };
        let count = self.actions.len();
        let mut actions = self.actions;
        let hidden = actions.split_off(shown.shown(count));
        let labels = shown.labels();
        let lead = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(4.))
            .children(runs.into_iter().enumerate().map(|(index, (text, color))| {
                div()
                    .when(index == 0, |run| run.min_w_0().truncate())
                    .when(index > 0, |run| run.flex_none())
                    .text_color(color)
                    .child(text)
            }));
        let more = (!hidden.is_empty()).then(|| {
            // A button that cannot act now keeps saying why in "…": its reason under its
            // label. One that is busy (a spinner in the row) cannot be clicked twice.
            let rows: Vec<(SharedString, IconName, Option<SharedString>, ClickHandler)> = hidden
                .into_iter()
                .map(|action| {
                    let dimmed = match action.disabled {
                        Some(reason) => Some(reason),
                        None if action.loading => Some(SharedString::default()),
                        None => None,
                    };
                    (action.label, action.icon, dimmed, action.on_click)
                })
                .collect();
            let id = ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "more".into());
            div()
                .debug_selector({
                    let id = self.id.clone();
                    move || format!("{id}-more")
                })
                .flex_none()
                .child(
                    Button::new(id)
                        .ghost()
                        .size(ButtonSize::IconXs)
                        .icon(IconName::Ellipsis)
                        .accessibility_label(self.more_tooltip.clone())
                        .says(self.more_tooltip.clone())
                        .dropdown_menu_with_anchor(
                            gpui_kit::Anchor::TopRight,
                            move |mut menu, _, _| {
                                for (label, icon, dimmed, on_click) in rows.clone() {
                                    let item = match dimmed {
                                        Some(reason) if !reason.is_empty() => {
                                            PopupMenuItem::element(move |_, cx| {
                                                crate::menu::described(
                                                    label.clone(),
                                                    reason.clone(),
                                                    cx,
                                                )
                                                .max_w(px(280.))
                                            })
                                            .icon(icon)
                                            .disabled(true)
                                        }
                                        dimmed => PopupMenuItem::new(label)
                                            .icon(icon)
                                            .disabled(dimmed.is_some()),
                                    };
                                    menu = menu.item(item.on_click(move |event, window, cx| {
                                        on_click(event, window, cx)
                                    }));
                                }
                                menu
                            },
                        ),
                )
        });
        div()
            .id(self.id.clone())
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(FIT_GAP)
            .text_size(size)
            .child(
                gpui_kit::canvas(
                    {
                        move |bounds, window, cx| {
                            let width = bounds.size.width;
                            if measured.replace(width) != width {
                                room.update(cx, |_, cx| cx.notify());
                                window.refresh();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when_some(self.leading, |row, (name, color)| {
                row.child(icon(name, px(12.), color).flex_none())
            })
            .child(lead)
            .children(actions.into_iter().map(|action| action.render(labels)))
            .children(more)
            .children(self.extras.into_iter().map(|(element, _)| element))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::num::saturate;

    fn widths() -> FitWidths {
        // "1 file changed +8 −0" and Review, Merge, Pull Request, as drawn at 11px.
        FitWidths {
            lead: px(140.),
            lead_short: px(60.),
            actions: vec![
                (px(70.), ICON_BUTTON),
                (px(64.), ICON_BUTTON),
                (px(100.), ICON_BUTTON),
            ],
            fixed: px(0.),
            gap: FIT_GAP,
            more: ICON_BUTTON,
        }
    }

    /// The summary, whole or short, and how many of the buttons show, with labels or as icons.
    #[test]
    fn a_row_gives_way_in_steps() {
        let row = widths();
        let checks = FitWidths {
            fixed: px(26.),
            ..widths()
        };
        let narrow_more = FitWidths {
            more: px(14.),
            ..widths()
        };
        let no_buttons = FitWidths {
            actions: Vec::new(),
            ..widths()
        };
        #[rustfmt::skip]
        let cases = [
            ("everything, and not a pixel more", &row, 394., "whole, 3 labels"),
            ("the summary shortens before any button", &row, 393., "short, 3 labels"),
            ("the short summary and every button", &row, 314., "short, 3 labels"),
            ("buttons turn to icons before any leaves", &row, 313., "short, 3 icons"),
            ("three icons", &row, 143., "short, 3 icons"),
            // Two icons and "…" are as wide as three icons, so one of them shows.
            ("the last buttons go into the menu", &row, 142., "short, 1 icons"),
            ("a narrower \"…\" leaves room for two", &narrow_more, 142., "short, 2 icons"),
            ("only \"…\"", &row, 115., "short, 0 icons"),
            ("room for nothing", &row, 10., "short, 0 icons"),
            ("what always shows takes its room first", &checks, 419., "short, 3 labels"),
            ("what always shows and the rest", &checks, 420., "whole, 3 labels"),
            ("a summary alone", &no_buttons, 142., "whole, 0 labels"),
            ("a summary alone that shortens", &no_buttons, 141., "short, 0 labels"),
        ];
        for (what, widths, room, want) in cases {
            let fit = fit(px(room), widths);
            let summary = if fit.short() { "short" } else { "whole" };
            let buttons = if fit.labels() { "labels" } else { "icons" };
            let shows = format!("{summary}, {} {buttons}", fit.shown(widths.actions.len()));
            assert_eq!(shows, want, "{what}: {room}");
        }
    }

    #[test]
    fn narrowing_never_shows_more() {
        // As the room shrinks pixel by pixel, the steps only go one way.
        let order = |fit: Fit| match fit {
            Fit::Whole => 100,
            Fit::Short => 99,
            Fit::Icons => 98,
            Fit::Overflow(n) => saturate::<i32>(n),
        };
        let mut last = i32::MAX;
        for room in (0..600).rev() {
            let now = order(fit(px(room as f32), &widths()));
            assert!(now <= last, "room {room}: {now} after {last}");
            last = now;
        }
    }
}
