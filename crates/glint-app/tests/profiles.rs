//! Agent profiles in a window: a chat and a task's roles run with a profile's folder, and the Agent
//! Profiles page lists the profiles, signs in and out, adds, renames and removes.
//!
//! Claude Code is a stand-in. `auth status`, `auth login` and `auth logout` read and write the file
//! `account` in `$CLAUDE_CONFIG_DIR`, so each profile's folder has an account of its own; a chat
//! plays the next script of `glint_agent::fake`. It writes down which folder each start had.
#![cfg(unix)]

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use glint_agent::fake::{self, Step};
use glint_agent::history::project_dir_of;
use glint_agent::usage::{LimitStatus, Source, Window as Limit, WindowKind};
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::{Activity, AgentView, chats_list, switch, usage};
use glint_app::workspace::Workspace;
use glint_base::tools::ToolId;
use glint_pickers::profiles_picker::ProfilesPicker;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::items::work::TaskItem;
use glint_tools::agents;
use glint_ui::picker::Picker;
use glint_work::host::work_asks::*;
use glint_work_ui::WorkEvent;
use gpui_kit::base::input::SelectAll;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use serde_json::{Value, json};

use super::work_runner::{self, Fakes, RESULT};
use crate::common::{self, Project, click, frame, keys, options, run, typed, until};

/// A stand-in Claude Code, in a folder of its own.
struct Claude(Project);

impl Claude {
    /// Its chats are of these sessions, in turn, and each answers one message.
    fn new(sessions: &[&str]) -> Self {
        let files = Project::new(&[]);
        for (n, session) in (1..).zip(sessions) {
            let steps = [
                Step::Read,
                fake::initialized(),
                fake::session_started(session),
                Step::Read,
                Step::Say(RESULT.into()),
            ];
            fake::write(&files.path(&format!("chat-{n}")), &steps).expect("a chat");
        }
        files.program(
            "claude",
            r#"#!/bin/sh
here=$(dirname "$0")
account="$CLAUDE_CONFIG_DIR/account"
started() { echo "$1|$CLAUDE_CONFIG_DIR" >> "$here/log"; }
case "$1 $2" in
  "auth status")
    if [ -f "$account" ]; then
      printf '{"loggedIn":true,"email":"%s","subscriptionType":"max"}' "$(cat "$account")"
    else
      printf '{"loggedIn":false}'
    fi ;;
  "auth login")
    mkdir -p "$CLAUDE_CONFIG_DIR"
    echo "$(basename "$CLAUDE_CONFIG_DIR")@example.com" > "$account"
    started login ;;
  "auth logout")
    rm "$account"
    started logout ;;
  *)
    n=$(($(cat "$here/log" 2>/dev/null | wc -l) + 1))
    started "chat $n"
    exec "$here/chat-$n/fake-claude" "$@" ;;
esac
"#,
        );
        Self(files)
    }

    /// The profile `work`, whose folder is Glint's own, and `home`, whose folder the person names.
    fn profiles(&self) -> [Value; 2] {
        [
            json!({ "id": "work", "name": "Claude · work", "agent": "claude" }),
            json!({ "id": "home", "agent": "claude", "model": "sonnet", "folder": self.home() }),
        ]
    }

    fn home(&self) -> PathBuf {
        self.0.path("home")
    }

    /// A window on the project, with this Claude Code, without Codex, and with these profiles.
    fn window(
        &self,
        project: &Project,
        profiles: &[Value],
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, VisualTestContext) {
        cx.executor().allow_parking();
        let (workspace, cx) = common::window(Some(project.root()), options(), cx);
        common::settings(&self.settings(profiles, json!({})), cx);
        (workspace, cx.clone())
    }

    /// The settings of such a window, with these added.
    fn settings(&self, profiles: &[Value], more: Value) -> String {
        let mut settings = json!({
            "glint.agent.claudePath": self.0.path("claude"),
            "glint.agent.codexPath": "/nonexistent/codex",
            "glint.agent.profiles": profiles,
        });
        if let (Value::Object(settings), Value::Object(more)) = (&mut settings, more) {
            settings.extend(more);
        }
        settings.to_string()
    }

    /// Its starts but for `auth status`, each with the folder it had.
    fn log(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.0.path("log")).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }
}

/// The folder that Glint gives the profile `work`.
fn work() -> PathBuf {
    common::isolate().join("data/profiles/work")
}

/// Waits until `done`, while the chats take in what their agents say.
fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    until(cx, what, |cx| {
        cx.update(|_, cx| {
            for chat in chats_list::chats(cx).read(cx).live() {
                chat.update(cx, |chat, cx| chat.pump(cx));
            }
        });
        frame(cx);
        done(cx)
    });
}

/// The window's one chat, and what it says it talks to.
fn chat(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Entity<AgentView>, String) {
    cx.update(|_, cx| {
        let chats = workspace.read(cx).items_of::<AgentItem>(cx);
        assert_eq!(chats.len(), 1);
        let chat = chats[0].read(cx).tool().clone();
        let label = chat.read(cx).pick().label(cx);
        (chat, label)
    })
}

/// Sends the chat a message, and waits until its agent has answered.
fn say(message: &str, chat: &Entity<AgentView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| chat.update(cx, |chat, cx| chat.focus_prompt(window, cx)));
    frame(cx);
    typed(message, cx);
    keys("enter", cx);
    wait(cx, "the answer", |cx| {
        cx.update(|_, cx| {
            let chat = chat.read(cx);
            chat.draft(cx).is_empty() && chat.activity() == Activity::Idle
        })
    });
}

fn click_at(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::default());
    frame(cx);
}

/// What a chat has just heard of its account's 5-hour window.
fn five_hours(status: LimitStatus, used: f32) -> Limit {
    let now = SystemTime::now();
    Limit {
        kind: WindowKind::FiveHour,
        status,
        used: Some(used),
        resets_at: Some(now + Duration::from_secs(3600)),
        seen_at: now,
        source: Source::Chat,
    }
}

/// A chat of a profile says its name and runs with its folder, which is made then. Once it is past,
/// Chats opens it with the same profile, and it goes on there.
#[gpui_kit::test]
fn a_chat_runs_with_its_profile(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&["talk", "talk"]);
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.new_chat_in_front(window, cx)));
    frame(cx);
    click_at("agent-card-work", cx);
    let (first, label) = chat(&workspace, cx);
    assert_eq!(label, "Claude · work");
    say("Fix the export", &first, cx);
    assert_eq!(claude.log(), [format!("chat 1|{}", work().display())]);
    assert!(work().is_dir());

    // What Claude Code writes down of a chat, in the folder it has.
    let profile = cx
        .update(|_, cx| agents::profile("work", cx))
        .expect("work");
    let transcripts = project_dir_of(Some(&profile), project.root()).expect("its folder");
    assert!(transcripts.starts_with(work()), "{transcripts:?}");
    std::fs::create_dir_all(&transcripts).expect("the transcripts' folder");
    let line = json!({ "type": "user", "sessionId": "talk",
        "message": { "role": "user", "content": "Fix the export" } });
    std::fs::write(transcripts.join("talk.jsonl"), format!("{line}\n")).expect("a transcript");
    drop(first);
    keys("cmd-w", cx);
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Chats, window, cx)));
    // The first row is the project's main chat.
    let list = cx.update(|_, cx| workspace.read(cx).chats_lists(cx)[0].clone());
    wait(cx, "the past chat in the list", |cx| {
        let rows = cx.update(|_, cx| list.update(cx, |list, cx| list.rows(cx)));
        rows.len() == 2 && rows[1].title == "Fix the export" && rows[1].state.is_none()
    });
    click_at("agents-row-1", cx);
    let (again, label) = chat(&workspace, cx);
    assert_eq!(label, "Claude · work");
    say("Now the import", &again, cx);
    assert_eq!(claude.log()[1], format!("chat 2|{}", work().display()));
    let arguments = fake::args(&claude.0.path("chat-2"));
    assert!(arguments.contains("--resume\ntalk\n"), "{arguments}");
}

/// A role that names a profile runs its chat with the profile's folder and model. One that names a
/// profile this machine lacks runs with the default agent, and its row says so. One whose profile
/// is used up starts on the next, which the chat says, and keeps its profile.
#[gpui_kit::test]
fn roles_run_with_profiles(cx: &mut TestAppContext) {
    let root = work_runner::project("profiles");
    let fakes = Fakes::new(&root);
    let folder = |name: &str| fakes.dir.join(name).join("folder");
    let planners = [
        ("070-known", "home"),
        ("071-unknown", "laptop-only"),
        ("072-spent", "work"),
    ];
    for (name, planner) in planners {
        let front = format!("stage: plan\nplanner: {planner}");
        work_runner::task(&root, name, &front, name);
        let write = format!(
            r#"printf %s "$CLAUDE_CONFIG_DIR" > '{0}.new' && mv '{0}.new' '{0}'"#,
            folder(name).display()
        );
        fakes.chat(name, 1, false, Some(write));
    }
    let profiles = r#", "glint.work.maxAgents": 3, "glint.agent.profiles": [
        { "id": "work", "agent": "claude" },
        { "id": "home", "agent": "claude", "model": "sonnet" }
    ]"#;
    work_runner::setup(cx, &work_runner::settings(&fakes, profiles));
    let spent = vec![five_hours(LimitStatus::Rejected, 1.)];
    cx.update(|cx| usage::record_as(Agent::Claude, Some("work"), spent, cx));
    let (_window, workspace) = work_runner::window(cx, &root);
    work_runner::until(cx, "the planners at work", |_| {
        planners.iter().all(|(name, _)| folder(name).is_file())
    });
    let ran_in = planners.map(|(name, _)| std::fs::read_to_string(folder(name)).expect(name));
    let world = work_runner::world();
    let home = world.join("data/profiles/home");
    let folders = [home.clone(), world.join("claude"), home];
    assert_eq!(ran_in, folders.map(|folder| folder.display().to_string()));
    let arguments = fake::args(&fakes.dir.join("070-known/s1"));
    assert!(arguments.contains("--model\nsonnet\n"), "{arguments}");
    let notes = cx.update(|cx| {
        let (chat, _) = workspace.read(cx).runner_chats(72).expect("its chat");
        let entries = chat.read(cx).session().thread().entries().iter();
        let notes = entries.filter_map(|entry| match &entry.kind {
            EntryKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        });
        notes.collect::<Vec<_>>()
    });
    let moved = |note: &String| {
        note.starts_with("work is used up until ") && note.ends_with("; started on home.")
    };
    assert!(notes.iter().any(moved), "{notes:?}");

    let roles = |task: u32, cx: &mut TestAppContext| {
        work_runner::emit(cx, &workspace, WorkEvent::ShowTask(task, false));
        cx.run_until_parked();
        cx.update(|cx| {
            let panel = workspace.read(cx).items_of::<TaskItem>(cx)[0].clone();
            let roles = panel.read(cx).panel().read(cx).roles().into_iter();
            let said = roles.map(|role| (role.agent, role.fallback));
            said.collect::<Vec<_>>()
        })
    };
    let unknown = roles(71, cx);
    let falls_back = ("laptop-only".to_owned(), Some("Claude".to_owned()));
    assert_eq!(unknown[0], falls_back);
    assert_eq!(unknown[1].1, None, "the builder is no profile");
    assert_eq!(roles(72, cx)[0], ("work".to_owned(), None));
}

type Page = Entity<Picker<ProfilesPicker>>;

/// Opens the Agent Profiles page, which asks each profile's agent for its account.
fn open_page(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Page {
    run("glint.agent.profiles.open", workspace, cx);
    let page = cx.update(|_, cx| workspace.read(cx).profiles_picker().expect("the page"));
    until(cx, "the accounts", |cx| {
        let accounts = accounts(&page, cx);
        accounts.iter().all(|account| account != "Checking…")
    });
    page
}

/// The page's rows: the name, the account beside it, and what stands at the end: the limits, or that
/// nobody is signed in.
fn rows(page: &Page, cx: &mut VisualTestContext) -> Vec<(String, String, String)> {
    cx.update(|_, cx| page.read(cx).delegate.rows())
}

fn accounts(page: &Page, cx: &mut VisualTestContext) -> Vec<String> {
    let rows = rows(page, cx).into_iter();
    let said = rows.map(|(_, account, end)| if account.is_empty() { end } else { account });
    said.collect()
}

/// Turns the selected profile's switch: whether a chat goes on there on a usage limit.
fn turn_the_switch(cx: &mut VisualTestContext) {
    frame(cx);
    click("profiles-switch", cx);
}

/// What the selected profile's buttons say.
fn buttons(cx: &mut VisualTestContext) -> Vec<String> {
    frame(cx);
    cx.update(|window, _| {
        let buttons = (0..9_usize).map_while(|ix| window.try_find(("profiles-action", ix)));
        let said = buttons.map(|button| button.label().expect("its words").to_owned());
        said.collect()
    })
}

/// Presses the selected profile's button that says this.
fn press(words: &str, cx: &mut VisualTestContext) {
    let buttons = buttons(cx);
    let at = buttons.iter().position(|said| said == words);
    let at = at.unwrap_or_else(|| panic!("no {words:?} in {buttons:?}"));
    click(("profiles-action", at), cx);
}

/// Claude Code's profiles come before Codex's, an agent's default one first, each with its account,
/// its limits, its folder and its model. With the limits off nothing is said of them. The command
/// that opens the page closes it.
#[gpui_kit::test]
fn the_page_lists_profiles(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    let own = common::isolate().join("claude/account");
    std::fs::write(own, "me@example.com").expect("signed in");
    std::fs::create_dir_all(work()).expect("its folder");
    std::fs::write(work().join("account"), "work@example.com").expect("signed in");
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let limit = vec![five_hours(LimitStatus::Allowed, 0.4)];
    cx.update(|_, cx| usage::record_as(Agent::Claude, Some("work"), limit, cx));
    let page = open_page(&workspace, cx);
    let no_numbers = "no numbers yet";
    let listed = |own: &str, work: &str| {
        [
            ("Claude Code", "me@example.com · max", own),
            ("Claude · work", "work@example.com · max", work),
            ("home", "", "Not signed in"),
            ("Codex", "Not installed", ""),
        ]
        .map(|(name, account, end)| (name.into(), account.into(), end.into()))
    };
    assert_eq!(rows(&page, cx), listed(no_numbers, "5h 40%"));
    keys("down down", cx);
    let home = cx.update(|_, cx| page.read(cx).delegate.selected_entry().cloned());
    let home = home.expect("home");
    assert_eq!(home.folder, Some(claude.home()));
    assert_eq!(home.model.as_deref(), Some("sonnet"));
    let off = claude.settings(
        &claude.profiles(),
        json!({ "glint.agent.usageLimits": "off" }),
    );
    common::settings(&off, cx);
    run("glint.agent.profiles.open", &workspace, cx);
    let page = open_page(&workspace, cx);
    assert_eq!(rows(&page, cx), listed("", ""));
    run("glint.agent.profiles.open", &workspace, cx);
    assert!(cx.update(|_, cx| workspace.read(cx).profiles_picker().is_none()));
}

/// The page is about accounts: a machine of the settings is not on it, nothing there adds one, and
/// no profile signs in on another machine.
#[gpui_kit::test]
fn has_only_accounts(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let machines = json!([{"id": "pc", "name": "Home PC", "ssh": "pc", "folder": "/work"}]);
    let settings = json!({
        "glint.agent.claudePath": claude.0.path("claude"),
        "glint.agent.codexPath": "/nonexistent/codex",
        "glint.agent.profiles": claude.profiles(),
        "glint.machines": machines,
    });
    common::settings(&settings.to_string(), cx);
    let page = open_page(&workspace, cx);
    let names: Vec<String> = rows(&page, cx).into_iter().map(|(name, ..)| name).collect();
    assert_eq!(names, ["Claude Code", "Claude · work", "home", "Codex"]);
    keys("down", cx);
    assert_eq!(buttons(cx), ["Sign In", "Rename…", "Remove…"]);
    let adds = cx.update(|window, _| {
        let adds = (0..9_usize).map_while(|ix| window.try_find(("profiles-add", ix)));
        let said = adds.map(|button| button.label().expect("its words").to_owned());
        said.collect::<Vec<_>>()
    });
    assert_eq!(adds, ["Claude Profile", "Codex Profile"]);
}

/// Sign In, in the row or in the details, opens a chat of that profile, which signs in there, and
/// Sign Out acts on that profile's folder alone.
#[gpui_kit::test]
fn sign_in_and_out_per_profile(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    claude.0.write("home/account", "me@example.com");
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let page = open_page(&workspace, cx);
    assert_eq!(
        accounts(&page, cx)[1..3],
        ["Not signed in", "me@example.com · max"]
    );
    // The row's own button, while another row is the selected one.
    click(("profile-sign-in", 1_usize), cx);
    assert_eq!(chat(&workspace, cx).1, "Claude · work");
    wait(cx, "the sign-in", |_| !claude.log().is_empty());

    let page = open_page(&workspace, cx);
    let both = ["work@example.com · max", "me@example.com · max"];
    assert_eq!(accounts(&page, cx)[1..3], both);
    keys("down down", cx);
    press("Sign Out", cx);
    wait(cx, "the sign-out", |cx| {
        accounts(&page, cx)[2] == "Not signed in"
    });
    assert_eq!(accounts(&page, cx)[1], "work@example.com · max");
    press("Sign In", cx);
    wait(cx, "the second sign-in", |_| claude.log().len() == 3);
    let log = [
        ("login", work()),
        ("logout", claude.home()),
        ("login", claude.home()),
    ];
    let log = log.map(|(what, folder)| format!("{what}|{}", folder.display()));
    assert_eq!(claude.log(), log);
}

/// The profiles that settings.json has.
fn written(cx: &mut VisualTestContext) -> Value {
    let text = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
    let settings: Value = serde_json::from_str(&text.expect("settings.json")).expect("JSON");
    settings["glint.agent.profiles"].clone()
}

/// + Profile adds one under the name typed, and offers to sign it in. Rename… is there before a
/// name is typed, and puts the profile's into the field (owner, 2026-12-17); a default profile's
/// own name is an entry of its id. Remove asks first, and leaves the folder. An entry that Glint
/// refuses stays as it was written.
#[gpui_kit::test]
fn the_page_adds_renames_and_removes(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    claude.0.write("home/account", "me@example.com");
    let refused = json!({ "id": "Bad Id", "agent": "claude" });
    let [work, home] = claude.profiles();
    let profiles = [refused.clone(), work.clone(), home.clone()];
    let (workspace, mut cx) = claude.window(&project, &profiles, cx);
    let cx = &mut cx;
    let page = open_page(&workspace, cx);

    typed("Claude · client", cx);
    click(("profiles-add", 0_usize), cx);
    let client = json!({ "id": "claude-client", "name": "Claude · client", "agent": "claude" });
    assert_eq!(written(cx), json!([refused, work, home, client]));
    let row = ("Claude · client", "", "Not signed in");
    let row = (row.0.to_owned(), row.1.to_owned(), row.2.to_owned());
    assert_eq!(rows(&page, cx)[3], row);
    assert_eq!(buttons(cx), ["Sign In", "Rename…", "Remove…"]);
    click("profiles-model", cx);
    common::choose_option("opus", cx);
    let mut client = client;
    client["model"] = "opus".into();
    assert_eq!(written(cx), json!([refused, work, home, client]));

    keys("up up up", cx);
    let rename = |old: &str, new: &str, cx: &mut VisualTestContext| {
        press("Rename…", cx);
        let field = cx.update(|_, cx| page.read(cx).delegate.query().to_owned());
        assert_eq!(field, old);
        cx.dispatch_action(SelectAll);
        typed(new, cx);
        press(&format!("Rename to “{new}”"), cx);
        assert_eq!(rows(&page, cx)[0].0, new);
    };
    rename("Claude Code", "Team", cx);
    let team = json!({ "id": "claude", "name": "Team" });
    assert_eq!(written(cx), json!([refused, work, home, client, team]));
    turn_the_switch(cx);
    let paused = json!({ "id": "claude", "name": "Team", "paused": true });
    assert_eq!(written(cx), json!([refused, work, home, client, paused]));
    turn_the_switch(cx);
    assert_eq!(written(cx), json!([refused, work, home, client, team]));
    rename("Team", "Claude Code", cx);
    assert_eq!(written(cx), json!([refused, work, home, client]));

    keys("down down", cx);
    press("Remove…", cx);
    click("profiles-remove-no", cx);
    keys("cmd-enter", cx);
    assert_eq!(written(cx), json!([refused, work, home, client]), "it asks");
    click("profiles-remove-yes", cx);
    assert_eq!(written(cx), json!([refused, work, client]));
    assert!(claude.home().is_dir(), "its folder stays");
}

/// A chat whose account is used up passes a paused profile over, the default one too, and its row
/// says so. The person can still pick it.
#[gpui_kit::test]
fn a_paused_profile_is_passed_over_but_can_be_picked(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&["talk"]);
    for folder in [common::isolate().join("claude"), work(), claude.home()] {
        std::fs::create_dir_all(&folder).expect("its folder");
        std::fs::write(folder.join("account"), "me@example.com").expect("signed in");
    }
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let next = |from: Option<&str>, cx: &mut VisualTestContext| {
        let next = cx.update(|_, cx| switch::next_of(Agent::Claude, from, cx));
        next.map(|account| account.name())
    };
    let page = open_page(&workspace, cx);
    assert_eq!(next(None, cx).as_deref(), Some("Claude · work"));
    keys("down", cx);
    turn_the_switch(cx);
    assert_eq!(next(None, cx).as_deref(), Some("home"));
    assert_eq!(next(Some("home"), cx).as_deref(), Some("Claude Code"));
    keys("up", cx);
    turn_the_switch(cx);
    assert_eq!(next(Some("home"), cx), None);
    let (goes, stays) = (
        "me@example.com · max",
        "by hand only · me@example.com · max",
    );
    assert_eq!(accounts(&page, cx)[..3], [stays, stays, goes]);
    let [mut paused, home] = claude.profiles();
    paused["paused"] = true.into();
    let default = json!({ "id": "claude", "paused": true });
    assert_eq!(written(cx), json!([paused, home, default]));

    run("glint.agent.profiles.open", &workspace, cx);
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.new_chat_in_front(window, cx)));
    frame(cx);
    click_at("agent-card-work", cx);
    let (picked, label) = chat(&workspace, cx);
    assert_eq!(label, "Claude · work");
    say("Fix the export", &picked, cx);
    assert_eq!(claude.log(), [format!("chat 1|{}", work().display())]);

    open_page(&workspace, cx);
    keys("down", cx);
    turn_the_switch(cx);
    assert_eq!(next(None, cx).as_deref(), Some("Claude · work"));
}

/// In a window too low for the details they scroll, and the buttons that add a profile stay under
/// them where a click finds them.
#[gpui_kit::test]
fn the_buttons_that_add_a_profile_stay_in_a_low_window(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let limits = [
        WindowKind::FiveHour,
        WindowKind::Weekly,
        WindowKind::WeeklyOpus,
    ];
    let limits = limits.map(|kind| Limit {
        kind,
        ..five_hours(LimitStatus::Allowed, 0.4)
    });
    cx.update(|_, cx| usage::record_as(Agent::Claude, Some("work"), limits.to_vec(), cx));
    cx.simulate_resize(size(px(900.), px(420.)));
    open_page(&workspace, cx);
    keys("down", cx);
    frame(cx);
    let before = written(cx).as_array().map_or(0, Vec::len);
    click(("profiles-add", 0_usize), cx);
    let after = written(cx).as_array().map_or(0, Vec::len);
    assert_eq!(after, before + 1);
}

/// A page that stays open says what is left now, not what was left when it opened: a limit that
/// started over meanwhile is gone.
#[gpui_kit::test]
fn an_open_page_follows_the_clock(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    let own = common::isolate().join("claude/account");
    std::fs::write(own, "me@example.com").expect("signed in");
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let page = open_page(&workspace, cx);
    let limit = Limit {
        resets_at: Some(SystemTime::now() + Duration::from_secs(3)),
        ..five_hours(LimitStatus::Rejected, 1.)
    };
    cx.update(|_, cx| usage::record_as(Agent::Claude, None, vec![limit], cx));
    frame(cx);
    assert_eq!(rows(&page, cx)[0].2, "5h 100%");
    until(cx, "the limit starts over", |cx| {
        cx.executor().advance_clock(Duration::from_secs(60));
        rows(&page, cx)[0].2 == "no numbers yet"
    });
}

/// With `glint.agent.switchOnLimit` = `off` no chat goes on with another account, so the switch is
/// dim, does nothing, and says where that is set.
#[gpui_kit::test]
fn the_switch_is_dim_when_switching_is_off(cx: &mut TestAppContext) {
    let project = Project::rust();
    let claude = Claude::new(&[]);
    let (workspace, mut cx) = claude.window(&project, &claude.profiles(), cx);
    let cx = &mut cx;
    let said = "agent-profiles-switching-off";
    open_page(&workspace, cx);
    frame(cx);
    assert_eq!(cx.debug_bounds(said), None);
    let off = claude.settings(
        &claude.profiles(),
        json!({ "glint.agent.switchOnLimit": "off" }),
    );
    common::settings(&off, cx);
    run("glint.agent.profiles.open", &workspace, cx);
    open_page(&workspace, cx);
    frame(cx);
    assert!(cx.debug_bounds(said).is_some());
    let before = written(cx);
    turn_the_switch(cx);
    assert_eq!(written(cx), before);
}
