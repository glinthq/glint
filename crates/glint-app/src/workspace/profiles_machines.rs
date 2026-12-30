//! The Machines part of the Agent Profiles page: what each machine of `glint.machines` answered
//! when asked (Check), the profiles' accounts there, signing a profile in there, and Add Machine.

use glint_agent::Agent;
use glint_agent::remote::Remote;
use glint_settings::settings::MachineSettings;
use glint_tools::agents::Pick;
use gpui_kit::{App, AppContext as _, Context, Window};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::machines;
use glint_pickers::profiles_picker::{Account, MachineEntry, MachineState};

/// The settings key Add Machine writes.
const MACHINES_KEY: &str = "glint.machines";

/// The system a row names.
fn system_name(platform: glint_platform::Platform) -> &'static str {
    match platform {
        glint_platform::Platform::Mac => "macOS",
        glint_platform::Platform::Windows => "Windows",
        glint_platform::Platform::Linux => "Linux",
    }
}

/// The remote a sign-in or an account's status runs through on `machine`: no folder, the
/// machine's CLIs.
fn remote_for(settings: &MachineSettings, machine: glint_platform::remote::Machine) -> Remote {
    Remote {
        machine,
        id: settings.id.clone(),
        name: settings.shown_name().to_owned(),
        cwd: String::new(),
        folder: settings.folder.clone(),
        claude: settings.claude_path.clone(),
        codex: settings.codex_path.clone(),
        session: None,
        max: 0,
    }
}

impl Workspace {
    /// The rows of the Machines part, as the settings and the last answers say.
    pub(super) fn machine_entries(&self, cx: &App) -> Vec<MachineEntry> {
        config::settings(cx)
            .glint
            .machines
            .iter()
            .map(|machine| {
                let (state, accounts) = self
                    .profiles
                    .machines
                    .get(&machine.id)
                    .cloned()
                    .unwrap_or((MachineState::Unchecked, Vec::new()));
                MachineEntry {
                    id: machine.id.clone(),
                    name: machine.shown_name().to_owned(),
                    target: match machine.kind {
                        glint_settings::settings::MachineKind::Link => {
                            glint_l10n::tr!(glint_ui::locale(cx), "by code").to_string()
                        }
                        glint_settings::settings::MachineKind::Ssh => {
                            format!("SSH · {}", machine.ssh.trim())
                        }
                    },
                    by_code: machine.kind == glint_settings::settings::MachineKind::Link,
                    max_agents: machine.max_agents,
                    state,
                    accounts,
                }
            })
            .collect()
    }

    /// Machines: Check — asks each machine (only `only`, when given) whether it answers,
    /// what it has, and which account each profile has there, in the background.
    pub(super) fn check_machines(
        &mut self,
        only: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.profiles_stood_in() {
            self.refill_profiles(window, cx);
            return;
        }
        let settings = config::settings(cx).glint.clone();
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let profiles = glint_tools::agents::profiles(cx);
        for machine in settings.machines.iter().cloned() {
            if only.is_some_and(|only| only != machine.id) {
                continue;
            }
            let id = machine.id.clone();
            self.profiles
                .machines
                .insert(id.clone(), (MachineState::Checking, Vec::new()));
            let configured = settings.ssh_path.clone();
            let data = data.clone();
            let profiles = profiles.clone();
            let asked = cx.background_spawn(async move {
                let ssh = machines::ssh_program(&configured);
                let checked = machines::check(&machine, &ssh, &data);
                if let Some(theirs) = &checked.other_version {
                    return (MachineState::VersionsDiffer(theirs.clone()), Vec::new());
                }
                if let Err(why) = &checked.reached {
                    return (MachineState::Unreachable(why.to_string()), Vec::new());
                }
                // Codex alone missing still leaves Claude Code to run tasks.
                let mut missing: Vec<String> =
                    checked.missing().into_iter().map(str::to_owned).collect();
                if checked.claude.is_some() {
                    missing.retain(|thing| thing != "Codex");
                }
                let state = match (missing.is_empty(), checked.platform) {
                    (true, Some(platform)) => {
                        MachineState::Online(system_name(platform).to_owned())
                    }
                    _ => MachineState::NotSetUp(
                        checked.missing().into_iter().map(str::to_owned).collect(),
                    ),
                };
                let Ok(reached) = machines::reach(&machine, &ssh, &data) else {
                    return (state, Vec::new());
                };
                let remote = remote_for(&machine, reached);
                let account = |agent: Agent, profile: Option<&glint_agent::Profile>| match agent {
                    Agent::Claude if checked.claude.is_some() => {
                        match glint_agent::auth::status_there(&remote, profile) {
                            Some(status) if status.logged_in => Account::SignedIn(
                                [status.email, status.subscription]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                            Some(_) => Account::SignedOut,
                            None => Account::Unknown,
                        }
                    }
                    Agent::Codex if checked.codex.is_some() => {
                        match glint_agent::auth::codex_status_there(&remote, profile) {
                            Some(Some(who)) => Account::SignedIn(who),
                            Some(None) => Account::SignedOut,
                            None => Account::Unknown,
                        }
                    }
                    _ => Account::Unknown,
                };
                let mut accounts = vec![
                    (
                        Agent::Claude.as_str().to_owned(),
                        account(Agent::Claude, None),
                    ),
                    (
                        Agent::Codex.as_str().to_owned(),
                        account(Agent::Codex, None),
                    ),
                ];
                for profile in &profiles {
                    accounts.push((profile.id.clone(), account(profile.agent, Some(profile))));
                }
                (state, accounts)
            });
            cx.spawn_in(window, async move |this, cx| {
                let answer = asked.await;
                this.update_in(cx, |this, window, cx| {
                    this.profiles.machines.insert(id, answer);
                    this.refill_profiles(window, cx);
                })
                .ok();
            })
            .detach();
        }
        self.refill_profiles(window, cx);
    }

    /// Sign In There: a chat of the profile opens beside and signs in on the machine; the
    /// page opens in this machine's browser, a code is typed here.
    pub(super) fn sign_in_there(
        &mut self,
        machine: &str,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((agent, profile)) = self.profile_of_key(key, cx) else {
            return;
        };
        let settings = config::settings(cx).glint.clone();
        let Some(machine_settings) = settings.machines.iter().find(|m| m.id == machine).cloned()
        else {
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let configured = settings.ssh_path;
        let reach_settings = machine_settings.clone();
        let reached = cx.background_spawn(async move {
            let ssh = machines::ssh_program(&configured);
            machines::reach(&reach_settings, &ssh, &data)
        });
        let machine_id = machine.to_owned();
        let key = key.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let reached = reached.await;
            this.update_in(cx, |this, window, cx| {
                let reached = match reached {
                    Ok(reached) => reached,
                    Err(why) => {
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not reach {machine}",
                                machine = machine_settings.shown_name()
                            ))
                            .message(why.to_string()),
                            cx,
                        );
                        return;
                    }
                };
                this.close_profiles(window, cx);
                let id = profile.as_ref().map(|profile| profile.id.clone());
                let pick = Pick { agent, profile };
                this.open_agent_chat_beside_as(None, None, Some(pick), None, window, cx);
                let chat = this
                    .items_of::<glint_tabs::items::tools::AgentItem>(cx)
                    .into_iter()
                    .map(|item| item.read(cx).tool().clone())
                    .rfind(|view| {
                        let view = view.read(cx);
                        view.takes_a_chat()
                            && view.agent() == agent
                            && view.profile().map(|profile| profile.id.as_str()) == id.as_deref()
                    });
                if let Some(view) = chat {
                    let remote = remote_for(&machine_settings, reached);
                    view.update(cx, |view, cx| view.sign_in_there(remote, cx));
                }
                // The page asks again when it opens next.
                if let Some((_, accounts)) = this.profiles.machines.get_mut(&machine_id) {
                    accounts.retain(|(k, _)| *k != key);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Forget: the machine paired by code leaves `glint.machines`; the computer drops this Glint at
    /// its next connect.
    pub(super) fn forget_machine(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let written = config::update_user_setting(
            MACHINES_KEY,
            |current| glint_base::link::without_entry(current, id),
            cx,
        );
        if let Err(error) = written {
            self.notify(
                Notification::error(
                    glint_l10n::tr!(glint_ui::locale(cx), "Could not forget the machine")
                        .to_string(),
                )
                .message(error.to_string()),
                cx,
            );
        }
        self.profiles.machines.remove(id);
        self.refill_profiles(window, cx);
    }
}
