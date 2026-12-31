//! "Machines": the popup with this computer and the other ones that agents run on.
//!
//! - **The field** takes the six digits another computer shows (they pair at once), `user@host` for
//!   one reached over SSH, or a word that filters the list.
//! - **The list**: the computers nearby that show a code now, this computer, the machines of
//!   `glint.machines`, and Add over SSH.
//! - **Under it**, the selected machine: what is left before tasks can run there, how many agents
//!   at once, whether Auto may start tasks there, who is signed in, and Check, Rename…, Forget….
//!
//! The workspace makes what is shown ([`Shown`]) and does what is asked for ([`MachineAct`]).

use std::rc::Rc;

use glint_agent::Agent;
use glint_kit::button::Button;
use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr, trn};
use glint_link::find::Via;
use glint_platform::num::saturate;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, Task, Window, div, px,
};

use crate::machine_setup::{Found, Left, Program, Reach, Report, Who, ours_is_older, system_name};
use crate::profiles_picker::{Account, mark};

/// The id of this computer among the machines.
pub const HERE: &str = "local";

/// How a machine is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reached {
    /// It is this computer.
    Here,
    /// Its Glint was paired by code.
    Code,
    /// Over SSH, at this target.
    Ssh(String),
}

/// One machine of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineEntry {
    /// Its id in `glint.machines`; [`HERE`] for this computer.
    pub id: String,
    /// Its name ("Home PC").
    pub name: String,
    /// How it is reached.
    pub reached: Reached,
    /// What is known of it.
    pub report: Report,
    /// The tasks' agents that run there.
    pub running: usize,
    /// How many may.
    pub limit: usize,
    /// Its host says that someone uses it.
    pub in_use: bool,
    /// Auto may start tasks there: its id is in `glint.work.runOn`.
    pub auto: bool,
    /// The tasks whose agent works there now, by name.
    pub tasks: Vec<String>,
}

impl MachineEntry {
    /// Its system and how it is reached: "Windows · by code".
    fn detail_in(&self, locale: Locale) -> String {
        let system = self.report.platform.map(system_name);
        let reached = match self.reached {
            Reached::Here => None,
            Reached::Code => Some(tr!(locale, "by code")),
            Reached::Ssh(_) => Some(tr!(locale, "over SSH")),
        };
        let parts: Vec<&str> = system.into_iter().chain(reached).collect();
        parts.join(" · ")
    }

    /// "1 of 3 agents".
    fn count_in(&self, locale: Locale) -> String {
        trn!(
            locale,
            self.limit,
            "{busy} of {n} agent",
            "{busy} of {n} agents",
            busy = self.running
        )
    }

    /// Its state in the list. This computer answers always: it has one only while something is left
    /// there.
    fn state_in(&self, locale: Locale) -> Option<String> {
        if self.reached == Reached::Here && !matches!(self.report.left(), Left::Things(1..)) {
            return None;
        }
        let state = self.report.state_in(locale);
        Some(if self.in_use {
            format!("{state} · {}", tr!(locale, "in use"))
        } else {
            state
        })
    }
}

/// A computer on the network that shows a code now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nearby {
    /// Its name.
    pub name: String,
    /// Where it was found.
    pub via: Via,
}

/// How the code in the field is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Pairing {
    /// None is tried.
    #[default]
    None,
    /// It is being tried.
    Trying,
    /// It did not work, and why.
    Failed(String),
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The machines, this computer first.
    pub machines: Vec<MachineEntry>,
    /// The computers nearby.
    pub nearby: Vec<Nearby>,
    /// The code tried.
    pub pairing: Pairing,
    /// The open project's own settings choose the machines of Auto.
    pub auto_by_project: bool,
    /// The open project's own settings choose this computer's limit.
    pub limit_by_project: bool,
}

/// What the page asks the workspace to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineAct {
    /// Pair with the computer that shows this code.
    Pair(String),
    /// Check this SSH target and add it.
    ConnectOver(String),
    /// The page that adds a machine over SSH.
    AddOverSsh,
    /// Ask the machine everything again, and show the list.
    Check(String),
    /// Show the list of what is left there.
    SetUp(String),
    /// Look for a newer Glint here.
    Update,
    /// Run the installer of the program in this computer's terminal.
    InstallHere(Program),
    /// The code that did not pair is being changed: what was said of it is old.
    DropError,
    /// So many agents at once there.
    Limit(String, u32),
    /// Whether Auto may start tasks there.
    Auto(String, bool),
    /// Sign the profile with this key in on the machine.
    SignIn(String, String),
    /// Give the machine this name.
    Rename(String, String),
    /// Take it out of the settings, once asked.
    Forget(String),
}

/// Does what the page was asked for.
pub type MachinesHost = Rc<dyn Fn(MachineAct, &mut Window, &mut App)>;

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Heading(&'static str),
    /// By its place in [`Shown::nearby`].
    Nearby(usize),
    /// By its place in [`Shown::machines`].
    Machine(usize),
    /// `user@host`, or a name from `~/.ssh/config`.
    Target(String),
    AddOverSsh,
}

/// The [`PickerDelegate`] of the Machines page.
pub struct MachinesPicker {
    host: Option<MachinesHost>,
    locale: Locale,
    shown: Shown,
    rows: Vec<Row>,
    selected: usize,
    query: String,
    /// The code tried last: the same six digits are not tried twice by themselves.
    tried: Option<String>,
    /// The machine that gets the name in the field.
    renaming: Option<String>,
    /// The machine that Forget asks about, until the person answers.
    forgetting: Option<String>,
    /// The name of the computer nearby that was chosen: its code is still to be typed.
    chosen: Option<String>,
}

impl MachinesPicker {
    /// The page, speaking `locale`, its acts handed to `host`.
    pub fn new(host: Option<MachinesHost>, shown: Shown, locale: Locale) -> Self {
        let mut picker = Self {
            host,
            locale,
            shown,
            rows: Vec::new(),
            selected: 0,
            query: String::new(),
            tried: None,
            renaming: None,
            forgetting: None,
            chosen: None,
        };
        picker.fill();
        picker
    }

    /// Shows `shown` instead, keeping the selected machine; whether anything changed.
    pub fn set(&mut self, shown: Shown) -> bool {
        if self.shown == shown {
            return false;
        }
        let was = self.identity(self.selected);
        // A code that did not work can be typed again.
        if matches!(shown.pairing, Pairing::Failed(_)) && self.shown.pairing == Pairing::Trying {
            self.tried = None;
        }
        self.shown = shown;
        self.fill();
        if let Some(was) = was
            && let Some(at) =
                (0..self.rows.len()).find(|ix| self.identity(*ix).as_ref() == Some(&was))
        {
            self.selected = at;
        }
        true
    }

    /// The selected machine's id.
    pub fn selected_machine(&self) -> Option<&str> {
        self.selected_entry().map(|machine| machine.id.as_str())
    }

    /// Selects the machine `id`, if it is listed.
    pub fn select(&mut self, id: &str) {
        let is = |row: &Row| matches!(row, Row::Machine(ix) if self.shown.machines[*ix].id == id);
        if let Some(at) = self.rows.iter().position(is) {
            self.selected = at;
        }
    }

    /// Selects Add over SSH.
    pub fn select_add(&mut self) {
        if let Some(at) = self.rows.iter().position(|row| *row == Row::AddOverSsh) {
            self.selected = at;
        }
    }

    /// The rows as shown, each as one line, a heading in capitals (tests).
    pub fn row_texts(&self) -> Vec<String> {
        let line = |parts: Vec<String>| {
            let said: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
            said.join(" · ")
        };
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(heading) => heading.to_uppercase(),
                Row::Machine(ix) => {
                    let machine = &self.shown.machines[*ix];
                    line(vec![
                        machine.name.clone(),
                        machine.detail_in(self.locale),
                        machine.state_in(self.locale).unwrap_or_default(),
                        machine.count_in(self.locale),
                    ])
                }
                row => {
                    let (_, name, detail, end) = self.plain_row(row);
                    line(vec![name, detail, end.unwrap_or_default()])
                }
            })
            .collect()
    }

    /// The line above the rows: how the code is doing.
    pub fn status_text(&self) -> Option<String> {
        let locale = self.locale;
        match &self.shown.pairing {
            Pairing::Trying => return Some(tr!(locale, "Pairing…").to_owned()),
            Pairing::Failed(why) => return Some(why.clone()),
            Pairing::None => {}
        }
        let chosen = self.chosen.as_ref()?;
        Some(tr!(
            locale,
            "Type the code that {name} shows.",
            name = chosen
        ))
    }

    /// The machines as they were given.
    pub fn machines(&self) -> &[MachineEntry] {
        &self.shown.machines
    }

    /// The question that Forget asks now (tests).
    pub fn forget_question(&self) -> Option<String> {
        let machine = self.selected_entry()?;
        (self.forgetting.as_ref() == Some(&machine.id)).then(|| self.question_about(machine))
    }

    fn selected_entry(&self) -> Option<&MachineEntry> {
        match self.rows.get(self.selected)? {
            Row::Machine(ix) => self.shown.machines.get(*ix),
            _ => None,
        }
    }

    /// What tells the row `ix` from others when the rows are made again.
    fn identity(&self, ix: usize) -> Option<String> {
        Some(match self.rows.get(ix)? {
            Row::Heading(_) => return None,
            Row::Nearby(ix) => format!("nearby {}", self.shown.nearby.get(*ix)?.name),
            Row::Machine(ix) => format!("machine {}", self.shown.machines.get(*ix)?.id),
            Row::Target(_) => "target".to_owned(),
            Row::AddOverSsh => "add".to_owned(),
        })
    }

    /// Makes the rows for the query. Digits are a code on its way, and a new name is no filter:
    /// neither hides a row.
    fn fill(&mut self) {
        let locale = self.locale;
        let query = self.query.trim();
        let is_code = query
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c.is_whitespace());
        let word = if is_code || self.renaming.is_some() {
            String::new()
        } else {
            query.to_lowercase()
        };
        let hit = |name: &str| word.is_empty() || name.to_lowercase().contains(&word);
        let nearby: Vec<Row> = (0..self.shown.nearby.len())
            .filter(|ix| hit(&self.shown.nearby[*ix].name))
            .map(Row::Nearby)
            .collect();
        let machines: Vec<Row> = (0..self.shown.machines.len())
            .filter(|ix| hit(&self.shown.machines[*ix].name))
            .map(Row::Machine)
            .collect();
        let target = !word.is_empty()
            && !word.contains(char::is_whitespace)
            && (word.contains('@') || (nearby.is_empty() && machines.is_empty()));
        self.rows = Vec::new();
        if !nearby.is_empty() {
            self.rows
                .push(Row::Heading(tr!(locale, "Computers nearby")));
            self.rows.extend(nearby);
            if !machines.is_empty() {
                self.rows.push(Row::Heading(tr!(locale, "Your machines")));
            }
        }
        self.rows.extend(machines);
        if target {
            self.rows.push(Row::Target(query.to_owned()));
        }
        self.rows.push(Row::AddOverSsh);
        self.selected = self
            .rows
            .iter()
            .position(|row| !matches!(row, Row::Heading(_)))
            .unwrap_or(0);
    }

    /// The icon, the name, the muted words and the end of a row that is not a machine's.
    fn plain_row(&self, row: &Row) -> (IconName, String, String, Option<String>) {
        let locale = self.locale;
        match row {
            Row::Nearby(ix) => {
                let nearby = &self.shown.nearby[*ix];
                let via = match nearby.via {
                    Via::Local => tr!(locale, "on this network"),
                    Via::Tailscale => tr!(locale, "on Tailscale"),
                };
                let end = tr!(locale, "shows a code").to_owned();
                (
                    IconName::Monitor,
                    nearby.name.clone(),
                    via.to_owned(),
                    Some(end),
                )
            }
            Row::Target(target) => (
                IconName::Terminal,
                tr!(locale, "Connect to {target}", target = target),
                tr!(locale, "over SSH").to_owned(),
                None,
            ),
            _ => (
                IconName::Plus,
                tr!(locale, "Add over SSH").to_owned(),
                tr!(locale, "type user@host").to_owned(),
                None,
            ),
        }
    }

    fn question_about(&self, machine: &MachineEntry) -> String {
        tr!(
            self.locale,
            "An agent works on {name} now: {tasks}. If you forget the machine, Glint no longer sees that work.",
            name = &machine.name,
            tasks = machine.tasks.join(", ")
        )
    }

    /// Whether `machine` is the only one that Auto may start tasks on.
    fn is_last_of_auto(&self, machine: &MachineEntry) -> bool {
        machine.auto && self.shown.machines.iter().filter(|m| m.auto).count() == 1
    }

    /// Does `act`, asking first before a machine with an agent at work is forgotten.
    pub fn run(&mut self, act: MachineAct, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let MachineAct::Forget(id) = &act
            && self.forgetting.as_ref() != Some(id)
            && self
                .shown
                .machines
                .iter()
                .any(|machine| machine.id == *id && !machine.tasks.is_empty())
        {
            self.forgetting = Some(id.clone());
            cx.notify();
            return;
        }
        self.forgetting = None;
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(act, window, cx));
        }
    }

    /// Does what the selected row says, when it is not a machine's.
    fn open_row(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        match self.rows.get(self.selected).cloned() {
            Some(Row::Nearby(ix)) => {
                self.chosen = Some(self.shown.nearby[ix].name.clone());
                cx.notify();
            }
            Some(Row::Target(target)) => self.run(MachineAct::ConnectOver(target), window, cx),
            Some(Row::AddOverSsh) => self.run(MachineAct::AddOverSsh, window, cx),
            Some(Row::Machine(_) | Row::Heading(_)) | None => {}
        }
    }

    /// The new name in the field goes to the machine that was being renamed.
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(id) = self.renaming.take() else {
            return;
        };
        let name = self.query.trim().to_owned();
        if !name.is_empty() {
            self.run(MachineAct::Rename(id, name), window, cx);
        }
        clear_field(window, cx);
    }
}

/// The six digits of `query` when it is a whole code (spaces and dashes left out).
pub fn code_in(query: &str) -> Option<String> {
    let digits: String = query
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit())).then_some(digits)
}

/// Empties the field once the picker is free: its delegate cannot reach it.
fn clear_field(window: &mut Window, cx: &mut Context<Picker<MachinesPicker>>) {
    let picker = cx.entity();
    window.defer(cx, move |window, cx| {
        picker.update(cx, |picker, cx| picker.set_query("", window, cx));
    });
}

/// Rename…: the machine's name goes into the field, to be typed over there.
pub fn begin_rename(
    picker: &mut Picker<MachinesPicker>,
    id: &str,
    window: &mut Window,
    cx: &mut Context<Picker<MachinesPicker>>,
) {
    let machines = &picker.delegate.shown.machines;
    let Some(machine) = machines.iter().find(|machine| machine.id == id) else {
        return;
    };
    let name = machine.name.clone();
    picker.delegate.renaming = Some(id.to_owned());
    picker.set_query(name, window, cx);
    picker.delegate.select(id);
    picker.focus(window, cx);
    cx.notify();
}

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

/// The most agents at once that the list offers; a larger number of the settings is listed too.
const MOST: usize = 8;

/// The height of a line of what is said of a machine.
const LINE: Pixels = px(28.);

impl MachinesPicker {
    /// The parts under the list, for `machine`.
    fn render_machine(&self, machine: &MachineEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = self.locale;
        let line = |label: &str, value: AnyElement| {
            div()
                .flex()
                .gap(px(8.))
                .child(
                    // Beside the first of several accounts, not beside their middle.
                    div()
                        .w(px(112.))
                        .h(LINE)
                        .flex_none()
                        .flex()
                        .items_center()
                        .text_color(t.text.faint)
                        .child(label.to_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h(LINE)
                        .flex()
                        .items_center()
                        .child(value),
                )
        };
        div()
            .debug_selector(|| "machines-detail".into())
            .px(px(12.))
            .flex()
            .flex_col()
            .text_size(t.font.ui_size_sm)
            .child(
                div()
                    .pb(px(4.))
                    .text_size(t.font.ui_size)
                    .text_color(t.text.primary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(machine.name.clone()),
            )
            .child(line(tr!(locale, "State"), self.render_state(machine, cx)))
            .child(line(
                tr!(locale, "Agents at once"),
                self.render_limit(machine, cx),
            ))
            .child(line(
                tr!(locale, "New tasks"),
                self.render_auto(machine, cx),
            ))
            .child(line(
                tr!(locale, "Signed in"),
                self.render_accounts(machine, cx),
            ))
            .child(self.render_actions(machine, cx))
            .into_any_element()
    }

    fn act_button(
        id: impl Into<gpui_kit::ElementId>,
        label: impl Into<SharedString>,
        act: MachineAct,
        cx: &mut Context<Picker<Self>>,
    ) -> Button {
        Button::new(id).outline().label(label).on_click(
            cx.listener(move |picker, _, window, cx| picker.delegate.run(act.clone(), window, cx)),
        )
    }

    fn render_state(&self, machine: &MachineEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = self.locale;
        let report = &machine.report;
        let here = machine.reached == Reached::Here;
        let text = if here {
            report.header_here(locale)
        } else {
            report.header_in(locale)
        };
        let fix = match (&report.reach, report.left()) {
            (Reach::VersionsDiffer(theirs), _) if ours_is_older(theirs) => {
                Some((tr!(locale, "Update"), MachineAct::Update))
            }
            (Reach::Online, Left::Things(1..)) if !here => Some((
                tr!(locale, "Set Up…"),
                MachineAct::SetUp(machine.id.clone()),
            )),
            (Reach::Online, _) if here => report
                .missing()
                .first()
                .map(|program| (tr!(locale, "Install"), MachineAct::InstallHere(*program))),
            _ => None,
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                state_line(report, text, &t)
                    .debug_selector(|| "machines-state".into())
                    .text_color(t.text.primary),
            )
            .when_some(fix, |row, (label, act)| {
                row.child(Self::act_button("machines-fix", label, act, cx).small())
            })
            .into_any_element()
    }

    fn render_limit(&self, machine: &MachineEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let locale = self.locale;
        let by_project = machine.reached == Reached::Here && self.shown.limit_by_project;
        let mut numbers: Vec<usize> = (1..=MOST).collect();
        if machine.limit > MOST {
            numbers.push(machine.limit);
        }
        let id = machine.id.clone();
        let select = Select::new("machines-limit")
            .size(SelectSize::Sm)
            .accessibility_label(tr!(locale, "Agents at once"))
            .options(numbers.iter().map(|n| SelectOption::new(n.to_string())))
            .selected(numbers.iter().position(|n| *n == machine.limit))
            .disabled(by_project)
            .on_change(cx.listener(move |picker, ix: &usize, window, cx| {
                if let Some(limit) = numbers.get(*ix) {
                    let act = MachineAct::Limit(id.clone(), saturate(*limit));
                    picker.delegate.run(act, window, cx);
                }
            }));
        div()
            .id("machines-limit-why")
            .flex()
            .child(select)
            .when(by_project, |cell| {
                let why = tr!(locale, "This project's own settings choose this number.");
                cell.tip(move |_, _| glint_ui::tooltip(why))
            })
            .into_any_element()
    }

    fn render_auto(&self, machine: &MachineEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let id = machine.id.clone();
        let picker = cx.entity().downgrade();
        auto_select(
            "machines-auto",
            machine.auto,
            auto_locked(
                self.shown.auto_by_project,
                self.is_last_of_auto(machine),
                self.locale,
            ),
            self.locale,
            move |auto, window, cx| {
                let act = MachineAct::Auto(id.clone(), auto);
                picker
                    .update(cx, |picker, cx| picker.delegate.run(act, window, cx))
                    .ok();
            },
        )
    }

    /// The accounts of the agents that are there.
    fn render_accounts(
        &self,
        machine: &MachineEntry,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = self.locale;
        let report = &machine.report;
        let is_there = |agent: Agent| {
            let program = match agent {
                Agent::Codex => Program::Codex,
                _ => Program::Claude,
            };
            report.found(program) == Found::Yes
        };
        let rows: Vec<AnyElement> = report
            .accounts
            .iter()
            .filter(|(who, _)| is_there(who.agent))
            .enumerate()
            .map(|(ix, (who, account))| self.render_account(ix, machine, who, account, &t, cx))
            .collect();
        if rows.is_empty() {
            let nobody = match report.reach {
                Reach::Checking => tr!(locale, "Checking…"),
                _ => "—",
            };
            return div()
                .text_color(t.text.faint)
                .child(nobody)
                .into_any_element();
        }
        div().flex().flex_col().children(rows).into_any_element()
    }

    fn render_account(
        &self,
        ix: usize,
        machine: &MachineEntry,
        who: &Who,
        account: &Account,
        t: &glint_theme::Theme,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let locale = self.locale;
        let says = match account {
            Account::Checking => tr!(locale, "Checking…").to_owned(),
            Account::SignedOut => tr!(locale, "Not signed in").to_owned(),
            Account::SignedIn(who) => who.clone(),
            Account::Unknown => tr!(locale, "Did not say").to_owned(),
        };
        let signed_out = *account == Account::SignedOut;
        div()
            .flex()
            .items_center()
            .min_h(LINE)
            .gap(px(8.))
            .child(mark(who.agent, t))
            .children(
                who.name
                    .clone()
                    .map(|name| div().text_color(t.text.muted).child(name)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(match signed_out {
                        true => t.status.warning,
                        false => t.text.secondary,
                    })
                    .child(says),
            )
            .when(signed_out, |row| {
                let act = MachineAct::SignIn(machine.id.clone(), who.key.clone());
                let id = ("machines-sign-in", ix);
                row.child(Self::act_button(id, tr!(locale, "Sign In"), act, cx).xsmall())
            })
            .into_any_element()
    }

    /// The buttons under the machine, or a question that one of them asks.
    fn render_actions(&self, machine: &MachineEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = self.locale;
        let id = machine.id.clone();
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .pt(px(8.));
        if self.forgetting.as_ref() == Some(&id) {
            return row
                .child(
                    div()
                        .debug_selector(|| "machines-forget-question".into())
                        .w_full()
                        .whitespace_normal()
                        .text_color(t.text.secondary)
                        .child(self.question_about(machine)),
                )
                .child(
                    Self::act_button(
                        "machines-forget-yes",
                        tr!(locale, "Forget"),
                        MachineAct::Forget(id),
                        cx,
                    )
                    .danger()
                    .small(),
                )
                .child(
                    Button::new("machines-forget-no")
                        .outline()
                        .small()
                        .label(tr!(locale, "Cancel"))
                        .on_click(cx.listener(|picker, _, _, cx| {
                            picker.delegate.forgetting = None;
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        if self.renaming.as_ref() == Some(&id) {
            return row
                .child(
                    Button::new("machines-rename-yes")
                        .primary()
                        .small()
                        .label(tr!(locale, "Rename to “{name}”", name = self.query.trim()))
                        .disabled(self.query.trim().is_empty())
                        .on_click(
                            cx.listener(|picker, _, window, cx| picker.delegate.rename(window, cx)),
                        ),
                )
                .child(
                    Button::new("machines-rename-no")
                        .outline()
                        .small()
                        .label(tr!(locale, "Cancel"))
                        .on_click(cx.listener(|picker, _, window, cx| {
                            picker.delegate.renaming = None;
                            clear_field(window, cx);
                        })),
                )
                .into_any_element();
        }
        let check = Self::act_button(
            "machines-check",
            tr!(locale, "Check"),
            MachineAct::Check(id.clone()),
            cx,
        )
        .small()
        .loading(machine.report.reach == Reach::Checking);
        if machine.reached == Reached::Here {
            return row.child(check).into_any_element();
        }
        let renamed = id.clone();
        row.child(check)
            .child(
                Button::new("machines-rename")
                    .outline()
                    .small()
                    .label(tr!(locale, "Rename…"))
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        begin_rename(picker, &renamed, window, cx)
                    })),
            )
            .child(
                Self::act_button(
                    "machines-forget",
                    tr!(locale, "Forget…"),
                    MachineAct::Forget(id),
                    cx,
                )
                .small(),
            )
            .into_any_element()
    }
}

impl PickerDelegate for MachinesPicker {
    fn modes(&self) -> Vec<SharedString> {
        vec![tr!(self.locale, "Machines").into()]
    }

    fn placeholder(&self) -> SharedString {
        if self.renaming.is_some() {
            return tr!(self.locale, "The machine's new name").into();
        }
        tr!(
            self.locale,
            "Type a code from the other computer, or user@host…"
        )
        .into()
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        if ix != self.selected {
            self.forgetting = None;
            // The name in the field is that of the machine that was selected.
            if self.renaming.take().is_some() {
                clear_field(window, cx);
            }
        }
        self.selected = ix;
    }

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        match self.rows.get(ix)? {
            Row::Heading(heading) => Some((*heading).into()),
            _ => None,
        }
    }

    fn update_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let typed = self.query != query;
        self.query = query.to_owned();
        let was = self.selected_machine().map(str::to_owned);
        self.fill();
        if let Some(was) = was {
            self.select(&was);
        }
        if self.renaming.is_some() {
            return Task::ready(());
        }
        // A target typed whole is what ↵ is for.
        if query.contains('@')
            && let Some(at) = self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Target(_)))
        {
            self.selected = at;
        }
        if typed && matches!(self.shown.pairing, Pairing::Failed(_)) {
            self.shown.pairing = Pairing::None;
            self.run(MachineAct::DropError, window, cx);
        }
        if let Some(code) = code_in(query)
            && self.tried.as_deref() != Some(code.as_str())
        {
            self.tried = Some(code.clone());
            self.run(MachineAct::Pair(code), window, cx);
        }
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        _selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        if let Row::Machine(at) = row {
            let machine = &self.shown.machines[*at];
            let glyph = match machine.reached {
                Reached::Here => IconName::Laptop,
                _ => IconName::Monitor,
            };
            let state = machine
                .state_in(self.locale)
                .map(|state| state_line(&machine.report, state, &t));
            return PickerRow::new(HighlightedLabel::new(machine.name.clone(), Vec::new()))
                .leading(icon(glyph, px(14.), t.text.primary))
                .detail(machine.detail_in(self.locale))
                .trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .children(state)
                        .child(machine.count_in(self.locale)),
                )
                .into_any_element();
        }
        let (glyph, name, detail, end) = self.plain_row(row);
        PickerRow::new(HighlightedLabel::new(name, Vec::new()))
            .leading(icon(glyph, px(14.), t.text.primary))
            .detail(detail)
            .when_some(end, |drawn, end| {
                drawn.trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(div().size(px(6.)).rounded_full().bg(t.status.success))
                        .child(end),
                )
            })
            .into_any_element()
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if self.renaming.is_some() {
            return self.rename(window, cx);
        }
        // ↵ tries a code again that was tried and did not work.
        if let Some(code) = code_in(&self.query) {
            if self.shown.pairing != Pairing::Trying {
                self.tried = Some(code.clone());
                self.run(MachineAct::Pair(code), window, cx);
            }
            return;
        }
        if let Some(id) = self.selected_machine().map(str::to_owned) {
            return self.run(MachineAct::Check(id), window, cx);
        }
        self.open_row(window, cx);
    }

    /// A machine is only selected: what it has and lacks is under the list.
    fn clicked(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.open_row(window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        self.status_text().map(Into::into)
    }

    fn preview_scrolls_to(&self) -> Option<gpui_kit::Pixels> {
        Some(px(360.))
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let machine = self.selected_entry()?.clone();
        Some(self.render_machine(&machine, cx))
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let does = if self.renaming.is_some() {
            tr!(self.locale, "rename")
        } else {
            match self.rows.get(self.selected) {
                Some(Row::Machine(_)) => tr!(self.locale, "check"),
                Some(Row::Target(_)) => tr!(self.locale, "connect"),
                _ => tr!(self.locale, "select"),
            }
        };
        vec![KeyHint::new("enter", does)]
    }

    fn empty_text(&self) -> SharedString {
        tr!(self.locale, "Nothing matches").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine_setup::Answer;
    use glint_platform::Platform;

    fn machine(id: &str, name: &str, reached: Reached) -> MachineEntry {
        let mut report = Report::default();
        report.hear(Answer::System(Platform::Windows));
        report.hear(Answer::Reached);
        MachineEntry {
            id: id.into(),
            name: name.into(),
            reached,
            report,
            running: 0,
            limit: 4,
            in_use: false,
            auto: id == HERE,
            tasks: Vec::new(),
        }
    }

    fn page() -> MachinesPicker {
        let shown = Shown {
            machines: vec![
                machine(HERE, "This PC", Reached::Here),
                machine("home-pc", "Home PC", Reached::Code),
                machine("build", "Build server", Reached::Ssh("anna@build".into())),
            ],
            nearby: vec![Nearby {
                name: "Laptop".into(),
                via: Via::Local,
            }],
            ..Shown::default()
        };
        MachinesPicker::new(None, shown, Locale::En)
    }

    fn typed(page: &mut MachinesPicker, query: &str) -> Vec<String> {
        page.query = query.into();
        page.fill();
        page.row_texts()
    }

    #[test]
    fn a_code_is_six_digits() {
        assert_eq!(code_in("123 456").as_deref(), Some("123456"));
        assert_eq!(code_in("123-456").as_deref(), Some("123456"));
        assert_eq!(code_in("12345"), None);
        assert_eq!(code_in("12345a"), None);
    }

    /// A word filters, a code on its way and a new name do not, and what is not in the list can be
    /// connected to over SSH.
    #[test]
    fn what_the_field_does_to_the_list() {
        let mut page = page();
        let all = [
            "COMPUTERS NEARBY",
            "Laptop · on this network · shows a code",
            "YOUR MACHINES",
            "This PC · Windows · 0 of 4 agents",
            "Home PC · Windows · by code · Online · 0 of 4 agents",
            "Build server · Windows · over SSH · Online · 0 of 4 agents",
            "Add over SSH · type user@host",
        ];
        for query in ["", "482 9", "482-913"] {
            assert_eq!(typed(&mut page, query), all, "{query:?}");
        }
        assert_eq!(
            typed(&mut page, "home"),
            [all[4], all[6]],
            "no heading over one group"
        );
        let add = "Add over SSH · type user@host";
        for target in ["anna@office", "office"] {
            let connect = format!("Connect to {target} · over SSH");
            assert_eq!(typed(&mut page, target), [connect.as_str(), add]);
        }
        page.renaming = Some("home-pc".into());
        assert_eq!(typed(&mut page, "Office"), all);
    }

    /// The machine that was selected stays so when the rows change under it.
    #[test]
    fn the_selected_machine_stays() {
        let mut page = page();
        page.select("home-pc");
        let shown = Shown {
            nearby: Vec::new(),
            ..page.shown.clone()
        };
        page.set(shown);
        assert_eq!(page.selected_machine(), Some("home-pc"));
    }
}
