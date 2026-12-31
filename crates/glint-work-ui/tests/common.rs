//! Shared helpers for the view tests: the tools' own, with the keys of the chat and of Work bound too, a project
//! with its tasks, and stand-in chats.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_agent::Agent;
use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_l10n::Locale;
use glint_tasks::Config;
use glint_tools::test_support::{self, TempDir, views};
use glint_work_ui::board::{Card, Inputs};
use glint_work_ui::{ChatLinks, Snapshot, read_snapshot};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Focusable, Global, Modifiers,
    Pixels, Render, TestAppContext, VisualTestContext, Window,
};
use serde_json::Value;

pub use glint_tools::test_support::views::*;

/// Opens `build` in a headless window, as [`views::open`] does, and brings the window to the front: a field in it is
/// told when it loses the keyboard.
pub fn open<V: Render + Focusable + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    struct Ready;
    impl Global for Ready {}
    let opened = views::open(cx, build);
    // Once an app: a key bound twice acts twice.
    if !cx.update(|cx| cx.has_global::<Ready>()) {
        cx.update(|cx| cx.set_global(Ready));
        cx.update(glint_git_ui::init);
        cx.update(glint_agent_ui::init);
        cx.update(glint_work_ui::init);
    }
    cx.update_window(opened.0, |_, window, _| window.activate_window())
        .expect("the window");
    settle(cx, opened.0);
    opened
}

/// Where the last frame drew the element with this selector.
pub fn bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(window, cx).debug_bounds(selector)
}

/// Whether the last frame drew the element with this selector.
pub fn drawn(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) -> bool {
    bounds(cx, window, selector).is_some()
}

/// Clicks the element with this selector.
pub fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
    let bounds = bounds(cx, window, selector).unwrap_or_else(|| panic!("no {selector}"));
    VisualTestContext::from_window(window, cx)
        .simulate_click(bounds.center(), Modifiers::default());
    settle(cx, window);
}

/// Clicks the button with this id.
pub fn click_id(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) {
    frame(cx, window);
    cx.update_window(window, |_, window, cx| window.click(id, cx))
        .expect("the window");
    settle(cx, window);
}

/// Opens the menu of the button with this id and clicks its row `row`.
pub fn choose(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
    row: usize,
) {
    click_id(cx, window, id);
    cx.update_window(window, |_, window, cx| {
        window.within("popup-menu").click(row, cx)
    })
    .expect("the window");
    settle(cx, window);
}

/// Opens the list of the `Select` with this id and clicks its option called `label`.
pub fn pick(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
    label: &str,
) {
    click_id(cx, window, id);
    cx.update_window(window, |_, window, cx| {
        let mut list = window.within("select-list");
        let called = |ix: &usize| {
            let options = list.find_all(("select-option", *ix));
            options.iter().any(|option| option.label() == Some(label))
        };
        let option = (0..60_usize).find(called);
        let option = option.unwrap_or_else(|| panic!("the list has no {label:?}"));
        list.click(("select-option", option), cx)
    })
    .expect("the window");
    settle(cx, window);
}

/// Whether a tooltip comes when the pointer rests on the element with this selector.
pub fn has_tooltip(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> bool {
    let bounds = bounds(cx, window, selector).unwrap_or_else(|| panic!("no {selector}"));
    let mut visual = VisualTestContext::from_window(window, cx);
    for at in [Default::default(), bounds.center()] {
        visual.simulate_mouse_move(at, None, Modifiers::none());
        visual.executor().advance_clock(Duration::from_secs(1));
        visual.run_until_parked();
    }
    frame(cx, window);
    drawn(cx, window, "tooltip")
}

/// Drags the element with the selector `from` onto the one with the selector `to`.
pub fn drag(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    from: &'static str,
    to: &'static str,
) {
    let [from, to] = [from, to].map(|selector| {
        let bounds = bounds(cx, window, selector);
        bounds.unwrap_or_else(|| panic!("no {selector}")).center()
    });
    cx.update_window(window, |_, window, cx| window.drag(from, to, cx))
        .expect("the window");
    settle(cx, window);
}

/// The project of one test, with its tasks in `tasks/`. Its folder goes with it.
pub struct Project(TempDir);

impl Project {
    /// A folder git does not know.
    pub fn folder() -> Self {
        Self(TempDir::new("work").expect("a folder"))
    }

    /// A git repository with one commit on `main`.
    pub fn repository() -> Self {
        let project = Self::folder();
        test_support::init_repo(project.root()).expect("git init");
        project.write("README.md", "hello\n");
        project.commit("init");
        project
    }

    pub fn root(&self) -> &Path {
        self.0.path()
    }

    pub fn git(&self, args: &[&str]) -> String {
        test_support::git(self.root(), args).expect("git")
    }

    pub fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        test_support::write(self.root(), path, text).expect("a file");
        // Part by part, so that the path has the system's own separator, as the app's paths have.
        self.root().join(path.split('/').collect::<PathBuf>())
    }

    /// Writes `tasks/<name>/task.md` with `front` as its front matter and `text` under it; gives the task's
    /// folder.
    pub fn task(&self, name: &str, front: &str, text: &str) -> PathBuf {
        self.write(
            &format!("tasks/{name}/task.md"),
            &format!("---\n{front}\n---\n{text}\n"),
        );
        self.root().join("tasks").join(name)
    }

    /// Makes `tasks/<name>/task.json` of `front`, changed by `change`; gives the task's folder.
    pub fn json_task(&self, name: &str, front: &str, change: impl FnOnce(&mut Value)) -> PathBuf {
        let folder = self.root().join("tasks").join(name);
        std::fs::create_dir_all(&folder).expect("the task's folder");
        let number = name[..3].parse().expect("the task's number");
        let text = format!("---\n{front}\n---\n# {name}");
        glint_tasks::json::create(&folder, number, &text, None).expect("the task");
        glint_tasks::json::update(&folder, |task| {
            change(task);
            Ok(())
        })
        .expect("the task's change");
        folder
    }

    /// Its tasks, as the window reads them.
    pub fn read(&self) -> Snapshot {
        read_snapshot(self.root(), Config::legacy())
    }

    /// A chat of the project: a past one, in the state a live one would have.
    pub fn chat(&self, agent: Agent, id: &str, state: Option<State>) -> Row {
        let summary = SessionSummary {
            id: id.into(),
            title: id.into(),
            modified: SystemTime::now(),
            path: self.root().join(format!("{id}.jsonl")),
            agent,
            folder: self.root().to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        };
        let mut row = Row::past(&summary, self.root());
        row.state = state;
        row
    }
}

/// The agent and the session of a chat, as a task names it.
pub fn key(row: &Row) -> (String, String) {
    let session = row.session.clone().expect("a session");
    (row.agent.as_str().to_string(), session)
}

/// Which chat is which task's.
pub fn links(pairs: &[(&Row, u32)]) -> ChatLinks {
    ChatLinks::new(pairs.iter().map(|(row, task)| {
        let (agent, session) = key(row);
        (agent, session, *task)
    }))
}

/// The board's cards.
pub fn cards(snapshot: &Snapshot, chats: &[Row], links: &ChatLinks) -> Vec<Card> {
    let inputs = Inputs {
        snapshot,
        chats,
        links,
        places: &[],
        pending: &HashMap::new(),
        locale: Locale::En,
    };
    inputs.cards()
}

pub fn card(cards: &[Card], number: u32) -> &Card {
    let card = cards.iter().find(|card| card.number == number);
    card.unwrap_or_else(|| panic!("no card {number}"))
}
