//! The workspace's side of the **Machines** page (`glint.machines.show`): this computer and the
//! others that agents run on, the computers nearby that show a code, pairing with one of them, and
//! what the page's rows and buttons do. What a machine has and lacks is asked in
//! [`super::machines_setup`], which also shows the list of what is left there.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use glint_l10n::{Locale, tr};
use glint_link::find::{Found as Host, Via};
use glint_settings::settings::{LOCAL_MACHINE, MachineKind, MachineSettings};
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement,
    Subscription, Task, Window,
};

use super::Workspace;
use super::machines_setup::SetupState;
use glint_agent_ui::agent::places;
use glint_base::actions::MachinesShow;
use glint_base::config;
use glint_pickers::machine_setup::{Needs, Report};
use glint_pickers::machines_picker::{
    HERE, MachineAct, MachineEntry, MachinesHost, MachinesPicker, Nearby, Pairing, Reached, Shown,
};
use glint_settings::settings::LayerKind;
use glint_work::host::work_asks::{WorkSending as _, run_on_of, this_machine_name};

gpui_kit::actions!(
    workspace,
    [
        /// Machines: Connect by Code: the page, its field ready for the code.
        MachinesConnect,
        /// Machines: Add Machine: the page, on Add over SSH.
        MachinesAdd,
        /// Machines: Check: asks the selected machine everything again, or all of them.
        MachinesCheck,
    ]
);

/// The commands this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("glint.machines.show", Box::new(MachinesShow)),
        ("glint.machines.connect", Box::new(MachinesConnect)),
        ("glint.machines.add", Box::new(MachinesAdd)),
        ("glint.machines.check", Box::new(MachinesCheck)),
    ]
}

/// The settings key of the other machines.
pub(super) const MACHINES_KEY: &str = "glint.machines";

/// The settings key of the machines that Auto may start tasks on.
const RUN_ON_KEY: &str = "glint.work.runOn";

/// The settings key of this computer's limit.
const LIMIT_KEY: &str = "glint.work.maxAgents";

/// How often the open page shows how many agents run where.
const REFILL_EVERY: Duration = Duration::from_secs(1);

/// How often the open page looks for computers that show a code. The search itself takes a second
/// and a half.
const SEARCH_EVERY: Duration = Duration::from_secs(4);

/// The page and what is known of the machines.
#[derive(Default)]
pub(crate) struct MachinesState {
    picker: Option<(
        Entity<Picker<MachinesPicker>>,
        Option<FocusHandle>,
        Subscription,
    )>,
    /// What each machine answered last, by id; [`HERE`] for this computer.
    pub(super) reports: HashMap<String, Report>,
    /// The computers nearby that show a code.
    nearby: Vec<Host>,
    /// The code tried.
    pairing: Pairing,
    /// The pairing under way.
    pair: Option<Task<()>>,
    /// The list of what is left on a machine, and what runs for it.
    pub(super) setup: SetupState,
    /// The hosts a test's network has, in place of a search.
    network: Option<Vec<Host>>,
    /// A scene's: nothing is asked, looked for or tried (glint-shot).
    pub(super) stood_in: bool,
    /// Shows the open page again and again.
    _refill: Option<Task<()>>,
    /// Looks for the computers nearby while the page is open.
    _search: Option<Task<()>>,
}

/// What a search of the network found.
struct Searched {
    /// There is a computer with Glint on it, whether or not it shows a code.
    any: bool,
    /// Those that show a code now.
    showing: Vec<Host>,
}

/// The listeners of the page's commands on the workspace's root.
pub(crate) fn machines_listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(cx.listener(|this, _: &MachinesShow, window, cx| {
        if this.machines.picker.is_some() {
            this.close_machines(window, cx);
        } else {
            this.open_machines(None, window, cx);
        }
    }))
    .on_action(cx.listener(|this, _: &MachinesConnect, window, cx| {
        this.open_machines(None, window, cx);
    }))
    .on_action(cx.listener(|this, _: &MachinesAdd, window, cx| {
        this.open_machines(None, window, cx);
        if let Some(page) = this.machines_page() {
            page.update(cx, |page, cx| {
                page.delegate.select_add();
                cx.notify();
            });
        }
    }))
    .on_action(cx.listener(|this, _: &MachinesCheck, window, cx| {
        let selected = this
            .machines_page()
            .and_then(|page| page.read(cx).delegate.selected_machine().map(str::to_owned));
        match selected {
            Some(id) => this.machines_act(MachineAct::Check(id), window, cx),
            None if this.machines.picker.is_some() => {
                this.check_every_machine(window, cx);
                this.refill_machines(window, cx);
            }
            // Opening it asks every machine.
            None => this.open_machines(None, window, cx),
        }
    }))
}

/// The machines that Auto may start tasks on in the person's own settings. A project can have a list
/// of its own over it, which must not come into what is written there.
fn own_run_on(cx: &App) -> Vec<String> {
    let listed = config::layer_value(LayerKind::User, RUN_ON_KEY, cx);
    let ids = listed.as_ref().and_then(serde_json::Value::as_array);
    let ids = ids.into_iter().flatten();
    ids.filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The ids a new machine cannot take: those of the machines, but `except`, and those that
/// `glint.work.runOn` names, the person's or the project's, so that a new machine never starts with
/// Auto on.
pub(super) fn taken_ids(except: Option<&str>, cx: &App) -> Vec<String> {
    let settings = &config::settings(cx).glint;
    let machines = settings.machines.iter().map(|machine| machine.id.clone());
    machines
        .chain(settings.work_run_on.iter().cloned())
        .chain(own_run_on(cx))
        .filter(|id| Some(id.as_str()) != except)
        .collect()
}

/// `glint.work.runOn` (`listed`) once Auto may (`on`) or may no longer start tasks on `id`;
/// `effective`: the machines of it that exist. `None` when none would be left.
fn run_on_with(listed: &[String], effective: &[String], id: &str, on: bool) -> Option<Vec<String>> {
    let mut next: Vec<String> = listed.to_vec();
    // A list that names no machine there is means this computer: said now that it changes.
    if !next.iter().any(|known| effective.contains(known)) {
        next.extend(effective.iter().cloned());
    }
    if on {
        if !next.iter().any(|known| known == id) {
            next.push(id.to_owned());
        }
        return Some(next);
    }
    next.retain(|known| known != id);
    next.iter()
        .any(|known| effective.contains(known))
        .then_some(next)
}

/// The entry of the machine that was just paired, with what the person chose for it when it was
/// here before (`known`): its name, its limit and where its agents are.
fn paired_entry(paired: &MachineSettings, known: Option<&MachineSettings>) -> serde_json::Value {
    let mut entry = glint_base::link::entry(paired);
    let Some(known) = known else {
        return entry;
    };
    entry["name"] = known.shown_name().into();
    entry["maxAgents"] = known.max_agents.into();
    for (field, path) in [
        ("claudePath", &known.claude_path),
        ("codexPath", &known.codex_path),
    ] {
        if !path.trim().is_empty() {
            entry[field] = path.as_str().into();
        }
    }
    entry
}

/// The error of a code that neither the computers listed (`first`) nor those found after them took
/// (`second`): a wrong code says more than a computer that shows none.
fn nearest_error(first: Option<glint_link::Error>, second: glint_link::Error) -> glint_link::Error {
    let is_wrong = |error: &glint_link::Error| matches!(error, glint_link::Error::WrongCode(_));
    match first {
        Some(first) if is_wrong(&first) && !is_wrong(&second) => first,
        _ => second,
    }
}

/// What a failed pairing says, in `locale`.
fn pairing_error(error: &glint_link::Error, locale: Locale) -> String {
    match error {
        glint_link::Error::WrongCode(0) => {
            tr!(locale, "Wrong code. The PC shows a new one now.").to_string()
        }
        glint_link::Error::WrongCode(_) => {
            tr!(locale, "Wrong code. Check the code on the PC.").to_string()
        }
        glint_link::Error::NoCode => tr!(
            locale,
            "The PC shows no code now. Press Show Code on the PC for a new one."
        )
        .to_string(),
        glint_link::Error::VersionsDiffer(theirs) => tr!(
            locale,
            "The PC runs Glint {theirs}, this one {ours}. Update the older one.",
            theirs = theirs.clone(),
            ours = glint_link::VERSION
        ),
        glint_link::Error::Unreachable(_) => tr!(
            locale,
            "No computer with Glint was found on this network or on Tailscale."
        )
        .to_string(),
        glint_link::Error::Refused(why) | glint_link::Error::Failed(why) => why.clone(),
    }
}

impl Workspace {
    /// Opens the Machines page with the machine `select` selected; an open one stays, its list of
    /// what is left on a machine closed.
    pub fn open_machines(
        &mut self,
        select: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.machines.picker.is_some() {
            self.close_machine_setup(window, cx);
        } else {
            self.make_machines_page(window, cx);
        }
        if let (Some(id), Some(page)) = (select, self.machines_page()) {
            page.update(cx, |page, _| page.delegate.select(id));
        }
        cx.notify();
    }

    fn make_machines_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_for_page(window, cx);
        let workspace = cx.entity().downgrade();
        let host: MachinesHost = std::rc::Rc::new(move |act, window, cx| {
            workspace
                .update(cx, |this, cx| this.machines_act(act, window, cx))
                .ok();
        });
        let delegate =
            MachinesPicker::new(Some(host), self.machines_shown(cx), glint_ui::locale(cx));
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_machines(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.machines.picker = Some((picker, return_focus, subscription));
        if self.machines.pair.is_none() {
            self.machines.pairing = Pairing::None;
        }
        if self.machines.stood_in {
            return;
        }
        self.check_every_machine(window, cx);
        let refill = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(REFILL_EVERY).await;
                let refilled =
                    this.update_in(cx, |this, window, cx| this.refill_machines(window, cx));
                if refilled.is_err() {
                    break;
                }
            }
        });
        self.machines._refill = Some(refill);
        self.machines._search = Some(self.search_nearby(window, cx));
    }

    /// Closes the page and the list over it, giving the focus back. An installer that runs goes on,
    /// and so does a pairing: the other computer may have taken the code already, and then it knows
    /// this one.
    pub fn close_machines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, return_focus, _)) = self.machines.picker.take() else {
            return;
        };
        self.machines._refill = None;
        self.machines._search = None;
        self.machines.nearby.clear();
        self.drop_setup_card();
        match return_focus {
            Some(handle) => window.focus(&handle, cx),
            None => self.focus_editor(window, cx),
        }
        cx.notify();
    }

    /// The open page (to draw, and for tests).
    pub fn machines_page(&self) -> Option<Entity<Picker<MachinesPicker>>> {
        self.machines
            .picker
            .as_ref()
            .map(|(picker, ..)| picker.clone())
    }

    /// A scene's page: the machines answered `reports`, the computers named `nearby` show a code on
    /// this network, and nothing is asked or looked for (glint-shot).
    pub fn stand_in_machines(&mut self, reports: HashMap<String, Report>, nearby: &[&str]) {
        self.machines.stood_in = true;
        self.machines.reports = reports;
        self.machines.nearby = nearby
            .iter()
            .map(|name| Host {
                name: (*name).to_owned(),
                addresses: Vec::new(),
                key: None,
                via: Via::Local,
            })
            .collect();
    }

    /// `hosts` are the computers with Glint on the network, in place of a search (tests).
    pub fn stand_in_network(&mut self, hosts: Vec<Host>) {
        self.machines.network = Some(hosts);
    }

    /// Looks for computers that show a code, now and as long as the task is kept.
    fn search_nearby(&self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(search) = this.update(cx, |this, cx| this.search(cx)) else {
                    break;
                };
                let nearby = cx.background_spawn(async move { search().showing }).await;
                let shown = this.update_in(cx, |this, window, cx| {
                    if this.machines.nearby != nearby {
                        this.machines.nearby = nearby;
                        this.refill_machines(window, cx);
                    }
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(SEARCH_EVERY).await;
            }
        })
    }

    /// The search for computers that show a code now. It blocks.
    fn search(&self, cx: &App) -> impl FnOnce() -> Searched + Send + use<> {
        let network = self.machines.network.clone();
        let port = config::settings(cx).glint.host_port;
        move || {
            let hosts = network.unwrap_or_else(|| glint_base::link::find_hosts(port));
            Searched {
                any: !hosts.is_empty(),
                showing: glint_base::link::showing_a_code(hosts),
            }
        }
    }

    /// Whether the open project's own settings set `key`.
    fn set_by_project(&self, key: &str, cx: &App) -> bool {
        match self.root(cx) {
            Some(root) => config::project_layer_value(&root, key, cx).is_some(),
            None => config::layer_value(LayerKind::Project, key, cx).is_some(),
        }
    }

    /// The tasks and the chats whose agent works on the machine `id` now, by name.
    fn works_on(&self, id: &str, cx: &App) -> Vec<String> {
        let mut works = self.tasks_working_on(id);
        works.extend(places::chats_working_on(id, cx));
        works
    }

    /// What the page shows, as the settings, Work and the last answers say.
    pub(super) fn machines_shown(&self, cx: &App) -> Shown {
        let settings = config::settings(cx);
        let counts = self.machines_now(cx);
        let auto = self.auto_machines(cx);
        let entry = |id: &str, name: &str, reached: Reached| {
            let count = counts.iter().find(|count| count.id == id);
            MachineEntry {
                id: id.to_owned(),
                name: name.to_owned(),
                reached,
                report: self.machines.reports.get(id).cloned().unwrap_or_default(),
                running: count.map_or(0, |count| count.running),
                limit: count.map_or(0, |count| count.limit),
                in_use: count.is_some_and(|count| count.in_use),
                auto: auto.iter().any(|known| known == id),
                works: self.works_on(id, cx),
            }
        };
        let here = this_machine_name(glint_theme::platform(cx), glint_ui::locale(cx));
        let needs = Needs::of(&self.task_agents(cx));
        let mut machines = vec![entry(HERE, &here, Reached::Here)];
        machines[0].report = self.report_here(cx);
        for machine in &settings.glint.machines {
            let reached = match machine.kind {
                MachineKind::Link => Reached::Code,
                MachineKind::Ssh => Reached::Ssh(machine.ssh.trim().to_owned()),
            };
            machines.push(entry(&machine.id, machine.shown_name(), reached));
        }
        for machine in &mut machines {
            machine.report.needs = needs;
        }
        Shown {
            machines,
            nearby: self
                .machines
                .nearby
                .iter()
                .map(|host| Nearby {
                    name: host.name.clone(),
                    via: host.via,
                })
                .collect(),
            pairing: self.machines.pairing.clone(),
            auto_by_project: self.set_by_project(RUN_ON_KEY, cx),
            limit_by_project: self.set_by_project(LIMIT_KEY, cx),
        }
    }

    /// Shows the page and the list over it again, from what is known now.
    pub(super) fn refill_machines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.machines_page() else {
            return;
        };
        let shown = self.machines_shown(cx);
        self.refill_setup(&shown, window, cx);
        page.update(cx, |page, cx| {
            if page.delegate.set(shown) {
                cx.notify();
            }
        });
    }

    /// Does what the page was asked for.
    pub(super) fn machines_act(
        &mut self,
        act: MachineAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match act {
            MachineAct::Pair(code, chosen) => self.pair_with_code(code, chosen, window, cx),
            MachineAct::ConnectOver(target) => self.open_ssh_page(Some(target), window, cx),
            MachineAct::AddOverSsh => self.open_ssh_page(None, window, cx),
            MachineAct::Check(id) => {
                self.check_machine(&id, window, cx);
                // This computer mends what is missing in its own terminal.
                if id != HERE {
                    self.open_machine_setup(&id, window, cx);
                }
            }
            MachineAct::SetUp(id) => self.open_machine_setup(&id, window, cx),
            MachineAct::Update => glint_base::updater::check_now(true, cx),
            MachineAct::InstallHere(program) => {
                let command = program.install_command(glint_theme::platform(cx));
                self.close_machines(window, cx);
                self.run_in_terminal(command, window, cx);
            }
            MachineAct::DropError => {
                if matches!(self.machines.pairing, Pairing::Failed(_)) {
                    self.machines.pairing = Pairing::None;
                }
            }
            MachineAct::Limit(id, limit) => {
                if id == HERE {
                    self.write_link_setting(LIMIT_KEY, limit.into(), cx);
                } else {
                    self.write_machine_field(&id, "maxAgents", limit.into(), cx);
                }
            }
            MachineAct::Auto(id, on) => self.set_auto(&id, on, cx),
            MachineAct::SignIn(id, key) if id == HERE => {
                self.close_machines(window, cx);
                self.sign_in_profile(&key, window, cx);
            }
            MachineAct::SignIn(id, key) => {
                self.open_machine_setup(&id, window, cx);
                self.sign_in_there(&id, &key, window, cx);
            }
            MachineAct::Rename(id, name) => {
                self.write_machine_field(&id, "name", name.into(), cx);
            }
            MachineAct::Forget(id) => self.forget_machine(&id, cx),
        }
        self.refill_machines(window, cx);
    }

    /// Writes `field` of the machine `id` in `glint.machines`.
    fn write_machine_field(
        &mut self,
        id: &str,
        field: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let written = config::update_user_setting(
            MACHINES_KEY,
            |current| glint_base::link::with_field(current, id, field, value),
            cx,
        );
        self.say_if_not_written(written, cx);
    }

    /// New tasks: whether Auto may start them on the machine `id`.
    pub(super) fn set_auto(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let listed = own_run_on(cx);
        let effective = run_on_of(&listed, &config::settings(cx).glint);
        if let Some(next) = run_on_with(&listed, &effective, id, on) {
            self.write_link_setting(RUN_ON_KEY, serde_json::json!(next), cx);
        }
    }

    /// Forget: the machine leaves `glint.machines` and Auto's list. A computer paired by code drops
    /// this Glint at its next connect.
    fn forget_machine(&mut self, id: &str, cx: &mut Context<Self>) {
        // Of the two, this one first: an id that names no machine would mean another one later.
        let listed = own_run_on(cx);
        if listed.iter().any(|known| known == id) {
            let mut next = listed;
            next.retain(|known| known != id);
            if next.is_empty() {
                next.push(LOCAL_MACHINE.to_owned());
            }
            self.write_link_setting(RUN_ON_KEY, serde_json::json!(next), cx);
        }
        let written = config::update_user_setting(
            MACHINES_KEY,
            |current| glint_base::link::without_entry(current, id),
            cx,
        );
        if self.say_if_not_written(written, cx) {
            self.forget_setup(id);
        }
    }

    /// Pairs with the computer that shows `code`: one found already, else one found now; only with
    /// `chosen`, when the person chose one. Then the list of what is left there opens. While a code is
    /// tried another one waits in the field ([`Self::pair_with_the_next`]).
    fn pair_with_code(
        &mut self,
        code: String,
        chosen: Option<Nearby>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.machines.pair.is_some() || self.machines.stood_in {
            return;
        }
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let locale = glint_ui::locale(cx);
        let is_asked = move |host: &Host| {
            let is = |chosen: &Nearby| chosen.name == host.name && chosen.via == host.via;
            chosen.as_ref().is_none_or(is)
        };
        let mut known = self.machines.nearby.clone();
        known.retain(&is_asked);
        let search = self.search(cx);
        let taken = taken_ids(None, cx);
        self.machines.pairing = Pairing::Trying;
        let tried = code.clone();
        let paired = cx.background_spawn(async move {
            let connect =
                |hosts: &[Host]| glint_base::link::connect_by_code(&data, &code, hosts, &taken);
            let first = match known.is_empty() {
                true => None,
                false => match connect(&known) {
                    Ok(connected) => return Ok(connected),
                    Err(error) => Some(error),
                },
            };
            // Typed before the search ended, or the computer showed its code after it. Those tried
            // already are not asked again: each takes only so many wrong codes.
            let Searched { any, mut showing } = search();
            showing.retain(|host| is_asked(host) && !known.contains(host));
            match first {
                Some(error) if showing.is_empty() => Err(error),
                None if showing.is_empty() && any => Err(glint_link::Error::NoCode),
                first => connect(&showing).map_err(|error| nearest_error(first, error)),
            }
        });
        self.machines.pair = Some(cx.spawn_in(window, async move |this, cx| {
            let paired = paired.await;
            this.update_in(cx, |this, window, cx| {
                this.machines.pair = None;
                this.machines.pairing = Pairing::None;
                match paired {
                    Ok(connected) => this.keep_paired(&connected.settings, window, cx),
                    Err(_) if this.pair_with_the_next(&tried, window, cx) => {}
                    Err(error) => {
                        this.machines.pairing = Pairing::Failed(pairing_error(&error, locale));
                    }
                }
                this.refill_machines(window, cx);
            })
            .ok();
        }));
        self.refill_machines(window, cx);
    }

    /// Tries the code that is in the field now, when it is another one than `tried`, which did not
    /// pair: the person put it right meanwhile. Whether there is one.
    fn pair_with_the_next(
        &mut self,
        tried: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let next = self.machines_page().and_then(|page| {
            let page = &page.read(cx).delegate;
            Some((page.code()?, page.chosen().cloned()))
        });
        match next {
            Some((code, chosen)) if code != tried => {
                self.pair_with_code(code, chosen, window, cx);
                true
            }
            _ => false,
        }
    }

    /// Writes the machine that was just paired to the settings, and opens the list of what is left
    /// there.
    fn keep_paired(
        &mut self,
        paired: &MachineSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let machines = config::settings(cx).glint.machines.clone();
        let known = machines.iter().find(|known| known.key == paired.key);
        let entry = paired_entry(paired, known);
        let id = known.map_or(&paired.id, |known| &known.id).clone();
        let written = config::update_user_setting(
            MACHINES_KEY,
            |current| glint_base::link::with_entry(current, entry),
            cx,
        );
        if !self.say_if_not_written(written, cx) {
            return;
        }
        self.check_machine(&id, window, cx);
        // Its code is used. A search that asked it before this would still list it.
        self.machines.nearby.retain(|host| {
            let here = |address: &SocketAddr| paired.addresses.contains(&address.to_string());
            host.key.is_none_or(|key| key.to_hex() != paired.key)
                && !host.addresses.iter().any(here)
        });
        // A page closed meanwhile stays closed: the machine is in its list when it is opened.
        if let Some(page) = self.machines_page() {
            self.machines._search = Some(self.search_nearby(window, cx));
            self.refill_machines(window, cx);
            page.update(cx, |page, cx| {
                page.set_query("", window, cx);
                page.delegate.select(&id);
            });
            self.open_machine_setup(&id, window, cx);
        }
    }

    pub(super) fn render_machines(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(card) = self.setup_card() {
            return Some(card.clone().into_any_element());
        }
        let page = self.machines_page()?;
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(page)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_machines(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// A machine joins Auto's list at its end and leaves it, the last one there is stays, and a
    /// machine of the list that is not set up any more keeps its place and counts for nothing.
    #[test]
    fn autos_list() {
        type Case = (
            &'static [&'static str],
            &'static [&'static str],
            &'static str,
            bool,
            Option<&'static [&'static str]>,
        );
        let cases: [Case; 7] = [
            (&["local"], &["local"], "pc", true, Some(&["local", "pc"])),
            (&["pc"], &["pc"], "pc", true, Some(&["pc"])),
            (
                &["local", "pc"],
                &["local", "pc"],
                "local",
                false,
                Some(&["pc"]),
            ),
            (&["pc"], &["pc"], "pc", false, None),
            (&["old", "pc"], &["pc"], "pc", false, None),
            // It names no machine there is, which means this computer.
            (
                &["old"],
                &["local"],
                "pc",
                true,
                Some(&["old", "local", "pc"]),
            ),
            (&[], &["local"], "pc", true, Some(&["local", "pc"])),
        ];
        for (listed, effective, id, on, expected) in cases {
            assert_eq!(
                run_on_with(&list(listed), &list(effective), id, on),
                expected.map(list),
                "{listed:?} {id} {on}"
            );
        }
    }

    /// A machine paired again keeps what the person chose for it.
    #[test]
    fn a_machine_paired_again() {
        let paired = MachineSettings {
            id: "home-pc-2".into(),
            name: "DESKTOP-1".into(),
            key: "ab".into(),
            folder: "D:/Work".into(),
            max_agents: 4,
            ..MachineSettings::default()
        };
        assert_eq!(paired_entry(&paired, None)["name"], "DESKTOP-1");
        let known = MachineSettings {
            id: "home-pc".into(),
            name: "Home PC".into(),
            key: "ab".into(),
            folder: "C:/Old".into(),
            max_agents: 2,
            claude_path: "C:/claude.exe".into(),
            ..MachineSettings::default()
        };
        let entry = paired_entry(&paired, Some(&known));
        assert_eq!(entry["name"], "Home PC");
        assert_eq!(entry["maxAgents"], 2);
        assert_eq!(entry["claudePath"], "C:/claude.exe");
        assert_eq!(entry["codexPath"], serde_json::Value::Null);
        assert_eq!(
            entry["folder"], "D:/Work",
            "the host says where its projects go"
        );
    }
}
