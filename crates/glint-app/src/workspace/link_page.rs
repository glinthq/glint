//! The workspace's side of two pages:
//!
//! - **Let agents use this PC** (`glint.host.toggle`, `glint.host.pair`): the card of a computer
//!   that runs another Glint's agents ([`HostCard`]). What it shows comes from the settings and the
//!   host ([`crate::hosting`]).
//! - **Add over SSH**, which the Machines page leads to ([`SshPicker`]).

use std::time::Duration;

use glint_l10n::{Locale, tr, trn};
use glint_platform::Platform;
use glint_settings::settings::GlintSettings;
use glint_ui::IconName;
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, FocusHandle,
    Focusable as _, IntoElement, Subscription, Task, Window,
};

use super::Workspace;
use crate::hosting::{self, HostState};
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::add_machine::{self, Tried};
use glint_pickers::host_card::{HostAct, HostCard, Hosting, PairedRow};
use glint_pickers::ssh_picker::{Act, Row, SshPicker};

gpui_kit::actions!(
    workspace,
    [
        /// Host: Let Agents Use This PC: the host page.
        HostToggle,
        /// Host: Pair a Mac: the host page with a new code.
        HostPair,
    ]
);

/// The commands this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("glint.host.toggle", Box::new(HostToggle)),
        ("glint.host.pair", Box::new(HostPair)),
    ]
}

/// How often the open host page is drawn again (the code's countdown, the paired Glints).
const REFILL_EVERY: Duration = Duration::from_secs(1);

/// The open page and what it found.
#[derive(Default)]
pub(crate) struct LinkPageState {
    host: Option<(Entity<HostCard>, Option<FocusHandle>)>,
    ssh: Option<(Entity<Picker<SshPicker>>, Option<FocusHandle>, Subscription)>,
    /// The hosts of `~/.ssh/config`.
    ssh_hosts: Vec<String>,
    /// The target Add over SSH checks now.
    checking: Option<String>,
    /// What the last check found.
    tried: Option<Tried>,
    /// A scene's: nothing is read or checked (glint-shot).
    stood_in: bool,
    _refill: Option<Task<()>>,
}

/// The listeners of the pages' commands on the workspace's root.
pub(crate) fn link_listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(cx.listener(|this, _: &HostToggle, window, cx| this.open_host_page(window, cx)))
        .on_action(cx.listener(|this, _: &HostPair, window, cx| {
            this.open_host_page(window, cx);
            // With hosting off the page's switch is what to press.
            if config::settings(cx).glint.host_enabled {
                this.host_act(HostAct::NewCode, window, cx);
            }
        }))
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

/// What the host page shows, as the settings and the host say at `now`.
fn hosting_shown(
    settings: &GlintSettings,
    state: &HostState,
    here: Platform,
    now: u64,
    locale: Locale,
) -> Hosting {
    let paired = state.paired.iter().map(|paired| {
        let mut detail = ago(paired.last_seen, now, locale);
        if paired.agents > 0 {
            let agents = trn!(
                locale,
                paired.agents,
                "{n} agent here now",
                "{n} agents here now"
            );
            detail = format!("{detail} · {agents}");
        }
        PairedRow {
            key: paired.key.clone(),
            name: paired.name.clone(),
            detail,
        }
    });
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
    } else {
        None
    };
    Hosting {
        for_a_mac: here.is_windows(),
        on: settings.host_enabled,
        background: settings.host_background,
        idle: settings.host_only_when_idle,
        folder: settings.host_folder.clone(),
        code: state.code.clone(),
        status,
        paired: if settings.host_enabled {
            paired.collect()
        } else {
            Vec::new()
        },
    }
}

/// Add over SSH: what the last check found, the target typed, and the hosts of `~/.ssh/config`.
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
    /// Opens "Let agents use this PC"; an open one stays.
    pub fn open_host_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.link_page.host.is_some() {
            return;
        }
        self.close_for_page(window, cx);
        let workspace = cx.entity().downgrade();
        let host: glint_pickers::host_card::HostCardHost =
            std::rc::Rc::new(move |act, window, cx| {
                workspace
                    .update(cx, |this, cx| this.host_act(act, window, cx))
                    .ok();
            });
        let shown = self.host_page_shown(cx);
        let card = cx.new(|cx| HostCard::new(shown, host, window, cx));
        let return_focus = window.focused(cx);
        window.focus(&card.focus_handle(cx), cx);
        self.popups.link_page.host = Some((card, return_focus));
        if !self.popups.link_page.stood_in {
            self.popups.link_page._refill = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(REFILL_EVERY).await;
                    let refilled = this.update(cx, |this, cx| this.refill_host_page(cx));
                    if refilled.is_err() {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Closes what else is open over the window, for a page of machines.
    pub(super) fn close_for_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_link_page(window, cx);
        self.close_machines(window, cx);
        self.close_profiles(window, cx);
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
    }

    /// Closes the host page or Add over SSH, giving the focus back.
    pub fn close_link_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.popups.link_page;
        state._refill = None;
        let host = state.host.take().map(|(_, focus)| focus);
        let ssh = state.ssh.take().map(|(_, focus, _)| focus);
        if let Some(return_focus) = host.or(ssh) {
            match return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open host page (to draw, and for tests).
    pub fn host_page(&self) -> Option<&Entity<HostCard>> {
        self.popups.link_page.host.as_ref().map(|(card, _)| card)
    }

    /// The open Add over SSH (tests and scenes).
    pub fn ssh_page(&self) -> Option<&Entity<Picker<SshPicker>>> {
        self.popups.link_page.ssh.as_ref().map(|(ssh, ..)| ssh)
    }

    fn host_page_shown(&self, cx: &Context<Self>) -> Hosting {
        hosting_shown(
            &config::settings(cx).glint,
            &hosting::state(cx),
            glint_theme::platform(cx),
            seconds_now(),
            glint_ui::locale(cx),
        )
    }

    /// Draws the host page again from what is known now.
    pub(super) fn refill_host_page(&mut self, cx: &mut Context<Self>) {
        if let Some(card) = self.host_page().cloned() {
            let shown = self.host_page_shown(cx);
            card.update(cx, |card, cx| card.set(shown, cx));
        }
    }

    /// Does what the host page was asked for.
    pub(super) fn host_act(&mut self, act: HostAct, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            // One switch: Glint goes on after its window is closed, and a code is shown at once.
            // `glint.host.enabled` is written while the other is on, so that the host starts once.
            HostAct::Host(true) => {
                self.write_link_setting("glint.host.background", true.into(), cx);
                self.write_link_setting("glint.host.enabled", true.into(), cx);
                hosting::sync(cx);
                hosting::code_when_up(cx);
            }
            HostAct::Host(false) => {
                self.write_link_setting("glint.host.enabled", false.into(), cx);
                self.write_link_setting("glint.host.background", false.into(), cx);
                hosting::sync(cx);
            }
            HostAct::Background(on) => {
                self.write_link_setting("glint.host.background", on.into(), cx);
            }
            HostAct::Idle(on) => {
                self.write_link_setting("glint.host.onlyWhenIdle", on.into(), cx);
            }
            HostAct::ChooseFolder => self.choose_host_folder(window, cx),
            HostAct::NewCode => {
                if let Err(why) = hosting::new_code(cx) {
                    self.notify(Notification::error(why.to_string()), cx);
                }
            }
            HostAct::Disconnect(key) => hosting::disconnect(&key, cx),
            HostAct::Close => self.close_link_page(window, cx),
        }
        self.refill_host_page(cx);
    }

    /// Opens Add over SSH; `target`: one to check at once.
    pub fn open_ssh_page(
        &mut self,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_for_page(window, cx);
        let workspace = cx.entity().downgrade();
        let host: glint_pickers::ssh_picker::SshHost = std::rc::Rc::new(move |act, window, cx| {
            workspace
                .update(cx, |this, cx| this.ssh_act(act, window, cx))
                .ok();
        });
        let delegate = SshPicker::new(Some(host), glint_ui::locale(cx));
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
        // The target typed is a row of its own.
        cx.observe(&picker, |this, _, cx| this.refill_ssh_page(cx))
            .detach();
        self.popups.link_page.ssh = Some((picker, return_focus, subscription));
        self.popups.link_page.tried = None;
        if !self.popups.link_page.stood_in {
            self.read_ssh_hosts(cx);
        }
        if let Some(target) = target {
            self.check_target(target, window, cx);
        }
        self.refill_ssh_page(cx);
        cx.notify();
    }

    /// Draws the rows of Add over SSH again from what is known now.
    fn refill_ssh_page(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.ssh_page().cloned() else {
            return;
        };
        let query = picker.read(cx).delegate.query().to_string();
        let (rows, status) = add_rows(
            &self.popups.link_page.ssh_hosts,
            &query,
            self.popups.link_page.checking.as_deref(),
            self.popups.link_page.tried.as_ref(),
            glint_ui::locale(cx),
        );
        picker.update(cx, |picker, cx| {
            if picker.delegate.set(rows, status) {
                cx.notify();
            }
        });
    }

    fn ssh_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Nothing => {}
            Act::Target(target) => self.check_target(target, window, cx),
            Act::Copy(text) => self.copy_from_page(text, cx),
        }
        self.refill_ssh_page(cx);
    }

    /// Puts `text` on the clipboard, saying so.
    pub(super) fn copy_from_page(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let copied = tr!(glint_ui::locale(cx), "Copied").to_string();
        self.notify(Notification::info(copied), cx);
    }

    /// A scene's pages: Add over SSH knows `ssh_hosts` and found `tried`, and nothing is read or
    /// checked (glint-shot).
    pub fn stand_in_link_page(&mut self, ssh_hosts: Vec<String>, tried: Option<Tried>) {
        self.popups.link_page.stood_in = true;
        self.popups.link_page.ssh_hosts = ssh_hosts;
        self.popups.link_page.tried = tried;
    }

    /// Writes `key` of the user's settings, saying when it could not be; whether it was.
    pub(super) fn write_link_setting(
        &mut self,
        key: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let written = config::write_user_setting(key, value, cx);
        self.say_if_not_written(written, cx)
    }

    /// Says why a setting could not be written; whether it was.
    pub(super) fn say_if_not_written(
        &mut self,
        written: anyhow::Result<()>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Err(error) = written else {
            return true;
        };
        let title = tr!(glint_ui::locale(cx), "Could not write the setting").to_string();
        self.notify(Notification::error(title).message(error.to_string()), cx);
        false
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
            this.update(cx, |this, cx| {
                this.write_link_setting(
                    "glint.host.folder",
                    serde_json::json!(path.display().to_string()),
                    cx,
                );
                this.refill_host_page(cx);
            })
            .ok();
        })
        .detach();
    }

    fn read_ssh_hosts(&mut self, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async move { add_machine::ssh_hosts_here() });
        cx.spawn(async move |this, cx| {
            let hosts = read.await;
            this.update(cx, |this, cx| {
                this.popups.link_page.ssh_hosts = hosts;
                this.refill_ssh_page(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Checks `target` and writes it to `glint.machines`. With nothing in the way the Machines page
    /// opens with it selected; else what keeps it from taking tasks stays here.
    fn check_target(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.link_page.checking.is_some() || self.popups.link_page.stood_in {
            return;
        }
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let settings = config::settings(cx).glint.clone();
        let known = settings
            .machines
            .iter()
            .find(|machine| machine.ssh.trim() == target.trim())
            .map(|machine| machine.id.clone());
        let taken = super::machines_page::taken_ids(&settings, known.as_deref());
        let configured = settings.ssh_path;
        self.popups.link_page.checking = Some(target.clone());
        self.popups.link_page.tried = None;
        let checked = cx.background_spawn(async move {
            let ssh = glint_pickers::machines::ssh_program(&configured);
            add_machine::try_target(&target, &ssh, &data, &taken)
        });
        cx.spawn_in(window, async move |this, cx| {
            let tried = checked.await;
            this.update_in(cx, |this, window, cx| {
                this.popups.link_page.checking = None;
                let entry = add_machine::entry(&tried);
                let written = config::update_user_setting(
                    super::machines_page::MACHINES_KEY,
                    |current| glint_base::link::with_entry(current, entry),
                    cx,
                );
                let written = this.say_if_not_written(written, cx);
                if written && tried.problems.is_empty() && this.ssh_page().is_some() {
                    let id = known.unwrap_or_else(|| tried.settings.id.clone());
                    this.open_machines(Some(&id), window, cx);
                    return;
                }
                this.popups.link_page.tried = Some(tried);
                this.refill_ssh_page(cx);
            })
            .ok();
        })
        .detach();
        self.refill_ssh_page(cx);
    }

    pub(super) fn render_link_page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(card) = self.host_page() {
            return Some(card.clone().into_any_element());
        }
        let picker = self.ssh_page()?.clone();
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

/// Seconds since 1970 now.
fn seconds_now() -> u64 {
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
