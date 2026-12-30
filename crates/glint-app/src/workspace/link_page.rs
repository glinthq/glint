//! The workspace's side of the pairing pages: **Let agents use this PC** (`glint.host.toggle`,
//! `glint.host.pair`), **Connect by Code** (`glint.machines.connect`) and **Add Machine**
//! (`glint.machines.add`). What the rows say comes from the settings, the host ([`crate::hosting`])
//! and what was found or checked in the background; a chosen row's [`Act`] is done here.

use std::time::Duration;

use glint_l10n::{Locale, tr, trn};
use glint_link::find::{Found, Via};
use glint_platform::Platform;
use glint_settings::settings::GlintSettings;
use glint_ui::IconName;
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, FocusHandle,
    IntoElement, Subscription, Task, Window,
};

use super::Workspace;
use crate::hosting::{self, HostState};
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::add_machine::{self, Tried};
use glint_pickers::link_picker::{Act, CodeShown, LinkPicker, Page, Row};

gpui_kit::actions!(
    workspace,
    [
        /// Host: Let Agents Use This PC: the host page.
        HostToggle,
        /// Host: Pair a Mac: the host page with a new code.
        HostPair,
        /// Machines: Connect by Code.
        MachinesConnect,
    ]
);

/// The commands this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("glint.host.toggle", Box::new(HostToggle)),
        ("glint.host.pair", Box::new(HostPair)),
        ("glint.machines.connect", Box::new(MachinesConnect)),
    ]
}

/// How often an open page is drawn again (the code's countdown, the paired Glints).
const REFILL_EVERY: Duration = Duration::from_secs(1);

/// The machines key Connect by Code and Add Machine write.
const MACHINES_KEY: &str = "glint.machines";

/// The open page and what it found.
#[derive(Default)]
pub(crate) struct LinkPageState {
    picker: Option<(
        Entity<Picker<LinkPicker>>,
        Option<FocusHandle>,
        Subscription,
    )>,
    /// What is missing here for agents, once looked at.
    missing: Option<Vec<&'static str>>,
    /// The hosts found, while Connect by Code looks.
    found: Vec<Found>,
    /// Connect by Code is looking for hosts.
    searching: bool,
    /// Connect by Code is pairing.
    pairing: bool,
    /// What the last pairing said, when it failed.
    connect_status: Option<String>,
    /// The hosts of `~/.ssh/config`.
    ssh_hosts: Vec<String>,
    /// The target Add Machine checks now.
    checking: Option<String>,
    /// What the last check found.
    tried: Option<Tried>,
    /// A scene's: nothing is looked for or checked (glint-shot).
    stood_in: bool,
    _refill: Option<Task<()>>,
}

/// The listeners of the pages' commands on the workspace's root.
pub(crate) fn link_listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(
        cx.listener(|this, _: &HostToggle, window, cx| this.open_link_page(Page::Host, window, cx)),
    )
    .on_action(cx.listener(|this, _: &HostPair, window, cx| {
        this.open_link_page(Page::Host, window, cx);
        this.link_act(Act::NewCode, window, cx);
    }))
    .on_action(cx.listener(|this, _: &MachinesConnect, window, cx| {
        this.open_link_page(Page::Connect, window, cx)
    }))
}

/// "Mac", "PC" or "computer": what the other side of a pairing is called from `here`.
fn other_side(here: Platform, locale: Locale) -> String {
    match here {
        Platform::Windows => tr!(locale, "Mac").to_string(),
        Platform::Mac | Platform::Linux => tr!(locale, "computer").to_string(),
    }
}

/// The command that installs `program` here, as Glint offers it elsewhere.
fn install_command(program: &str, platform: Platform) -> Option<String> {
    match program {
        "Claude Code" => Some(
            glint_agent::Agent::Claude
                .install_command_on(platform)
                .to_string(),
        ),
        "Codex" => Some(
            glint_agent::Agent::Codex
                .install_command_on(platform)
                .to_string(),
        ),
        "git" => Some(
            match platform {
                Platform::Mac => "xcode-select --install",
                Platform::Windows => "winget install --id Git.Git -e",
                Platform::Linux => "sudo apt install git",
            }
            .to_string(),
        ),
        _ => None,
    }
}

/// "5 minutes ago" for a moment `then` seconds since 1970, at `now`.
fn ago(then: u64, now: u64, locale: Locale) -> String {
    if then == 0 {
        return tr!(locale, "never connected").to_string();
    }
    let minutes = now.saturating_sub(then) / 60;
    match minutes {
        0 => tr!(locale, "connected just now").to_string(),
        1..60 => trn!(
            locale,
            minutes,
            "connected {n} minute ago",
            "connected {n} minutes ago"
        ),
        60..1440 => {
            let hours = minutes / 60;
            trn!(
                locale,
                hours,
                "connected {n} hour ago",
                "connected {n} hours ago"
            )
        }
        _ => {
            let days = minutes / 1440;
            trn!(
                locale,
                days,
                "connected {n} day ago",
                "connected {n} days ago"
            )
        }
    }
}

/// The host page: the switch, the folder, keeping running, what is missing, Pair, and the
/// paired Glints. Its status line and the code shown.
pub fn host_rows(
    settings: &GlintSettings,
    state: &HostState,
    missing: Option<&[&'static str]>,
    here: Platform,
    now: u64,
    locale: Locale,
) -> (Vec<Row>, Option<String>, Option<CodeShown>) {
    let on_off = |on: bool| {
        if on {
            tr!(locale, "On").to_string()
        } else {
            tr!(locale, "Off").to_string()
        }
    };
    let mut rows = vec![
        Row::new(
            tr!(locale, "Let agents use this PC").to_string(),
            IconName::Server,
            Act::ToggleHost,
        )
        .detail(tr!(locale, "Another Glint you pair runs its tasks here").to_string())
        .trailing(on_off(settings.host_enabled)),
        Row::new(
            tr!(locale, "Folder for projects").to_string(),
            IconName::FolderOpen,
            Act::ChooseFolder,
        )
        .detail(settings.host_folder.clone())
        .trailing(tr!(locale, "Change…").to_string()),
        Row::new(
            tr!(locale, "Keep running after Glint is closed").to_string(),
            IconName::Clock,
            Act::ToggleBackground,
        )
        .detail(tr!(locale, "Starts when you sign in, with no window").to_string())
        .trailing(on_off(settings.host_background)),
        Row::new(
            tr!(locale, "Only when nobody is using this PC").to_string(),
            IconName::User,
            Act::ToggleIdle,
        )
        .detail(
            tr!(
                locale,
                "New tasks start after 10 minutes without keyboard or mouse"
            )
            .to_string(),
        )
        .trailing(on_off(settings.host_only_when_idle)),
    ];
    for program in missing.unwrap_or_default() {
        if let Some(command) = install_command(program, here) {
            rows.push(
                Row::new(
                    tr!(locale, "{program} is missing here", program = *program),
                    IconName::TriangleAlert,
                    Act::Install(command),
                )
                .trailing(tr!(locale, "Install").to_string()),
            );
        }
    }
    if settings.host_enabled {
        let other = other_side(here, locale);
        rows.push(
            Row::new(
                tr!(locale, "Pair a {other}", other = other),
                IconName::Lock,
                Act::NewCode,
            )
            .detail(tr!(locale, "Shows a code to type there").to_string())
            .trailing(if state.code.is_some() {
                tr!(locale, "New Code").to_string()
            } else {
                tr!(locale, "Show Code").to_string()
            }),
        );
        if !state.paired.is_empty() {
            rows.push(Row::heading(tr!(locale, "Paired machines").to_string()));
            for paired in &state.paired {
                let mut detail = ago(paired.last_seen, now, locale);
                if paired.agents > 0 {
                    detail = format!(
                        "{detail} · {}",
                        trn!(
                            locale,
                            paired.agents,
                            "{n} agent here now",
                            "{n} agents here now"
                        )
                    );
                }
                rows.push(
                    Row::new(
                        paired.name.clone(),
                        IconName::Server,
                        Act::Disconnect(paired.key.clone()),
                    )
                    .detail(detail)
                    .trailing(tr!(locale, "Disconnect").to_string()),
                );
            }
        }
    }
    let status = if let Some(error) = &state.error {
        Some(error.clone())
    } else if let Some(theirs) = &state.other_version {
        Some(tr!(
            locale,
            "A paired Glint runs {theirs}, this one {ours}. Update the older one.",
            theirs = theirs.clone(),
            ours = glint_link::VERSION
        ))
    } else if state.code_ran_out {
        Some(tr!(locale, "The code ran out. Press Show Code for a new one.").to_string())
    } else if settings.host_enabled && state.listening {
        Some(tr!(
            locale,
            "Listening on port {port}",
            port = settings.host_port
        ))
    } else {
        None
    };
    let code = state.code.as_ref().map(|(code, left)| CodeShown {
        code: code.clone(),
        left: *left,
        hint: tr!(
            locale,
            "Type this code in Glint on your {other}: Machines → Connect by Code",
            other = other_side(here, locale)
        ),
    });
    (rows, status, code)
}

/// Connect by Code: the hosts found, and the status line.
pub fn connect_rows(
    found: &[Found],
    searching: bool,
    pairing: bool,
    failed: Option<&str>,
    locale: Locale,
) -> (Vec<Row>, Option<String>) {
    let mut rows = Vec::new();
    if !found.is_empty() {
        rows.push(Row::heading(tr!(locale, "Found").to_string()));
        for host in found {
            let via = match host.via {
                Via::Local => tr!(locale, "this network").to_string(),
                Via::Tailscale => tr!(locale, "Tailscale").to_string(),
            };
            let address = host
                .addresses
                .first()
                .map(|address| format!(" · {address}"))
                .unwrap_or_default();
            rows.push(
                Row::new(host.name.clone(), IconName::Server, Act::Nothing)
                    .detail(format!("{via}{address}")),
            );
        }
    }
    if !searching {
        rows.push(
            Row::new(
                tr!(locale, "Look again").to_string(),
                IconName::RotateCw,
                Act::Search,
            )
            .detail(if found.is_empty() {
                tr!(
                    locale,
                    "On the PC: Host: Let Agents Use This PC, then Pair a Mac"
                )
                .to_string()
            } else {
                String::new()
            }),
        );
    }
    let status = if pairing {
        tr!(locale, "Pairing…").to_string()
    } else if let Some(failed) = failed {
        failed.to_string()
    } else if searching {
        tr!(locale, "Looking for computers with Glint…").to_string()
    } else if found.is_empty() {
        tr!(
            locale,
            "No computer with Glint was found on this network or on Tailscale."
        )
        .to_string()
    } else {
        trn!(
            locale,
            found.len(),
            "{n} computer found. Type the code it shows.",
            "{n} computers found. Type the code one of them shows."
        )
    };
    (rows, Some(status))
}

/// Add Machine: Connect by Code first, the hosts of `~/.ssh/config`, the target typed, and
/// what the last check found.
pub fn add_rows(
    ssh_hosts: &[String],
    query: &str,
    checking: Option<&str>,
    tried: Option<&Tried>,
    locale: Locale,
) -> (Vec<Row>, Option<String>) {
    let mut rows = Vec::new();
    if let Some(tried) = tried
        && !tried.problems.is_empty()
    {
        rows.push(Row::heading(tried.settings.name.clone()));
        for problem in &tried.problems {
            let line = problem.line(&tried.settings.name, &tried.settings.ssh, locale);
            let row = match problem.copy_text(&tried.settings.ssh) {
                Some(text) => Row::new(line, IconName::TriangleAlert, Act::Copy(text))
                    .trailing(tr!(locale, "Copy").to_string()),
                None => Row::new(line, IconName::TriangleAlert, Act::Nothing),
            };
            rows.push(row);
        }
        rows.push(Row::new(
            tr!(
                locale,
                "Check {name} again",
                name = tried.settings.name.clone()
            ),
            IconName::RotateCw,
            Act::Target(tried.settings.ssh.clone()),
        ));
    }
    rows.push(
        Row::new(
            tr!(locale, "Connect by Code").to_string(),
            IconName::Lock,
            Act::ConnectByCode,
        )
        .detail(tr!(locale, "For a computer with Glint: no SSH to set up").to_string()),
    );
    let typed = query.trim();
    if !typed.is_empty() && !ssh_hosts.iter().any(|host| host == typed) {
        rows.push(
            Row::new(
                tr!(locale, "Connect to {target}", target = typed.to_string()),
                IconName::Terminal,
                Act::Target(typed.to_string()),
            )
            .detail(tr!(locale, "over SSH").to_string()),
        );
    }
    if !ssh_hosts.is_empty() {
        rows.push(Row::heading("~/.ssh/config"));
        for host in ssh_hosts {
            rows.push(
                Row::new(host.clone(), IconName::Server, Act::Target(host.clone())).filtered(),
            );
        }
    }
    let status =
        checking.map(|target| tr!(locale, "Checking {target}…", target = target.to_string()));
    (rows, status)
}

impl Workspace {
    /// Opens one of the pairing pages, in place of one open now.
    pub fn open_link_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((picker, ..)) = &self.popups.link_page.picker
            && picker.read(cx).delegate.page() == page
        {
            return;
        }
        self.close_link_page(window, cx);
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
        let workspace = cx.entity().downgrade();
        let host: glint_pickers::link_picker::LinkHost =
            std::rc::Rc::new(move |act, window, cx| {
                workspace
                    .update(cx, |this, cx| this.link_act(act, window, cx))
                    .ok();
            });
        let delegate = LinkPicker::new(page, Some(host), glint_ui::locale(cx));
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
                this.close_link_page(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.link_page.picker = Some((picker, return_focus, subscription));
        self.popups.link_page.connect_status = None;
        self.popups.link_page.tried = None;
        if !self.popups.link_page.stood_in {
            match page {
                Page::Host => self.look_for_missing(window, cx),
                Page::Connect => self.search_hosts(window, cx),
                Page::Add => self.read_ssh_hosts(window, cx),
            }
            let refill = cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(REFILL_EVERY).await;
                    let open = this
                        .update_in(cx, |this, window, cx| {
                            this.refill_link_page(window, cx);
                            this.popups.link_page.picker.is_some()
                        })
                        .unwrap_or(false);
                    if !open {
                        break;
                    }
                }
            });
            self.popups.link_page._refill = Some(refill);
        }
        self.refill_link_page(window, cx);
        cx.notify();
    }

    /// Closes the page, giving the focus back.
    pub fn close_link_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popups.link_page._refill = None;
        if let Some((_, return_focus, _)) = self.popups.link_page.picker.take() {
            match return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open page (tests and scenes).
    pub fn link_page(&self) -> Option<&Entity<Picker<LinkPicker>>> {
        self.popups
            .link_page
            .picker
            .as_ref()
            .map(|(picker, ..)| picker)
    }

    /// A scene's page: what was found and checked is `found`, `ssh_hosts`, `tried` and
    /// `failed`, and nothing is looked for (glint-shot).
    pub fn stand_in_link_page(
        &mut self,
        found: Vec<Found>,
        ssh_hosts: Vec<String>,
        tried: Option<Tried>,
        failed: Option<String>,
        missing: Vec<&'static str>,
    ) {
        self.popups.link_page.stood_in = true;
        self.popups.link_page.found = found;
        self.popups.link_page.ssh_hosts = ssh_hosts;
        self.popups.link_page.tried = tried;
        self.popups.link_page.connect_status = failed;
        self.popups.link_page.missing = Some(missing);
        self.popups.link_page.searching = false;
    }

    /// Draws the page's rows again from what is known now.
    pub(super) fn refill_link_page(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.link_page().cloned() else {
            return;
        };
        let locale = glint_ui::locale(cx);
        let page = picker.read(cx).delegate.page();
        let query = picker.read(cx).delegate.query().to_string();
        let (rows, status, code) = match page {
            Page::Host => host_rows(
                &config::settings(cx).glint,
                &hosting::state(cx),
                self.popups.link_page.missing.as_deref(),
                Platform::native(),
                glint_link_now(),
                locale,
            ),
            Page::Connect => {
                let (rows, status) = connect_rows(
                    &self.popups.link_page.found,
                    self.popups.link_page.searching,
                    self.popups.link_page.pairing,
                    self.popups.link_page.connect_status.as_deref(),
                    locale,
                );
                (rows, status, None)
            }
            Page::Add => {
                let (rows, status) = add_rows(
                    &self.popups.link_page.ssh_hosts,
                    &query,
                    self.popups.link_page.checking.as_deref(),
                    self.popups.link_page.tried.as_ref(),
                    locale,
                );
                (rows, status, None)
            }
        };
        picker.update(cx, |picker, cx| {
            picker.delegate.set(rows, status, code);
            cx.notify();
        });
    }

    /// Does what a chosen row says.
    pub(super) fn link_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        match act {
            Act::Nothing => {}
            Act::ToggleHost => {
                let on = !config::settings(cx).glint.host_enabled;
                self.write_link_setting("glint.host.enabled", serde_json::json!(on), cx);
            }
            Act::ToggleBackground => {
                let on = !config::settings(cx).glint.host_background;
                self.write_link_setting("glint.host.background", serde_json::json!(on), cx);
            }
            Act::ToggleIdle => {
                let on = !config::settings(cx).glint.host_only_when_idle;
                self.write_link_setting("glint.host.onlyWhenIdle", serde_json::json!(on), cx);
            }
            Act::ChooseFolder => self.choose_host_folder(window, cx),
            Act::Install(command) => {
                self.close_link_page(window, cx);
                self.run_in_terminal(&command, window, cx);
            }
            Act::NewCode => {
                if let Err(why) = hosting::new_code(cx) {
                    self.notify(Notification::error(why.to_string()), cx);
                }
            }
            Act::Disconnect(key) => hosting::disconnect(&key, cx),
            Act::Pair(code) => self.pair_with_code(code, window, cx),
            Act::Search => self.search_hosts(window, cx),
            Act::ConnectByCode => self.open_link_page(Page::Connect, window, cx),
            Act::Target(target) => self.check_target(target, window, cx),
            Act::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.notify(Notification::info(tr!(locale, "Copied").to_string()), cx);
            }
            Act::Update => glint_base::updater::check_now(true, cx),
        }
        self.refill_link_page(window, cx);
    }

    fn write_link_setting(&mut self, key: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        if let Err(error) = config::write_user_setting(key, value, cx) {
            self.notify(
                Notification::error(
                    tr!(glint_ui::locale(cx), "Could not write the setting").to_string(),
                )
                .message(error.to_string()),
                cx,
            );
        }
    }

    fn choose_host_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = crate::open_panel::prompt_for_paths(
            gpui_kit::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(tr!(glint_ui::locale(cx), "Choose").to_string().into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.write_link_setting(
                    "glint.host.folder",
                    serde_json::json!(path.display().to_string()),
                    cx,
                );
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn look_for_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &config::settings(cx).glint;
        let claude = settings.agent_claude_path.clone().unwrap_or_default();
        let codex = settings.agent_codex_path.clone().unwrap_or_default();
        let looked =
            cx.background_spawn(async move { glint_base::link::missing_here(&claude, &codex) });
        cx.spawn_in(window, async move |this, cx| {
            let missing = looked.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.missing = Some(missing);
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn search_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.link_page.searching {
            return;
        }
        self.popups.link_page.searching = true;
        self.popups.link_page.connect_status = None;
        let port = config::settings(cx).glint.host_port;
        let searched = cx.background_spawn(async move { glint_base::link::find_hosts(port) });
        cx.spawn_in(window, async move |this, cx| {
            let found = searched.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.searching = false;
                this.popups.link_page.found = found;
                if let Some((picker, ..)) = &this.popups.link_page.picker {
                    picker.update(cx, |picker, _| picker.delegate.forget_tried());
                }
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn pair_with_code(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.link_page.pairing || self.popups.link_page.stood_in {
            return;
        }
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let locale = glint_ui::locale(cx);
        let found = self.popups.link_page.found.clone();
        let port = config::settings(cx).glint.host_port;
        let taken: Vec<String> = config::settings(cx)
            .glint
            .machines
            .iter()
            .map(|machine| machine.id.clone())
            .collect();
        self.popups.link_page.pairing = true;
        self.popups.link_page.connect_status = None;
        let paired = cx.background_spawn(async move {
            // A code typed before the search ended waits for it, once.
            let found = if found.is_empty() {
                glint_base::link::find_hosts(port)
            } else {
                found
            };
            glint_base::link::connect_by_code(&data, &code, &found, &taken)
        });
        cx.spawn_in(window, async move |this, cx| {
            let paired = paired.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.pairing = false;
                match paired {
                    Ok(connected) => {
                        let entry = glint_base::link::entry(&connected.settings);
                        let written = config::update_user_setting(
                            MACHINES_KEY,
                            |current| glint_base::link::with_entry(current, entry),
                            cx,
                        );
                        match written {
                            Ok(()) => {
                                this.close_link_page(window, cx);
                                this.notify(
                                    Notification::success(tr!(
                                        locale,
                                        "Connected to {name}",
                                        name = connected.settings.name
                                    ))
                                    .message(
                                        tr!(
                                            locale,
                                            "Tasks can run there now: pick it in a task's Run On."
                                        )
                                        .to_string(),
                                    ),
                                    cx,
                                );
                            }
                            Err(error) => {
                                this.popups.link_page.connect_status = Some(error.to_string());
                            }
                        }
                    }
                    Err(error) => {
                        this.popups.link_page.connect_status = Some(pairing_error(&error, locale));
                        if let Some((picker, ..)) = &this.popups.link_page.picker {
                            picker.update(cx, |picker, _| picker.delegate.forget_tried());
                        }
                    }
                }
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
        self.refill_link_page(window, cx);
    }

    fn read_ssh_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async move { add_machine::ssh_hosts_here() });
        cx.spawn_in(window, async move |this, cx| {
            let hosts = read.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.ssh_hosts = hosts;
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn check_target(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.link_page.checking.is_some() || self.popups.link_page.stood_in {
            return;
        }
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let settings = config::settings(cx).glint.clone();
        let taken: Vec<String> = settings
            .machines
            .iter()
            .filter(|machine| machine.ssh.trim() != target.trim())
            .map(|machine| machine.id.clone())
            .collect();
        let configured = settings.ssh_path;
        self.popups.link_page.checking = Some(target.clone());
        self.popups.link_page.tried = None;
        let checked = cx.background_spawn(async move {
            let ssh = glint_pickers::machines::ssh_program(&configured);
            add_machine::try_target(&target, &ssh, &data, &taken)
        });
        let locale = glint_ui::locale(cx);
        cx.spawn_in(window, async move |this, cx| {
            let tried = checked.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.checking = None;
                let entry = add_machine::entry(&tried);
                let written = config::update_user_setting(
                    MACHINES_KEY,
                    |current| glint_base::link::with_entry(current, entry),
                    cx,
                );
                if let Err(error) = written {
                    this.notify(
                        Notification::error(tr!(locale, "Could not add the machine").to_string())
                            .message(error.to_string()),
                        cx,
                    );
                } else if tried.problems.is_empty() {
                    this.close_link_page(window, cx);
                    this.notify(
                        Notification::success(tr!(
                            locale,
                            "Added {name}",
                            name = tried.settings.name.clone()
                        ))
                        .message(
                            tr!(
                                locale,
                                "Tasks can run there now: pick it in a task's Run On."
                            )
                            .to_string(),
                        ),
                        cx,
                    );
                }
                this.popups.link_page.tried = Some(tried);
                this.refill_link_page(window, cx);
            })
            .ok();
        })
        .detach();
        self.refill_link_page(window, cx);
    }

    pub(super) fn render_link_page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.link_page()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_link_page(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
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

/// Seconds since 1970 now.
fn glint_link_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_connected() {
        assert_eq!(ago(0, 100, Locale::En), "never connected");
        assert_eq!(ago(100, 130, Locale::En), "connected just now");
        assert_eq!(
            ago(100, 100 + 5 * 60, Locale::En),
            "connected 5 minutes ago"
        );
        assert_eq!(
            ago(100, 100 + 2 * 3600, Locale::En),
            "connected 2 hours ago"
        );
    }
}
