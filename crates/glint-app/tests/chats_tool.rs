//! The list of chats in a window: what its search finds, what its rows do, and what the system is
//! told of a chat that nobody looks at.
#![cfg(unix)]

use glint_work::host::work_asks::*;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use glint_agent::fake::{self, Step};
use glint_agent::history::SessionSummary;
use glint_agent::search::Part;
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::{Place, Remover, chat_search, chats_list};
use glint_base::config::write_user_setting;
use glint_base::item::TabItem as _;
use glint_base::persistence::SerializedItem;
use glint_base::tool_id::ToolId;
use glint_base::tools::Dock;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::chats::{ChatsList, RowActionKind};
use glint_tabs::items::tools::AgentItem;
use glint_ui::Tone;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Modifiers, MouseButton, TestAppContext, point, px};
use serde_json::{Value, json};

use crate::app::{App, Chat, agent, asks, fails, past_chat, replies, repository};
use crate::common::{self, Project, keys, typed};

const MINUTE: Duration = Duration::from_secs(60);

/// The person's settings: the list has no row for the main chat, which main_chat.rs tests, and a
/// chat finds no agent but the stand-ins.
fn settings() -> Value {
    json!({ "glint.agents.mainChat": false, "glint.agent.claudePath": "/nobody/claude" })
}

/// A conversation with Claude Code in `folder` that ended `age` ago: the person and the agent say
/// `said` in turn. Its first words are its title.
fn past_talk(id: &str, said: &[&str], age: Duration, folder: &Path) -> PathBuf {
    let path = past_chat(id, said[0], folder);
    let line = |(n, text): (usize, &&str)| {
        let (from, message) = if n % 2 == 0 {
            ("user", json!({ "role": "user", "content": text }))
        } else {
            let content = json!([{ "type": "text", "text": text }]);
            let id = format!("{id}-m{n}");
            let message = json!({ "id": id, "role": "assistant", "content": content });
            ("assistant", message)
        };
        let uuid = format!("{id}-{n}");
        let line = json!({ "type": from, "sessionId": id, "uuid": uuid, "message": message });
        format!("{line}\n")
    };
    let lines: String = said.iter().enumerate().map(line).collect();
    std::fs::write(&path, lines).expect("the conversation");
    let kept = File::options().write(true).open(&path);
    let kept = kept.and_then(|file| file.set_modified(SystemTime::now() - age));
    kept.expect("its time");
    path
}

/// The name a row gives the project: its folder's.
fn name(project: &Project) -> String {
    let name = project.root().file_name().expect("a name");
    name.to_string_lossy().into_owned()
}

/// What the list shows for what is typed into its search.
#[derive(Debug, PartialEq)]
struct Found {
    /// The titles of the chats whose title says it, or of all when nothing is typed.
    titles: Vec<String>,
    /// The chats that say it: "title (project): the line with the «words»".
    says: Vec<String>,
    /// What it says of the search below them.
    notes: Vec<String>,
}

impl Found {
    fn new(titles: &[&str], says: &[String], notes: &[&str]) -> Self {
        let owned = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        Self {
            titles: owned(titles),
            says: says.to_vec(),
            notes: owned(notes),
        }
    }
}

impl App<'_> {
    /// The list, with the keyboard left where it is.
    fn list(&mut self) -> Entity<ChatsList> {
        let lists = self
            .workspace
            .read_with(self.cx, |ws, cx| ws.chats_lists(cx));
        lists.first().expect("Chats").clone()
    }

    /// Types `text` into the search of the list, in place of what it holds.
    pub(super) fn searches(&mut self, text: &str) {
        self.run("glint.agents.findChats");
        keys("cmd-a", self.cx);
        typed(text, self.cx);
    }

    /// The titles it shows, in order.
    pub(super) fn listed(&mut self) -> Vec<String> {
        let rows = self.list().update(self.cx, |list, cx| list.rows(cx));
        rows.into_iter().map(|row| row.title).collect()
    }

    fn finds(&mut self) -> Found {
        let (sections, notes) = self.list().update(self.cx, |list, cx| {
            (list.sections(cx), list.search_notes(cx))
        });
        let mut found = Found::new(&[], &[], &[]);
        found.notes = notes;
        for row in sections.into_iter().flat_map(|section| section.rows) {
            let project = row.project_name();
            let Some(at) = row.found else {
                found.titles.push(row.title);
                continue;
            };
            let (line, words) = (at.snippet.text, at.snippet.matched);
            let [before, after] = [&line[..words.start], &line[words.end..]];
            let line = format!("{before}«{}»{after}", &line[words]);
            found
                .says
                .push(format!("{} ({project}): {line}", row.title));
        }
        found
    }
}

/// ↓ and ↑ go over the rows and Enter opens one. ⌘F finds in the chat, or in the list when that
/// has the keyboard, and ⌘N starts a chat from there.
#[gpui_kit::test]
fn the_keyboard_in_the_list_and_in_its_chat(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    past_talk("alpha", &["Alpha plan"], MINUTE, project.root());
    past_talk("beta", &["Beta plan"], 2 * MINUTE, project.root());
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    let both = Found::new(&["Alpha plan", "Beta plan"], &[], &[]);
    app.shows(both, App::finds);
    // Three ↓ stop at the second and last row.
    let alpha = app.new_by(|app| {
        for key in ["down", "down", "down", "up", "enter"] {
            keys(key, app.cx);
        }
    });
    app.shows(vec!["Alpha plan".to_owned()], |app| app.said(&alpha));

    // Which has the keyboard: the chat's field, its find bar, the list's search.
    let list = app.list();
    let keyboard = |chat: &Chat, app: &mut App| {
        app.with(chat, |chat, window, cx| {
            [
                chat.is_prompt_focused(window, cx),
                chat.is_find_focused(window, cx),
                list.read(cx).is_search_focused(window, cx),
            ]
        })
    };
    assert_eq!(keyboard(&alpha, &mut app), [true, false, false]);
    keys("cmd-f", app.cx);
    assert_eq!(keyboard(&alpha, &mut app), [false, true, false]);
    keys("cmd-shift-a", app.cx);
    for _ in 0..2 {
        keys("cmd-f", app.cx);
        assert_eq!(keyboard(&alpha, &mut app), [false, false, true]);
    }
    let new = app.new_by(|app| keys("cmd-n", app.cx));
    assert_eq!(keyboard(&new, &mut app), [true, false, false]);
}

/// The ages in the list ("5m") go on with nothing else to draw it: once a minute, for as long as it
/// is in sight.
#[gpui_kit::test]
fn the_ages_in_the_list_go_on(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    past_talk("alpha", &["Alpha plan"], MINUTE, project.root());
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    app.shows(Found::new(&["Alpha plan"], &[], &[]), App::finds);
    let list = app.list();
    let redraws = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = redraws.clone();
    let _watch = app
        .cx
        .update(|_, cx| cx.observe(&list, move |_, _| seen.set(seen.get() + 1)));
    for minute in 1..=2 {
        app.cx.run_until_parked();
        redraws.set(0);
        app.cx.executor().advance_clock(Duration::from_secs(60));
        app.cx.run_until_parked();
        assert_eq!(redraws.get(), 1, "minute {minute}");
    }
}

/// Every known project's chats are searched, also those older than the 200 newest that are listed.
/// Those that say it come after those whose title does, under a heading, the newest first, in
/// rows as high as the others with the line that says it. The setting turns that off and on.
#[gpui_kit::test]
fn the_list_finds_chats_by_their_text(cx: &mut TestAppContext) {
    let (here, there) = (Project::new(&[]), Project::new(&[]));
    past_talk(
        "parser",
        &["Fix the parser", "Fixed."],
        MINUTE / 6,
        here.root(),
    );
    let blink = [
        "Explain the caret blink",
        "It blinks twice a second.",
        "And what does the parser do with it?",
        "Nothing at all.",
    ];
    past_talk("blink", &blink, MINUTE / 2, here.root());
    for n in 1..200_u32 {
        let title = format!("Chat number {n}");
        let said = [title.as_str(), "Done."];
        past_talk(&format!("chat-{n}"), &said, n * MINUTE, there.root());
    }
    let old = [
        "Rename the config loader",
        "Renamed. The Parser still reads the old name.",
    ];
    past_talk("old", &old, 30 * 24 * 60 * MINUTE, there.root());
    let mut app = App::open(&here, settings(), cx);
    let _there = app.window(Some(there.root()));
    // The list learns of the other folder as its window comes to the front again.
    app.act(|_, window, _| window.activate_window());
    app.until("the past chats", |app| app.finds().titles.len() == 200);
    assert!(!app.finds().titles.contains(&old[0].to_owned()));

    let by_text = |title: &str, project, line| format!("{title} ({}): {line}", name(project));
    let says = [
        by_text(blink[0], &here, "And what does the «parser» do with it?"),
        by_text(
            old[0],
            &there,
            "Renamed. The «Parser» still reads the old name.",
        ),
    ];
    app.searches("parser");
    app.shows(Found::new(&["Fix the parser"], &says, &[]), App::finds);
    let parts = [
        ("agents-row-0", 46.),
        ("agents-list-found", 0.),
        ("agents-row-1", 46.),
        ("agents-row-2", 46.),
    ];
    let mut above = px(0.);
    for (part, height) in parts {
        assert!(app.draws(part), "{part}");
        let drawn = app.cx.debug_bounds(part).expect("its place");
        assert!(drawn.top() >= above, "{part}");
        assert!(height == 0. || drawn.size.height == px(height), "{part}");
        above = drawn.bottom();
    }
    assert!(app.draws("agents-row-snippet-1"));
    // Its heading folds those found by their text, and them alone.
    let heading = "section-label-Found in conversations";
    app.click_drawn(heading);
    app.shows(Found::new(&["Fix the parser"], &[], &[]), App::finds);
    app.click_drawn(heading);
    app.shows(Found::new(&["Fix the parser"], &says, &[]), App::finds);

    let says = [by_text(blink[0], &here, "It «blinks» twice a second.")];
    for (on, says) in [(false, &[][..]), (true, &says[..])] {
        let mut settings = settings();
        settings["glint.agent.searchChatText"] = json!(on);
        common::settings(&settings.to_string(), app.cx);
        app.searches("blinks");
        app.shows(Found::new(&[], says, &[]), App::finds);
    }
}

/// The button beside the search starts a chat, as ⌘N does.
#[gpui_kit::test]
fn new_chat_from_the_top(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    let by_key = app.new_by(|app| keys("cmd-n", app.cx));
    app.chats_list();
    let by_button = app.new_by(|app| app.click_drawn("chats-new-chat"));
    for chat in [by_key, by_button] {
        assert_eq!(app.said(&chat), Vec::<String>::new());
    }
}

/// A click on a heading folds its part and opens it again, and the next start has it as it was
/// left: this one begins with what the one before kept.
#[gpui_kit::test]
fn groups_stay_folded(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    past_talk("alpha", &["Alpha plan"], MINUTE, project.root());
    past_talk("beta", &["Beta plan"], 2 * MINUTE, project.root());
    let file = common::isolate().join("data/pinned-chats.json");
    std::fs::write(&file, r#"{ "pinned": [], "recentsFolded": true }"#).expect("what was kept");
    let kept = |_: &mut App| {
        let text = std::fs::read_to_string(&file).expect("the file");
        let kept: Value = serde_json::from_str(&text).expect("what is kept");
        [&kept["folded"], &kept["recentsFolded"]].map(|part| *part == json!(true))
    };
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    // The headings come with the first pin.
    let both = ["Alpha plan", "Beta plan"].map(str::to_owned).to_vec();
    app.shows(both.clone(), App::listed);
    app.choose_in_row_menu(RowActionKind::Pin, "Alpha plan");
    app.shows(both[..1].to_vec(), App::listed);
    assert_eq!(kept(&mut app), [false, true]);
    for (heading, listed, folded) in [
        ("section-label-Recents", &both[..], [false, false]),
        ("section-label-Pinned", &both[1..], [true, false]),
        ("section-label-Recents", &[], [true, true]),
    ] {
        app.click_drawn(heading);
        assert_eq!(app.listed(), listed, "{heading}");
        app.shows(folded, kept);
    }
}

/// The words before it give way first, from the start and a whole word at a time, also in a list
/// as narrow as a panel gets.
#[gpui_kit::test]
fn a_found_rows_line_shows_the_query_in_the_narrowest_list(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let before = "Renamed the config loader and the settings reader, then the ";
    let reply = format!("{before}parser reads the new name once, when the app starts.");
    past_talk(
        "tidy",
        &["Tidy the imports", &reply],
        MINUTE,
        project.root(),
    );
    let mut app = App::open(&project, settings(), cx);
    app.act(|ws, _, cx| ws.set_dock_size(Dock::Left, 220., cx));
    app.searches("parser");
    app.until("the chat that says it", |app| app.finds().says.len() == 1);
    let line = "agents-row-snippet-0";
    assert!(app.draws(line));
    let [line_at, before_at, words_at] = [
        line,
        "agents-row-snippet-0-before",
        "agents-row-snippet-0-at",
    ]
    .map(|part| app.cx.debug_bounds(part).expect(part));
    // The word is wider than this, so some of it at least is in sight.
    let some = px(24.);
    assert!(words_at.left() >= line_at.left() && words_at.left() + some <= line_at.right());
    assert!(before_at.right() <= words_at.left());
    let shown = chat_search::shown_before(line).expect("the words before it");
    let kept = shown.strip_prefix('…').expect("cut at its start");
    let cut = before.strip_suffix(kept).expect("cut at its start alone");
    assert!(!kept.is_empty() && cut.ends_with(' '), "{shown:?}");
}

/// A long conversation that says "parser" in its first reply and in its last question.
fn long_talk(id: &str, title: &str, age: Duration, folder: &Path) {
    let mut said = vec![
        title.to_owned(),
        "Done. The parser reads the new name.".into(),
    ];
    for n in 1..=30 {
        said.push(format!("Question {n}"));
        said.push(format!("Answer {n}, which says nothing more."));
    }
    said.extend(["Is the parser done?".into(), "Yes.".into()]);
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    past_talk(id, &said, age, folder);
}

impl App<'_> {
    /// `chat` is in front, and its find bar, which has the keyboard, has found `query` in the reply
    /// that the row in the list showed: the match `count` ("1 of 2"), in sight.
    #[track_caller]
    fn is_at_the_place(&mut self, query: &str, count: &str, chat: &Chat) {
        let window = self.act(|_, window, _| window.window_handle());
        let counted =
            |app: &mut Self| chat.read_with(app.cx, |chat, cx| chat.find_count(window, cx));
        self.shows(Some(count.to_owned()), counted);
        common::frame(self.cx);
        let (typed, current, reply, focused) = self.with(chat, |chat, window, cx| {
            let mut entries = chat.session().thread().entries().iter();
            let says = |kind: &EntryKind| matches!(kind, EntryKind::Text { text, .. } if text.contains("parser"));
            let reply = entries.find(|entry| says(&entry.kind)).map(|entry| entry.id);
            let handle = window.window_handle();
            let current = chat.find_current(handle);
            let focused = chat.is_find_focused(window, cx);
            (chat.find_query(handle, cx), current, reply, focused)
        });
        assert_eq!((typed.as_str(), current), (query, reply));
        assert!(focused && self.in_sight(chat));
        let reply = format!("agent-reply-{}", reply.expect("the reply").0).leak();
        let [seen, reply] = ["agent-conversation", reply].map(|part| self.cx.debug_bounds(part));
        let (seen, reply) = (seen.expect("the conversation"), reply.expect("the reply"));
        assert!(reply.top() >= seen.top() && reply.top() < seen.bottom());
    }
}

/// A row found by its text opens the chat with its find bar at the place the row showed: a past
/// chat in a new tab, an open one where it is, as the open chat's row that it is. While a newer
/// query is searched the rows of the one before stay, and open with that.
#[gpui_kit::test]
fn a_chat_found_by_its_text_opens_at_the_place(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let (past, other) = ("Rename the config loader", "Split the token stream");
    long_talk("past", past, 120 * MINUTE, project.root());
    long_talk("other", other, 60 * MINUTE, project.root());
    let mut app = App::open(&project, settings(), cx);
    let (title, reply) = ("Fix the caret glide", "Done. The parser is fine as it is.");
    let open = app.new_chat("open", &[replies(reply)]);
    app.say(title, &open);
    past_talk("open", &[title, reply], MINUTE, project.root());

    app.searches("parser");
    app.until("the chats that say it", |app| app.finds().says.len() == 3);
    let chat = app.new_by(|app| app.choose_chat(past));
    app.is_at_the_place("parser", "1 of 2", &chat);
    assert!(app.row_menu(title).contains(&RowActionKind::Close));
    keys("escape", app.cx);
    app.choose_chat(title);
    app.is_at_the_place("parser", "1 of 1", &open);
    assert_eq!(app.chats().len(), 2);

    app.searches("parse");
    app.until("the chats that say it", |app| app.finds().says.len() == 3);
    let list = app.list();
    let chat = app.new_by(|app| {
        app.cx.update(|window, cx| {
            window.input("x", cx);
            list.update(cx, |list, cx| {
                let row = list.rows(cx).iter().position(|row| row.title == other);
                list.select_row(row.expect("the row found before"), cx);
            });
        });
        app.cx.run_until_parked();
    });
    app.is_at_the_place("parse", "1 of 2", &chat);
}

/// The list never waits for chats to be read. Right after the keys it shows those whose title says
/// it. The rest are read in the background, the newest first, and join the end, while a line says
/// how far that is.
#[gpui_kit::test]
fn the_list_reads_chats_in_the_background(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    past_talk(
        "chat-0",
        &["Fix the parser", "Fixed."],
        MINUTE / 2,
        project.root(),
    );
    let say_it = [3, 20, 35];
    for n in 1..40_u32 {
        let title = format!("Chat number {n}");
        let does = if say_it.contains(&n) {
            "reads the parser"
        } else {
            "is done"
        };
        let said = [title.as_str(), &format!("Chat {n} {does}.")];
        past_talk(&format!("chat-{n}"), &said, n * MINUTE, project.root());
    }
    let mut app = App::open(&project, settings(), cx);
    app.until("the past chats", |app| app.finds().titles.len() == 40);
    app.run("glint.agents.findChats");
    // Typed, and drawn after each key. Nothing ran in the background since.
    app.cx.update(|window, cx| window.input("parser", cx));
    let parts = ["agents-row-0", "agents-row-1", "agents-list-found"];
    let drawn = parts.map(|part| app.cx.debug_bounds(part).is_some());
    assert_eq!(drawn, [true, false, false]);

    let started = Instant::now();
    let (mut seen, mut read, mut found_while_reading) = (Vec::new(), 0, false);
    // One task after the other. What is ready in the background runs before the window hears of any
    // of it: so the first results come while chats are still read, whatever the order of the rest.
    while app.cx.dispatcher.tick(true) || app.cx.dispatcher.tick(false) {
        let now = app.finds();
        assert_eq!(now.titles, ["Fix the parser"]);
        assert!(now.says.starts_with(&seen), "{seen:?}, then {:?}", now.says);
        for note in &now.notes {
            let number = note.strip_prefix("Reading chats… ");
            let number = number.and_then(|note| note.strip_suffix(" of 40")?.parse().ok());
            let number = number.unwrap_or_else(|| panic!("{note:?}"));
            assert!((read..40).contains(&number), "{number} after {read}");
            read = number;
            found_while_reading |= (1..say_it.len()).contains(&now.says.len());
        }
        seen = now.says;
        assert!(started.elapsed() < HANG_GUARD);
    }
    assert!(found_while_reading);
    let project = name(&project);
    let says = say_it.map(|n| format!("Chat number {n} ({project}): Chat {n} reads the «parser»."));
    assert_eq!(app.finds(), Found::new(&["Fix the parser"], &says, &[]));
}

/// A chat of Cursor or of an added agent that Glint never opened is searched by its title alone,
/// and the list says so. One that Glint showed is searched by what it said.
#[gpui_kit::test]
fn the_list_says_what_it_searched_by_title(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, settings(), cx);
    let now = SystemTime::now();
    let chat = |title: &str, agent, minutes: u32| SessionSummary {
        id: title.to_owned(),
        title: title.to_owned(),
        modified: now - minutes * MINUTE,
        path: PathBuf::new(),
        agent,
        folder: project.root().to_owned(),
        branch: None,
        profile: None,
        machine: None,
    };
    let shown = chat("Fix the lexer", Agent::Cursor, 1);
    let listed = vec![
        shown.clone(),
        chat("Explain the caret", Agent::Cursor, 2),
        chat("Tidy the imports", Agent::Cursor, 3),
        chat("Plan the release", Agent::added("lister", "Lister"), 4),
    ];
    let said = [
        Part::person("Fix the lexer"),
        Part::agent("The parser is fine as it is."),
    ];
    let list = app.chats_list();
    app.cx.update(|_, cx| {
        let chats = list.update(cx, |list, cx| list.folder_chats(project.root(), cx));
        chats.update(cx, |chats, cx| chats.show_sessions(listed, cx));
        chat_search::keep_shown(&shown, said.into(), cx);
    });
    app.until("the chats", |app| app.finds().titles.len() == 4);
    app.searches("parser");
    let says = format!(
        "Fix the lexer ({}): The «parser» is fine as it is.",
        name(&project)
    );
    let notes = [
        "2 Cursor chats are searched by title: Glint has not opened them",
        "1 Lister chat is searched by title: Glint has not opened it",
    ];
    app.shows(Found::new(&[], &[says], &notes), App::finds);
    assert!(app.draws("agents-list-search-notes"));
}

/// A conversation removed by hand takes the text that Glint kept of it along with the next search,
/// in memory and on the disk. The other's stays.
#[gpui_kit::test]
fn kept_text_of_a_removed_transcript_goes(cx: &mut TestAppContext) {
    let (project, kept) = (Project::new(&[]), Project::new(&[]));
    let fixed = ["Fix the caret", "The parser is fixed."];
    let fixed = past_talk("fixed", &fixed, MINUTE, project.root());
    let blinks = ["Explain the blink", "The parser blinks it."];
    past_talk("blinks", &blinks, 2 * MINUTE, project.root());
    let mut app = App::open(&project, settings(), cx);
    app.cx
        .update(|_, cx| chat_search::keep_text_in(Some(kept.root().to_owned()), cx));
    // Of which of the two it keeps the text: in memory, then on the disk.
    let keeps = |app: &mut App| {
        let chats = ["fixed", "blinks"];
        let in_memory = app
            .cx
            .update(|_, cx| chats.map(|chat| chat_search::kept(Agent::Claude, chat, cx).is_some()));
        let file = |chat| kept.path(&format!("claude/{chat}.json"));
        (in_memory, chats.map(|chat| file(chat).exists()))
    };
    app.searches("parser");
    app.shows(([true; 2], [true; 2]), keeps);
    std::fs::remove_file(fixed).expect("removed by hand");
    app.searches("parser");
    app.shows(([false, true], [false, true]), keeps);
    assert_eq!(app.finds().says.len(), 1);
}

impl App<'_> {
    /// The tabs of the chats in their order, and whether each is in front.
    fn tabs_of_chats(&mut self) -> Vec<(String, bool)> {
        self.act(|ws, _, cx| {
            let tabs = ws.items_of::<AgentItem>(cx).into_iter().map(|tab| {
                let title = tab.read(cx).tab_title(cx).to_string();
                (title, ws.is_shown(tab.entity_id(), cx))
            });
            tabs.collect()
        })
    }
}

/// Fork Chat from Here opens the fork right after its chat, in front, and the list shows it right
/// under it. The link of its first line brings the chat to the front, and opens it again from its
/// session once it is closed. A title cut to a tab's length keeps the fork's mark.
#[gpui_kit::test]
fn a_fork_is_a_tab_beside_its_chat(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let root = project.root();
    let mut app = App::open(&project, settings(), cx);
    let title = "Rename the configuration loader everywhere";
    let original = app.new_chat("original", &[replies("One.")]);
    app.say(title, &original);
    let other = app.new_chat("other", &[replies("Two.")]);
    app.say("Other chat", &other);

    app.bring_to_front(&original);
    let fork = app.new_by(|app| {
        keys("cmd-shift-p", app.cx);
        typed("Fork Chat from Here", app.cx);
        keys("enter", app.cx);
        app.until("the fork", |app| app.live().len() == 3);
    });
    let tab = |title: &str, in_front: bool| (title.to_owned(), in_front);
    let (cut, marked) = ("Rename the…", "Rename the… (fork)");
    let after = [tab(cut, false), tab(marked, true), tab("Other chat", false)];
    assert_eq!(app.tabs_of_chats(), after);
    for chat in [&original, &fork] {
        assert_eq!(app.said(chat), [title]);
        assert_eq!(app.answers(chat), ["One."]);
    }
    fork.read_with(app.cx, |fork, _| {
        assert_eq!(fork.forked_from(), Some(title));
        assert_eq!((fork.root(), fork.session().cwd()), (Some(root), root));
    });
    let session = |chat: &Chat, app: &mut App| {
        chat.read_with(app.cx, |chat, _| chat.known_session().map(str::to_owned))
    };
    assert_eq!(session(&original, &mut app).as_deref(), Some("original"));
    let of_the_fork = format!("{title} (fork)");
    assert_eq!(app.listed(), ["Other chat", title, &of_the_fork]);

    app.click_drawn("agent-forked-from-link");
    assert!(app.in_sight(&original));

    past_chat("original", title, root);
    app.close(original);
    app.bring_to_front(&fork);
    let again = app.new_by(|app| app.click_drawn("agent-forked-from-link"));
    app.until("its session", |app| {
        again.read_with(app.cx, |chat, _| {
            chat.session().session_id() == Some("original")
        })
    });
    let after = [tab(marked, false), tab(cut, true), tab("Other chat", false)];
    assert_eq!(app.tabs_of_chats(), after);
}

/// Move to Trash takes a worktree chat, its worktree and its conversation, and asks first only when
/// something would be lost. An open chat does it itself and closes. A past one is left to the chat
/// in front when that is of its project, else to a new chat there; with no worktree any more it
/// goes at once. A failure says why, and the conversation and its row stay.
#[gpui_kit::test]
fn a_worktree_chat_goes_to_the_trash_with_its_worktree(cx: &mut TestAppContext) {
    let [project, elsewhere] = [(); 2].map(|()| repository(&[("a.txt", "a\n")]));
    let fails = Arc::new(AtomicBool::new(false));
    let refused = fails.clone();
    let remover: Remover = Arc::new(move |conversation| {
        anyhow::ensure!(!refused.load(Ordering::Relaxed), "the disk said no");
        Ok(std::fs::remove_file(conversation)?)
    });
    let mut app = App::open(&project, settings(), cx);
    let list = app.chats_list();
    list.update(app.cx, |list, _| list.set_remover(remover));
    let listed = |title: &str, app: &mut App| app.listed().iter().any(|listed| listed == title);
    let opens = |project: &Project, app: &mut App| {
        let folder = project.root().to_path_buf();
        app.new_by(|app| {
            app.act(|ws, window, cx| ws.new_chat_in(Some(folder), window, cx));
        })
    };
    // A chat of `project` in a worktree, and what is to go with it.
    let starts = |title: &str, project: &Project, app: &mut App| {
        let chat = opens(project, app);
        let session = title.replace(' ', "-");
        app.talk_to(&session, &[replies("Done.")], &chat);
        app.with(&chat, |chat, _, cx| chat.start_in(Place::Worktree, cx));
        app.say(title, &chat);
        let worktree = app.worktree(&chat);
        assert!(worktree.exists());
        let conversation = past_chat(&session, title, &worktree);
        (chat, [worktree, conversation])
    };
    let trash = |title: &str, app: &mut App| app.choose_in_row_menu(RowActionKind::Trash, title);

    for removed_by_hand in [false, true] {
        let title = ["Open one", "Gone one"][usize::from(removed_by_hand)];
        let (chat, kept) = starts(title, &project, &mut app);
        if removed_by_hand {
            std::fs::remove_dir_all(&kept[0]).expect("its folder removed by hand");
        }
        let ended = chat.downgrade();
        drop(chat);
        trash(title, &mut app);
        app.until("all of it gone", |_| {
            ended.upgrade().is_none() && kept.iter().all(|kept| !kept.exists())
        });
        assert!(!listed(title, &mut app), "{title}");
    }

    let (past, [worktree, conversation]) = starts("Past one", &project, &mut app);
    app.close(past);
    let front = opens(&project, &mut app);
    app.talk_to("front", &[replies("Here.")], &front);
    app.say("In front", &front);
    app.until("the past chat", |app| listed("Past one", app));
    let live = app.live().len();
    fails.store(true, Ordering::Relaxed);
    trash("Past one", &mut app);
    app.until("why it stays", |app| {
        let said = common::said(&app.workspace, app.cx);
        said.iter().any(|said| said.contains("the disk said no"))
    });
    assert!(conversation.exists() && listed("Past one", &mut app));
    assert!(!worktree.exists() && app.card(&front).is_none());
    fails.store(false, Ordering::Relaxed);
    trash("Past one", &mut app);
    app.until("the conversation gone", |app| {
        !conversation.exists() && !listed("Past one", app)
    });
    assert_eq!(app.live().len(), live, "asked in the chat in front");

    let (past, kept) = starts("Elsewhere", &elsewhere, &mut app);
    app.close(past);
    app.bring_to_front(&front);
    app.until("the other project's chat", |app| listed("Elsewhere", app));
    trash("Elsewhere", &mut app);
    app.until("all of it gone", |app| {
        kept.iter().all(|kept| !kept.exists()) && !listed("Elsewhere", app)
    });
    assert_eq!(app.live().len(), live + 1, "asked in a new chat there");
}

/// A chat renamed in the list has its new name when it is opened, and when it comes back with ⇧⌘T.
/// Escape leaves the name as it was.
#[gpui_kit::test]
fn a_renamed_chat_keeps_its_name(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    past_chat("past", "First words", project.root());
    let mut app = App::open(&project, settings(), cx);
    app.shows(vec!["First words".to_owned()], App::listed);
    for (key, name) in [("escape", "First words"), ("enter", "Its own name")] {
        app.choose_in_row_menu(RowActionKind::Rename, "First words");
        keys("cmd-a", app.cx);
        typed("Its own name", app.cx);
        keys(key, app.cx);
        assert_eq!(app.listed(), [name], "{key}");
        let list = app.list();
        let renames = list.read_with(app.cx, |list, _| list.renaming_field().is_some());
        assert!(!renames, "{key}");
    }
    let chat = app.new_by(|app| app.choose_chat("Its own name"));
    let title = |chat: &Chat, app: &mut App| chat.read_with(app.cx, |chat, _| chat.title());
    assert_eq!(title(&chat, &mut app).as_deref(), Some("Its own name"));
    let chat = app.reopen(chat);
    assert_eq!(title(&chat, &mut app).as_deref(), Some("Its own name"));
}

/// A chat that waits for the person or ends its turn while nobody looks at it posts one
/// notification, which names the agent and the chat, and its tab is marked until it is answered or
/// seen. On screen nothing is posted, and with `off` nothing ever.
#[gpui_kit::test]
fn notifies_only_when_hidden(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, settings(), cx);
    let after = |gate: &str, mut turn: Vec<Step>| {
        turn.insert(0, Step::Wait(gate.into()));
        turn
    };
    let turns = [asks(), after("ask", asks()), after("end", replies("Done."))];
    let chat = app.new_chat("notify", &turns);
    let other = app.blank_chat();
    let opens = |gate: &str| fake::open_gate(&agent(&project, "notify"), gate).expect("the gate");
    let waits = |app: &mut App| app.until("the question", |app| app.waits(&chat));
    let ends = |app: &mut App| app.until("the turn's end", |app| !app.runs(&chat));
    let sends = |text: &str, app: &mut App| {
        app.bring_to_front(&chat);
        assert_eq!(app.mark(&chat), None);
        app.with(&chat, |chat, _, cx| chat.send(text, cx));
    };
    let of_the_chat = |titles: &[&str]| -> Vec<(String, String)> {
        let said = |title: &&str| (format!("Claude Code {title}"), "Run the tests".to_owned());
        titles.iter().map(said).collect()
    };

    sends("Run the tests", &mut app);
    waits(&mut app);
    assert_eq!(app.posted(), of_the_chat(&[]));
    app.bring_to_front(&other);
    app.allow(&chat);
    ends(&mut app);
    assert_eq!(app.posted(), of_the_chat(&["finished"]));
    assert_eq!(app.mark(&chat), Some(("●".to_owned(), Tone::Accent)));

    sends("Ask again", &mut app);
    app.bring_to_front(&other);
    opens("ask");
    waits(&mut app);
    assert_eq!(app.posted(), of_the_chat(&["finished", "needs you"]));
    assert_eq!(app.mark(&chat), Some(("!".to_owned(), Tone::Warning)));
    app.allow(&chat);
    ends(&mut app);
    let all = of_the_chat(&["finished", "needs you", "finished"]);
    assert_eq!(app.posted(), all);

    let off = json!("off");
    app.cx
        .update(|_, cx| write_user_setting("glint.agents.notifications", off, cx))
        .expect("the setting");
    sends("Once more", &mut app);
    app.bring_to_front(&other);
    opens("end");
    ends(&mut app);
    assert_eq!(app.answers(&chat), ["Done."]);
    assert_eq!(app.posted(), all);
}

/// With `always` a turn's end is posted for a chat on screen too. One that failed, or whose agent
/// ended, says why it stopped; one that the person stopped is no news.
#[gpui_kit::test]
fn how_a_turns_end_is_posted(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut always = settings();
    always["glint.agents.notifications"] = json!("always");
    let mut app = App::open(&project, always, cx);
    let held = vec![Step::Wait("stopped".into())];
    let chat = app.new_chat("ends", &[replies("Done."), fails(), held]);
    app.say("Tidy up", &chat);
    app.say("Once more", &chat);
    let said = |title: &str| (title.to_owned(), "Tidy up".to_owned());
    let so_far = [
        said("Claude Code finished"),
        said("Claude Code stopped: The model is overloaded."),
    ];
    assert_eq!(app.posted(), so_far);

    app.with(&chat, |chat, _, cx| chat.send("And again", cx));
    app.until("the turn", |app| app.runs(&chat));
    app.with(&chat, |chat, _, cx| chat.stop(cx));
    fake::open_gate(&agent(&project, "ends"), "stopped").expect("the gate");
    app.until("the turn's end", |app| !app.runs(&chat));
    assert_eq!(app.posted(), so_far);

    let killed = app.new_chat("killed", &[vec![Step::Shell("kill -9 $$".into())]]);
    app.with(&killed, |chat, _, cx| chat.send("Clean", cx));
    app.until("the agent's end", |app| app.posted().len() > so_far.len());
    let (title, chat) = app.posted().remove(so_far.len());
    assert!(
        title.starts_with("Claude Code stopped: Claude Code exited"),
        "{title}"
    );
    assert_eq!(
        (chat.as_str(), app.posted().len()),
        ("Clean", so_far.len() + 1)
    );
}

/// No row jumps, in Chats and in Work: opening a past chat, its agent's turn and closing it leave
/// every row where it is. Only the person's own message brings a chat to the top.
#[gpui_kit::test]
fn only_the_persons_message_moves_a_chat(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    for (id, hours) in [("first", 1), ("second", 2), ("third", 3)] {
        past_talk(id, &[id, "Done."], hours * 60 * MINUTE, project.root());
    }
    let mut app = App::open(&project, settings(), cx);
    app.act(|ws, window, cx| {
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.show_chats(window, cx);
    });
    let both = |app: &mut App| {
        let work = app.workspace.read_with(app.cx, |ws, cx| ws.work_chats(cx));
        let work: Vec<_> = work.into_iter().map(|row| row.title).collect();
        [app.listed(), work]
    };
    let order = |titles: [&str; 3]| [(); 2].map(|()| titles.map(str::to_owned).to_vec());
    let before = order(["first", "second", "third"]);
    app.shows(before.clone(), both);

    let chat = app.new_by(|app| app.choose_chat("third"));
    assert_eq!(both(&mut app), before, "opened");
    app.close(chat);
    assert_eq!(both(&mut app), before, "closed with nothing sent");

    let chat = app.new_by(|app| app.choose_chat("third"));
    app.talk_to("third", &[replies("Done.")], &chat);
    app.enters("Go on", "enter", &chat);
    let after = order(["third", "first", "second"]);
    assert_eq!(both(&mut app), after, "sent");
    app.until("the answer", |app| !app.runs(&chat));
    assert_eq!(both(&mut app), after, "answered");
}

/// A message sent while the agent works, with ⌘↵, is the person's too: its chat comes to the top.
/// The place is kept with the chat's tab, so that a restart moves no row.
#[gpui_kit::test]
fn a_chats_place_outlives_a_restart(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    let works = app.new_chat("works", &[vec![Step::Wait("never".into())]]);
    app.enters("Works", "enter", &works);
    let other = app.new_chat("other", &[replies("Done.")]);
    app.enters("Other", "enter", &other);
    app.until("the answer", |app| !app.runs(&other));
    assert_eq!(app.listed(), ["Other", "Works"]);

    app.bring_to_front(&works);
    app.enters("And this", "cmd-enter", &works);
    assert_eq!(
        app.listed(),
        ["Works", "Other"],
        "written in while it works"
    );

    let tab = app.tab(&other);
    let kept = app.act(|ws, _, cx| {
        let tabs = ws.items_of::<AgentItem>(cx);
        let tab = tabs.iter().find(|item| item.entity_id() == tab)?;
        tab.read(cx).serialize(cx)
    });
    let Some(SerializedItem::Tool {
        state: Some(state), ..
    }) = kept
    else {
        panic!("the tab is not kept with its state");
    };
    let back = app.blank_chat();
    app.with(&back, |chat, _, cx| chat.restore_state(&state, cx));
    let place = |chat: &Chat, app: &mut App| {
        let place = app
            .cx
            .update(|_, cx| chats_list::chats(cx).read(cx).place(chat));
        place.expect("its place")
    };
    let apart = place(&other, &mut app).duration_since(place(&back, &mut app));
    let apart = apart.expect("not later");
    assert!(apart < Duration::from_micros(2), "{apart:?}");
}

impl App<'_> {
    /// The parts of the list: each heading, with the titles under it.
    fn parts(&mut self) -> Vec<(Option<&'static str>, Vec<String>)> {
        let sections = self.list().update(self.cx, |list, cx| list.sections(cx));
        let parts = sections.into_iter().map(|section| {
            let titles = section.rows.into_iter().map(|row| row.title);
            (section.heading, titles.collect())
        });
        parts.collect()
    }

    /// Picks up the chat `title` and lets it go over `to`, at `share` of its height from its top.
    /// After how many rows the line stood that shows the chat's new place, if any did.
    #[track_caller]
    fn drags_chat(&mut self, title: &str, to: &'static str, share: f32) -> Option<usize> {
        let (none, left) = (Modifiers::none(), Some(MouseButton::Left));
        let from = self.chats_row_at(title);
        self.cx.simulate_mouse_move(from, None, none);
        self.cx.simulate_mouse_down(from, MouseButton::Left, none);
        for moved in [4., 8., 12.] {
            self.cx
                .simulate_mouse_move(from + point(px(moved), px(0.)), left, none);
        }
        assert!(self.cx.update(|_, cx| cx.has_active_drag()), "{title}");
        // The place for the first pinned chat is drawn once the drag began.
        common::frame(self.cx);
        let over = self.cx.debug_bounds(to).expect(to);
        let at = point(over.center().x, over.top() + over.size.height * share);
        self.cx.simulate_mouse_move(at, left, none);
        common::frame(self.cx);
        let line = self.cx.debug_bounds("agents-drop-line").map(|line| {
            let rows = (0..).map_while(|row| {
                let row = format!("agents-row-{row}");
                self.cx.debug_bounds(row.leak())
            });
            let rows: Vec<_> = rows.collect();
            let at = line.center().y;
            let beside = |edge| (at - edge).abs() <= px(1.);
            let edges = rows.iter().flat_map(|row| [row.top(), row.bottom()]);
            assert!(edges.into_iter().any(beside), "{at} {rows:?}");
            rows.iter().filter(|row| row.center().y < at).count()
        });
        self.cx.simulate_mouse_up(at, MouseButton::Left, none);
        common::frame(self.cx);
        line
    }
}

/// A chat is pinned from its row's menu or by dropping it on the Pinned part, stands where it was
/// dropped, and is unpinned by dropping it on the others. The part folds, and Glint keeps all of
/// it.
#[gpui_kit::test]
fn chats_are_pinned_and_dragged(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    for (id, hours) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
        past_talk(id, &[id, "Done."], hours * 60 * MINUTE, project.root());
    }
    let mut app = App::open(&project, settings(), cx);
    app.chats_list();
    let titles = |rows: &str| rows.chars().map(String::from).collect::<Vec<_>>();
    let parts = |pinned: &str, others: &str| {
        let parts = [("Pinned", pinned), ("Recents", others)];
        parts.map(|(heading, rows)| (Some(heading), titles(rows)))
    };
    app.shows(vec![(None, titles("abcd"))], App::parts);
    assert!(!app.draws("agents-pin-zone"), "nothing is dragged");

    // The first pinned chat is dropped on the place that shows while one is dragged. One pinned
    // from the menu goes to the end.
    assert_eq!(app.drags_chat("c", "agents-pin-zone", 0.5), None);
    assert_eq!(app.parts(), parts("c", "abd"));
    app.choose_in_row_menu(RowActionKind::Pin, "b");
    assert_eq!(app.parts(), parts("cb", "ad"));

    // Which chat is let go over what, at this share of its height; after how many rows the line
    // stands; the pinned chats and the others then.
    let drags = [
        // Between two pinned ones.
        ("d", "agents-row-0", 0.8, Some(1), "cdb", "a"),
        ("b", "agents-row-0", 0.2, Some(0), "bcd", "a"),
        // Its own place.
        ("c", "agents-row-0", 0.8, None, "bcd", "a"),
        // On the part's heading: to the top. Under the last row of the part: to its end.
        ("d", "agents-list-pinned", 0.5, Some(0), "dbc", "a"),
        ("d", "agents-row-2", 0.8, Some(3), "bcd", "a"),
        // Out of the part: among the others, by its time, wherever it is let go there.
        ("c", "agents-list-recents", 0.5, None, "bd", "ac"),
        ("c", "agents-row-2", 0.2, None, "bd", "ac"),
    ];
    for (title, over, share, line, pinned, others) in drags {
        let drag = format!("{title} over {over} at {share}");
        assert_eq!(app.drags_chat(title, over, share), line, "{drag}");
        assert_eq!(app.parts(), parts(pinned, others), "{drag}");
    }

    app.click_drawn("section-label-Pinned");
    assert_eq!(app.parts(), parts("", "ac"));
    let kept = common::isolate().join("data/pinned-chats.json");
    let kept = std::fs::read_to_string(kept).expect("the pins are kept");
    let kept: Value = serde_json::from_str(&kept).expect("JSON");
    let ids = kept["pinned"].as_array().expect("the pins").iter();
    let ids: Vec<_> = ids.map(|pin| pin["id"].clone()).collect();
    assert_eq!(
        (&kept["folded"], ids),
        (&json!(true), vec![json!("b"), json!("d")])
    );

    app.click_drawn("section-label-Pinned");
    for title in ["b", "d"] {
        app.choose_in_row_menu(RowActionKind::Unpin, title);
    }
    assert_eq!(app.parts(), [(None, titles("abcd"))]);
}
