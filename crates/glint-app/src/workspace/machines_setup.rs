//! What a machine has and lacks: one pass that asks it everything, each answer shown as it comes,
//! and the list of what is left there, which installs a program and signs an account in from here
//! ([`SetupCard`], opened from the Machines page and after a pairing).
//!
//! An installer goes on when the list is closed; a sign-in ends with it.

use std::collections::HashMap;

use glint_agent::auth::{Login, LoginEvent, LoginMethod};
use glint_agent::process::Signal;
use glint_agent::{Agent, Profile};
use glint_l10n::tr;
use glint_settings::settings::MachineSettings;
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, Task, Window};

use super::Workspace;
use glint_base::config;
use glint_pickers::account::Account;
use glint_pickers::machine_setup::{
    self, Answer, Asking, Found, Install, InstallNews, Program, Reach, Report,
};
use glint_pickers::machines;
use glint_pickers::machines_picker::{HERE, Shown};
use glint_pickers::setup_card::{
    Installing, LAST_LINES, Setup, SetupAct, SetupCard, SetupHost, SignInStep,
};

/// The open list and what runs for the machines.
#[derive(Default)]
pub(crate) struct SetupState {
    /// The list, and the id of its machine.
    card: Option<(Entity<SetupCard>, String)>,
    /// What listens to each machine's pass; a new pass takes the place of the one before.
    passes: HashMap<String, Task<()>>,
    /// The installer of each machine, while it runs and after it failed.
    installs: HashMap<String, Installation>,
    /// The sign-in of the open list.
    sign_in: Option<SignIn>,
}

/// An installer that runs on a machine, or that failed there.
struct Installation {
    shown: Installing,
    /// Dropping it stops the installer; `None` in a scene.
    _install: Option<Install>,
    _listens: Task<()>,
}

/// A sign-in on a machine.
struct SignIn {
    /// The profile's key.
    key: String,
    agent: Agent,
    step: SignInStep,
    /// The page's address, once the agent named it.
    url: Option<String>,
    /// The code to type on the page, once the agent showed it.
    code: Option<String>,
    /// Dropping it cancels the sign-in.
    login: Option<Login>,
    _listens: Task<()>,
}

/// What an installer that is said to have worked, while its program is still not found, says.
fn still_missing(program: Program, locale: glint_l10n::Locale) -> String {
    tr!(
        locale,
        "The installer ended, but {program} is not found there.",
        program = program.name()
    )
}

impl Workspace {
    /// What to ask the machine `id` with; `None` when it is not in the settings.
    fn asking(&self, id: &str, cx: &App) -> Option<Asking> {
        let settings = &config::settings(cx).glint;
        let machine = settings.machines.iter().find(|machine| machine.id == id)?;
        Some(Asking {
            settings: machine.clone(),
            ssh: glint_pickers::machines::ssh_program(&settings.ssh_path),
            data: glint_base::persistence::data_dir()?,
            profiles: glint_tools::agents::profiles(cx),
            project: self.project.as_ref().map(|project| {
                let project = project.read(cx);
                (
                    project.root().to_path_buf(),
                    glint_base::project::git_options(project.is_trusted()),
                )
            }),
        })
    }

    /// Asks this computer and every machine of the settings what they have.
    pub(super) fn check_every_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check_machine(HERE, window, cx);
        let machines = config::settings(cx).glint.machines.clone();
        for machine in machines {
            self.check_machine(&machine.id, window, cx);
        }
    }

    /// Asks the machine `id` everything again. Its answers are shown as they come.
    pub(super) fn check_machine(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.machines.stood_in {
            return;
        }
        if id == HERE {
            return self.check_this_computer(window, cx);
        }
        let Some(asking) = self.asking(id, cx) else {
            return;
        };
        // An installer that failed is a matter of the pass before: this one says what is there.
        let installs = &mut self.machines.setup.installs;
        installs.retain(|of, install| of != id || install.shown.failed.is_none());
        let report = self.machines.reports.entry(id.to_owned()).or_default();
        *report = report.starts(machine_setup::everyone(&asking.profiles));
        let (say, heard) = futures_channel::mpsc::unbounded();
        cx.background_spawn(async move {
            // Nobody listens once a newer pass began or the window closed.
            machine_setup::ask(&asking, &|answer| {
                say.unbounded_send(answer).ok();
            });
        })
        .detach();
        let listens = self.listen(id, heard, window, cx);
        self.machines.setup.passes.insert(id.to_owned(), listens);
    }

    /// Keeps the answers of the machine `id` as they come.
    fn listen(
        &self,
        id: &str,
        mut heard: futures_channel::mpsc::UnboundedReceiver<Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let id = id.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(answer) = heard.recv().await {
                let shown = this.update_in(cx, |this, window, cx| {
                    this.machines
                        .reports
                        .entry(id.clone())
                        .or_default()
                        .hear(answer);
                    this.refill_machines(window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        })
    }

    /// Looks for the programs of this computer, and asks its agents who is signed in.
    fn check_this_computer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check_accounts(None, window, cx);
        let settings = config::settings(cx).glint.clone();
        let claude = settings.agent_claude_path.unwrap_or_default();
        let codex = settings.agent_codex_path.unwrap_or_default();
        let platform = glint_theme::platform(cx);
        self.machines
            .reports
            .insert(HERE.to_owned(), Report::default().starts(Vec::new()));
        let looked =
            cx.background_spawn(async move { glint_base::link::missing_here(&claude, &codex) });
        let looking = cx.spawn_in(window, async move |this, cx| {
            let missing = looked.await;
            let found = |name: &str| {
                if missing.contains(&name) {
                    Found::No
                } else {
                    Found::Yes
                }
            };
            let report = Report {
                reach: Reach::Online,
                platform: Some(platform),
                git: found("git"),
                claude: found("Claude Code"),
                codex: found("Codex"),
                origin: machine_setup::Origin::NoProject,
                ..Report::default()
            };
            this.update_in(cx, |this, window, cx| {
                this.machines.reports.insert(HERE.to_owned(), report);
                this.refill_machines(window, cx);
            })
            .ok();
        });
        self.machines.setup.passes.insert(HERE.to_owned(), looking);
    }

    /// What is known of this computer: its programs, and the accounts as Agent Profiles knows
    /// them.
    pub(super) fn report_here(&self, cx: &App) -> Report {
        let mut report = self.machines.reports.get(HERE).cloned().unwrap_or_default();
        if !self.machines.stood_in {
            report.accounts = machine_setup::everyone(&glint_tools::agents::profiles(cx))
                .into_iter()
                .map(|who| {
                    let account = self.account_here(&who.key);
                    (who, account)
                })
                .collect();
        }
        report
    }

    /// Opens the list of what is left on the machine `id`, over the page.
    pub(super) fn open_machine_setup(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.machines_page().is_none() {
            return;
        }
        let shown = self.machines_shown(cx);
        let Some(setup) = self.setup_shown(id, &shown) else {
            return;
        };
        let unasked = setup.report.reach == Reach::Unchecked;
        self.drop_setup_card();
        let workspace = cx.entity().downgrade();
        let host: SetupHost = std::rc::Rc::new(move |act, window, cx| {
            workspace
                .update(cx, |this, cx| this.setup_act(act, window, cx))
                .ok();
        });
        let card = cx.new(|cx| SetupCard::new(setup, host, window, cx));
        window.focus(&card.focus_handle(cx), cx);
        self.machines.setup.card = Some((card, id.to_owned()));
        if unasked {
            self.check_machine(id, window, cx);
        }
        cx.notify();
    }

    /// The open list (to draw, and for tests).
    pub fn setup_card(&self) -> Option<&Entity<SetupCard>> {
        self.machines.setup.card.as_ref().map(|(card, _)| card)
    }

    /// Closes the list and shows the page again, its machine selected.
    pub(super) fn close_machine_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, id)) = &self.machines.setup.card else {
            return;
        };
        let id = id.clone();
        self.drop_setup_card();
        self.refill_machines(window, cx);
        if let Some(page) = self.machines_page() {
            page.update(cx, |page, cx| {
                page.delegate.select(&id);
                page.focus(window, cx);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Forgets the list, and with it the sign-in it shows.
    pub(super) fn drop_setup_card(&mut self) {
        self.machines.setup.card = None;
        self.machines.setup.sign_in = None;
    }

    /// Drops everything known of the machine `id`, which was forgotten.
    pub(super) fn forget_setup(&mut self, id: &str) {
        self.machines.reports.remove(id);
        self.machines.setup.passes.remove(id);
        self.machines.setup.installs.remove(id);
    }

    /// A scene's list: `installing` runs or failed on the machine `id`, `signing_in` is where the
    /// sign-in of a profile got to (glint-shot). Before the list opens for `installing`, after it
    /// for `signing_in`.
    pub fn stand_in_setup(
        &mut self,
        id: &str,
        installing: Option<Installing>,
        signing_in: Option<(String, SignInStep)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(shown) = installing {
            let installation = Installation {
                shown,
                _install: None,
                _listens: Task::ready(()),
            };
            self.machines
                .setup
                .installs
                .insert(id.to_owned(), installation);
        }
        self.machines.setup.sign_in = signing_in.map(|(key, step)| SignIn {
            key,
            agent: Agent::Claude,
            step,
            url: None,
            code: None,
            login: None,
            _listens: Task::ready(()),
        });
        self.refill_machines(window, cx);
    }

    /// What the list of the machine `id` shows; `None` once it is not in the settings.
    fn setup_shown(&self, id: &str, shown: &Shown) -> Option<Setup> {
        let machine = shown.machines.iter().find(|machine| machine.id == id)?;
        let state = &self.machines.setup;
        Some(Setup {
            id: machine.id.clone(),
            name: machine.name.clone(),
            report: machine.report.clone(),
            by_code: machine.reached == glint_pickers::machines_picker::Reached::Code,
            auto: machine.auto,
            auto_by_project: shown.auto_by_project,
            last_of_auto: machine.auto
                && shown.machines.iter().filter(|known| known.auto).count() == 1,
            installing: state.installs.get(id).map(|install| install.shown.clone()),
            signing_in: state
                .sign_in
                .as_ref()
                .map(|sign_in| (sign_in.key.clone(), sign_in.step.clone())),
        })
    }

    /// Shows the open list again, from what is known now.
    pub(super) fn refill_setup(
        &mut self,
        shown: &Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((card, id)) = self.machines.setup.card.clone() else {
            return;
        };
        match self.setup_shown(&id, shown) {
            Some(setup) => card.update(cx, |card, cx| card.set(setup, window, cx)),
            None => self.close_machine_setup(window, cx),
        }
    }

    /// Does what the list was asked for.
    fn setup_act(&mut self, act: SetupAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, id)) = self.machines.setup.card.clone() else {
            return;
        };
        match act {
            SetupAct::Install(program) => self.install_there(&id, program, window, cx),
            SetupAct::StopInstall => {
                self.machines.setup.installs.remove(&id);
                // It may have got further than its last line says.
                self.check_machine(&id, window, cx);
            }
            SetupAct::Copy(text) => self.copy_from_page(text, cx),
            SetupAct::SignIn(key) => self.sign_in_there(&id, &key, window, cx),
            SetupAct::SendCode(code) => {
                if let Some(sign_in) = &mut self.machines.setup.sign_in
                    && let Some(login) = &sign_in.login
                {
                    login.submit_code(&code);
                    sign_in.step = SignInStep::Sent;
                }
            }
            SetupAct::OpenPage(url) => cx.open_url(&url),
            SetupAct::StopSignIn => self.machines.setup.sign_in = None,
            SetupAct::Auto(on) => self.set_auto(&id, on, cx),
            SetupAct::Check => self.check_machine(&id, window, cx),
            SetupAct::Update => glint_base::updater::check_now(true, cx),
            SetupAct::Done => return self.close_machine_setup(window, cx),
        }
        self.refill_machines(window, cx);
    }

    /// Runs the installer of `program` on the machine `id`. One at a time there.
    fn install_there(
        &mut self,
        id: &str,
        program: Program,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let runs = self
            .machines
            .setup
            .installs
            .get(id)
            .is_some_and(|install| install.shown.failed.is_none());
        if runs || self.machines.stood_in {
            return;
        }
        let Some(asking) = self.asking(id, cx) else {
            return;
        };
        let (say, mut heard) = futures_channel::mpsc::unbounded();
        let install = Install::start(program, asking, move |news| {
            say.unbounded_send(news).ok();
        });
        let machine = id.to_owned();
        let listens = cx.spawn_in(window, async move |this, cx| {
            while let Ok(news) = heard.recv().await {
                let ended = match news {
                    InstallNews::Output(lines) => {
                        let shown = this.update_in(cx, |this, window, cx| {
                            if let Some(install) = this.machines.setup.installs.get_mut(&machine) {
                                let shown = &mut install.shown.lines;
                                shown.extend(lines);
                                let old = shown.len().saturating_sub(LAST_LINES);
                                shown.drain(..old);
                            }
                            this.refill_machines(window, cx);
                        });
                        if shown.is_err() {
                            break;
                        }
                        continue;
                    }
                    InstallNews::Ended(ended) => ended,
                };
                this.update_in(cx, |this, window, cx| match ended {
                    Ok(()) => this.look_for_installed(&machine, program, window, cx),
                    Err(error) => {
                        let why = error.text(glint_ui::locale(cx));
                        this.install_failed(&machine, why, window, cx);
                    }
                })
                .ok();
                break;
            }
        });
        let installation = Installation {
            shown: Installing {
                program,
                lines: Vec::new(),
                failed: None,
            },
            _install: Some(install),
            _listens: listens,
        };
        self.machines
            .setup
            .installs
            .insert(id.to_owned(), installation);
    }

    /// The installer on the machine `id` did not work, and `why`; its last lines stay.
    fn install_failed(
        &mut self,
        id: &str,
        why: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(install) = self.machines.setup.installs.get_mut(id) {
            install.shown.failed = Some(why);
        }
        self.refill_machines(window, cx);
    }

    /// The installer of `program` on the machine `id` ended well: asks whether the program is
    /// there now, and what depends on it. The rest is not asked again.
    fn look_for_installed(
        &mut self,
        id: &str,
        program: Program,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asking) = self.asking(id, cx) else {
            return;
        };
        if let Some(report) = self.machines.reports.get_mut(id) {
            report.asks_again(program);
        }
        let asked = cx.background_spawn(async move {
            let answers = std::sync::Mutex::new(Vec::new());
            let say = |answer| {
                answers
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(answer);
            };
            match asking.reach() {
                Ok(machine) => machine_setup::ask_about(program, &asking, &machine, &say),
                Err(why) => say(Answer::Lost(why)),
            }
            answers
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        let machine = id.to_owned();
        let looks = cx.spawn_in(window, async move |this, cx| {
            let answers = asked.await;
            this.update_in(cx, |this, window, cx| {
                let report = this.machines.reports.entry(machine.clone()).or_default();
                for answer in answers {
                    report.hear(answer);
                }
                if report.found(program) == Found::No && report.reach == Reach::Online {
                    let why = still_missing(program, glint_ui::locale(cx));
                    this.install_failed(&machine, why, window, cx);
                } else {
                    this.machines.setup.installs.remove(&machine);
                    this.refill_machines(window, cx);
                }
            })
            .ok();
        });
        // It is what the installation waits for now. The task that called this one ends by itself.
        if let Some(install) = self.machines.setup.installs.get_mut(id) {
            std::mem::replace(&mut install._listens, looks).detach();
        }
        self.refill_machines(window, cx);
    }

    /// Signs the profile `key` in on the machine `id`: its agent runs there, its page opens in this
    /// computer's browser, and only the page's code goes there.
    pub(super) fn sign_in_there(
        &mut self,
        id: &str,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((agent, profile)) = self.profile_of_key(key, cx) else {
            return;
        };
        let Some(asking) = self.asking(id, cx).filter(|_| !self.machines.stood_in) else {
            return;
        };
        let settings = asking.settings.clone();
        let reached = cx.background_spawn(async move { asking.reach() });
        let (machine, key_there) = (id.to_owned(), key.to_owned());
        let listens = cx.spawn_in(window, async move |this, cx| {
            let reached = match reached.await {
                Ok(reached) => reached,
                Err(why) => {
                    this.update_in(cx, |this, window, cx| {
                        if let Some(sign_in) = &mut this.machines.setup.sign_in {
                            sign_in.step = SignInStep::Failed(why.to_string());
                        }
                        this.refill_machines(window, cx);
                    })
                    .ok();
                    return;
                }
            };
            let signal = Signal::new();
            let remote = machines::remote_for(&settings, reached.clone());
            let login = Login::start_there(
                agent,
                &remote,
                LoginMethod::Claude,
                profile.as_ref(),
                signal.clone(),
            );
            let kept = this.update(cx, |this, _| {
                if let Some(sign_in) = &mut this.machines.setup.sign_in {
                    sign_in.login = Some(login);
                }
            });
            if kept.is_err() {
                return;
            }
            loop {
                signal.wait().await;
                match this.update_in(cx, |this, window, cx| this.hear_sign_in(window, cx)) {
                    Ok(None) => {}
                    Ok(Some(true)) => break,
                    Ok(Some(false)) | Err(_) => return,
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.ask_account(
                    &machine,
                    &key_there,
                    (settings, reached),
                    (agent, profile),
                    window,
                    cx,
                );
            })
            .ok();
        });
        self.machines.setup.sign_in = Some(SignIn {
            key: key.to_owned(),
            agent,
            step: SignInStep::Starting,
            url: None,
            code: None,
            login: None,
            _listens: listens,
        });
        self.refill_machines(window, cx);
    }

    /// Takes in what the sign-in said; `Some` once it ended, with whether it worked.
    fn hear_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let sign_in = self.machines.setup.sign_in.as_mut()?;
        let mut ended = None;
        for event in sign_in.login.as_ref().map(Login::drain).unwrap_or_default() {
            match event {
                LoginEvent::Url(url) => sign_in.url = Some(url),
                LoginEvent::Code(code) => sign_in.code = Some(code),
                LoginEvent::Succeeded => ended = Some(true),
                LoginEvent::Failed(why) => {
                    // A Codex from before it could sign in for another computer's browser.
                    let old = why.contains("device-auth");
                    sign_in.step = SignInStep::Failed(if old {
                        tr!(
                            glint_ui::locale(cx),
                            "The Codex there is too old to sign in from here. Update it there, or sign in on that computer."
                        )
                        .to_owned()
                    } else {
                        why
                    });
                    ended = Some(false);
                }
            }
        }
        // Codex's page is of no use without the code that is typed on it.
        let ready = sign_in.agent != Agent::Codex || sign_in.code.is_some();
        if ended.is_none()
            && sign_in.step == SignInStep::Starting
            && ready
            && let Some(url) = sign_in.url.clone()
        {
            cx.open_url(&url);
            sign_in.step = SignInStep::Page {
                url,
                code: sign_in.code.clone(),
            };
        }
        self.refill_machines(window, cx);
        ended
    }

    /// The sign-in of the profile `key` on the machine `id` worked: asks who is signed in there
    /// now.
    fn ask_account(
        &mut self,
        id: &str,
        key: &str,
        (settings, reached): (MachineSettings, glint_platform::remote::Machine),
        (agent, profile): (Agent, Option<Profile>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(report) = self.machines.reports.get_mut(id) {
            report.hear(Answer::Account(key.to_owned(), Account::Checking));
        }
        let asked = cx.background_spawn(async move {
            let remote = machines::remote_for(&settings, reached);
            machine_setup::account_there(agent, &remote, profile.as_ref())
        });
        let (id, key) = (id.to_owned(), key.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let account = asked.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(report) = this.machines.reports.get_mut(&id) {
                    report.hear(Answer::Account(key, account));
                }
                this.refill_machines(window, cx);
            })
            .ok();
        })
        .detach();
        self.machines.setup.sign_in = None;
        self.refill_machines(window, cx);
    }
}
