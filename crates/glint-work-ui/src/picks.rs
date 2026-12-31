//! The pickers of a task, one look for all of them: the agent of a role and the machine it runs on,
//! in the open task's Roles and in New Task. Both are the kit's `Select`, with the same rows.

use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};

/// How wide a machine's name may be in the list, so the list stays inside a narrow panel.
const NAME_AT_MOST: gpui_kit::Pixels = px(150.);

/// How wide what stands beside it may be.
const BESIDE_AT_MOST: gpui_kit::Pixels = px(120.);

/// One row of a list of machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachinePick {
    /// What the `machine` field gets: `auto`, `local` or a machine's id.
    pub value: String,
    /// "Auto", "This Mac", "Home PC".
    pub name: String,
    /// What stands at the right, small: "1/4", "no Glint there".
    pub beside: String,
    /// The whole sentence, for the tooltip and for a screen reader: "Old laptop · no Glint there:
    /// connect it by code".
    pub whole: String,
    /// It is the one picked.
    pub picked: bool,
    /// It cannot take the task: the row is dimmed.
    pub cannot: bool,
}

impl MachinePick {
    /// A row with `beside` at its right, that says no more than it shows.
    pub fn new(value: impl Into<String>, name: impl Into<String>, beside: &str) -> Self {
        let name = name.into();
        let whole = match beside {
            "" => name.clone(),
            beside => format!("{name} · {beside}"),
        };
        Self {
            value: value.into(),
            name,
            beside: beside.to_owned(),
            whole,
            picked: false,
            cannot: false,
        }
    }

    /// The row of a machine that cannot take the task, for `why`.
    pub fn refused(self, why: &super::places::CannotTake, locale: Locale) -> Self {
        Self {
            beside: why.short(locale),
            whole: format!("{} · {}", self.name, why.text(locale)),
            cannot: true,
            ..self
        }
    }

    fn row(&self, ix: usize, cx: &App) -> impl IntoElement + use<> {
        let t = glint_theme::theme(cx);
        let whole = SharedString::from(self.whole.clone());
        div()
            .id(("machine-pick", ix))
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(px(14.))
            .child(
                div()
                    .max_w(NAME_AT_MOST)
                    .truncate()
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .max_w(BESIDE_AT_MOST)
                    .truncate()
                    .text_size(px(11.))
                    .text_color(t.text.muted)
                    .child(self.beside.clone()),
            )
            // What the row does not show whole is in its tooltip.
            .when(self.cannot, |row| {
                row.tip(move |_, _| glint_ui::tooltip(whole.clone()))
            })
    }
}

/// The machine of a task: `picks`, under `heading` when there is one. The caller says what the
/// button shows (`Select::value`).
pub(crate) fn machine_select(
    id: &'static str,
    picks: Vec<MachinePick>,
    heading: Option<String>,
    on_pick: impl Fn(String, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Select {
    Select::new(id)
        .size(SelectSize::Sm)
        .when_some(heading, Select::heading)
        .options(picks.iter().enumerate().map(|(ix, pick)| {
            SelectOption::new(pick.whole.clone())
                .disabled(pick.cannot)
                .content(pick.row(ix, cx))
        }))
        .selected(picks.iter().position(|pick| pick.picked))
        .on_change(move |ix, window, cx| {
            if let Some(pick) = picks.get(*ix) {
                on_pick(pick.value.clone(), window, cx);
            }
        })
}

/// The agent of a role: the project's choice (`project`, by name; it hands `None`), a line, then
/// `agents` as (id, name). The caller says what the button shows (`Select::value`).
pub(crate) fn agent_select(
    id: &'static str,
    project: &str,
    agents: Vec<(String, String)>,
    picked: Option<&str>,
    locale: Locale,
    on_pick: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
) -> Select {
    // The project's choice is the first row, the agents follow it.
    let selected = match picked {
        None => Some(0),
        Some(picked) => agents
            .iter()
            .position(|(agent, _)| agent == picked)
            .map(|ix| ix + 1),
    };
    Select::new(id)
        .size(SelectSize::Sm)
        .option(SelectOption::new(tr!(
            locale,
            "Project's choice ({agent})",
            agent = project
        )))
        .separator()
        .options(
            agents
                .iter()
                .map(|(_, name)| SelectOption::new(name.clone())),
        )
        .selected(selected)
        .on_change(move |ix, window, cx| {
            let agent = ix
                .checked_sub(1)
                .and_then(|ix| agents.get(ix))
                .map(|(agent, _)| agent.clone());
            on_pick(agent, window, cx);
        })
}
