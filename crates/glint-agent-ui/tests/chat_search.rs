//! Chats found by what they say: which chats a list's search covers, by what each agent lists and
//! answers, what the list says of those it could not search, and when the text Glint kept of a chat
//! goes. A bare search is asked here; the list it belongs to is tested in
//! `glint-app/tests/chats_tool.rs`.
//!
//! The stand-in agents are shell scripts, so the tests that ask one run on macOS and Linux.

#[cfg(unix)]
use std::cell::RefCell;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glint_agent::Agent;
#[cfg(unix)]
use glint_agent::acp::AcpAgent;
#[cfg(unix)]
use glint_agent::fake::{acp, codex as codex_server, received};
use glint_agent::history::SessionSummary;
use glint_agent::search::{Index, Part, Record};
use glint_agent_ui::agent::chat_search::{self, Listing, Scope, TextSearch, Transcripts};
use glint_l10n::Locale;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::TempDir;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use serde_json::json;

/// What the agent says in each of these chats, so all of them are found by "parser".
const REPLY: &str = "The parser reads it once.";

/// A moment, `minutes` before a fixed one.
fn at(minutes: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_766_924_400 - 60 * minutes)
}

/// A project, the folder where Glint keeps the text of its chats, and one list's search.
struct Project {
    folder: TempDir,
    search: Entity<TextSearch>,
}

impl Project {
    fn new(name: &str, cx: &mut TestAppContext) -> Self {
        Self::keeping(name, &[], cx)
    }

    /// A project of whose chats `kept` Glint kept the text in an earlier run.
    fn keeping(name: &str, kept: &[(Agent, &str)], cx: &mut TestAppContext) -> Self {
        let folder = TempDir::new(name).expect("a folder");
        for (agent, chat) in kept {
            let record = Record {
                agent: agent.as_str().to_string(),
                session: chat.to_string(),
                title: format!("Chat {chat}"),
                folder: folder.path().to_path_buf(),
                branch: None,
                modified: at(600),
                source: None,
                parts: vec![Part::agent(REPLY)],
            };
            Index::write(&folder.path().join("kept"), &record).expect("the kept text");
        }
        cx.update(|cx| chat_search::keep_text_in(Some(folder.path().join("kept")), cx));
        let search = cx.update(|cx| cx.new(TextSearch::new));
        Self { folder, search }
    }

    fn root(&self) -> PathBuf {
        self.folder.path().to_path_buf()
    }

    /// `agent`'s chat of the project that last changed `minutes` ago.
    fn chat(&self, agent: Agent, id: &str, minutes: u64) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: format!("Chat {id}"),
            modified: at(minutes),
            path: PathBuf::new(),
            agent,
            folder: self.root(),
            branch: None,
            profile: None,
            machine: None,
        }
    }

    /// Glint shows the chat, and keeps what it says.
    fn show(&self, chat: &SessionSummary, cx: &mut TestAppContext) {
        let said = vec![Part::person("A question"), Part::agent(REPLY)];
        cx.update(|cx| chat_search::keep_shown(chat, said, cx));
        cx.run_until_parked();
    }

    /// Glint has the text of `agent`'s chat, in memory and on disk.
    fn keeps(&self, agent: Agent, id: &str, cx: &mut TestAppContext) -> bool {
        let kept = cx.read(|cx| chat_search::kept(agent, id, cx)).is_some();
        let file = self.root().join("kept").join(agent.as_str());
        assert_eq!(file.join(format!("{id}.json")).exists(), kept, "{id}");
        kept
    }

    /// What `agent` listed of the project: all it was asked for, though it may have more.
    fn listing(&self, agent: Agent, chats: &[&SessionSummary]) -> Listing {
        Listing {
            project: self.root(),
            agent,
            chats: chats.iter().map(|chat| (*chat).clone()).collect(),
            cut: false,
            complete: false,
            acp: None,
            folders: vec![self.root()],
        }
    }

    /// Clears the list's field, then searches the chats of `scope` for `query` to the end. The
    /// chats found by their text, in order.
    fn find(&self, query: &str, scope: &Scope, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            self.search.update(cx, |search, cx| {
                search.set_query("", cx);
                search.set_scope(scope.clone(), cx);
                search.set_query(query, cx);
            })
        });
        self.found(cx)
    }

    /// The chats found by their text once there is nothing left to list, read or search.
    fn found(&self, cx: &mut TestAppContext) -> Vec<String> {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if !cx.read(|cx| self.search.read(cx).is_searching()) {
                break;
            }
            assert!(started.elapsed() < HANG_GUARD, "the search does not end");
            std::thread::yield_now();
        }
        cx.read(|cx| ids(self.search.read(cx)))
    }

    /// What the list says after its rows.
    fn notes(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| self.search.read(cx).notes(Locale::En))
    }
}

fn ids(search: &TextSearch) -> Vec<String> {
    let found = search.found().iter();
    found.map(|found| found.summary.id.clone()).collect()
}

/// A list of `listing`'s chats alone, with `codex` to ask.
fn listed(listing: Listing, codex: &str) -> Scope {
    Scope {
        transcripts: None,
        listed: vec![listing],
        codex: codex.to_string(),
    }
}

/// A list of the transcripts in `folder` alone.
fn transcripts(folder: &Path) -> Scope {
    Scope {
        transcripts: Some(Transcripts::Folder(folder.to_path_buf())),
        listed: Vec::new(),
        codex: String::new(),
    }
}

/// Claude Code's transcript of the chat `id` in `folder`, last changed `minutes` ago.
fn transcript(folder: &Path, id: &str, minutes: u64) -> PathBuf {
    std::fs::create_dir_all(folder).expect("the transcripts' folder");
    let path = folder.join(format!("{id}.jsonl"));
    let asked = json!({ "type": "user", "sessionId": id, "uuid": "u-1",
        "message": { "role": "user", "content": "A question" } });
    let said = json!({ "type": "assistant", "sessionId": id, "uuid": "u-2",
        "message": { "id": "m-1", "role": "assistant",
            "content": [{ "type": "text", "text": REPLY }] } });
    std::fs::write(&path, format!("{asked}\n{said}\n")).expect("the transcript");
    let file = std::fs::File::options().write(true).open(&path);
    file.and_then(|file| file.set_modified(at(minutes)))
        .expect("its time");
    path
}

/// A stand-in Codex in `dir` that lists the threads of the first page, then those of the second
/// (`None`: it fails there), and can read the threads `reads`.
#[cfg(unix)]
fn codex(
    dir: PathBuf,
    first: &[&SessionSummary],
    second: Option<&[&SessionSummary]>,
    reads: &[&str],
) -> String {
    let page = |threads: &[&SessionSummary], next: Option<&str>| {
        let threads = threads.iter().map(|thread| {
            let updated = thread.modified.duration_since(SystemTime::UNIX_EPOCH);
            json!({ "id": thread.id, "name": thread.title, "preview": "",
                "updatedAt": updated.expect("a time").as_secs() })
        });
        json!({ "data": threads.collect::<Vec<_>>(), "nextCursor": next }).to_string()
    };
    let broken = r#"null,"error":{"code":-32000,"message":"broken"}"#;
    // The first answer a request matches is given: the second page before the first.
    let mut answers = vec![
        (
            r#"thread/list"*"cursor":"c2"#.to_string(),
            second.map_or(broken.into(), |threads| page(threads, None)),
        ),
        ("thread/list".into(), page(first, Some("c2"))),
    ];
    for id in reads {
        let items = json!([
            { "type": "userMessage", "id": "u1",
                "content": [{ "type": "text", "text": "A question" }] },
            { "type": "agentMessage", "id": "m1", "text": REPLY },
        ]);
        let turn = json!({ "id": "turn-1", "status": "completed", "items": items });
        answers.push((
            format!(r#"thread/read"*"threadId":"{id}"#),
            json!({ "thread": { "id": id, "turns": [turn] } }).to_string(),
        ));
    }
    let answers: Vec<_> = answers
        .iter()
        .map(|(asked, said)| (&**asked, &**said))
        .collect();
    let program = codex_server::responder(&dir, &answers).expect("the stand-in Codex");
    program.display().to_string()
}

/// A stand-in Cursor in `dir` that lists the chats of the first page, then those of the second
/// (`None`: it fails there).
#[cfg(unix)]
fn cursor(dir: &Path, first: &[&SessionSummary], second: Option<&[&SessionSummary]>) -> AcpAgent {
    let page = |chats: &[&SessionSummary], next: Option<&str>| {
        let chats = chats.iter().map(|chat| {
            json!({ "sessionId": chat.id, "cwd": chat.folder, "title": chat.title,
                "updatedAt": "2026-11-01T10:00:00Z" })
        });
        json!({ "sessions": chats.collect::<Vec<_>>(), "nextCursor": next }).to_string()
    };
    let broken = r#"{"error":{"code":-32000,"message":"broken"}}"#;
    let second = second.map_or(broken.into(), |chats| page(chats, None));
    let answers: [(&str, &[&str], &str); 2] = [
        (r#"session/list"*"cursor":"c2"#, &[], &second),
        ("session/list", &[], &page(first, Some("c2"))),
    ];
    let program = acp::responder(dir, acp::INITIALIZED, &answers).expect("the stand-in Cursor");
    AcpAgent::cursor(&program.display().to_string())
}

/// A query of one character looks at titles only, and so does every query with
/// `glint.agent.searchChatText` off: nothing is read or kept, and what was kept is deleted.
#[gpui_kit::test]
fn one_character_or_the_setting_off_searches_titles_only(cx: &mut TestAppContext) {
    let project = Project::new("search-titles-only", cx);
    let folder = project.root().join("transcripts");
    transcript(&folder, "c-1", 60);
    let scope = transcripts(&folder);
    let nothing = |query: &str, cx: &mut TestAppContext| {
        assert!(project.find(query, &scope, cx).is_empty(), "{query}");
        assert!(project.notes(cx).is_empty(), "{query}");
    };
    nothing("p", cx);
    assert!(!project.keeps(Agent::Claude, "c-1", cx));
    assert_eq!(project.find("parser", &scope, cx), ["c-1"]);
    assert!(project.keeps(Agent::Claude, "c-1", cx));
    nothing("p", cx);

    cx.update(|cx| chat_search::set_enabled(false, cx));
    cx.run_until_parked();
    nothing("reads", cx);
    assert!(!project.keeps(Agent::Claude, "c-1", cx));
    assert!(!project.root().join("kept").exists());
    cx.update(|cx| chat_search::set_enabled(true, cx));
    assert_eq!(project.find("parser", &scope, cx), ["c-1"]);
}

/// Every thread Codex has of the project is listed again for the search, page after page, and
/// read, not only the newest that the list holds. The list says which threads it could not
/// search, so "nothing found" is never said of a chat nobody looked in.
#[cfg(unix)]
#[gpui_kit::test]
fn a_search_covers_what_codex_can_list_and_read(cx: &mut TestAppContext) {
    let could_not_read = "1 Codex chat could not be read: it is not searched";
    let could_not_list = "Codex could not list its older chats: they are not searched";
    for (n, (reads, lists_older, cut, found, notes)) in [
        (
            &["t-new"][..],
            true,
            true,
            &["t-new"][..],
            &[could_not_read][..],
        ),
        (&["t-new"], false, true, &["t-new"], &[could_not_list]),
        // The list holds every thread there is.
        (&["t-new"], false, false, &["t-new"], &[]),
        (&["t-new", "t-old"], true, true, &["t-new", "t-old"], &[]),
    ]
    .into_iter()
    .enumerate()
    {
        let project = Project::new(&format!("search-codex-{n}"), cx);
        let new = project.chat(Agent::Codex, "t-new", 10);
        let old = project.chat(Agent::Codex, "t-old", 600);
        let older = [&old];
        let older = lists_older.then_some(&older[..]);
        let codex = codex(project.root().join("codex"), &[&new], older, reads);
        let listing = Listing {
            cut,
            ..project.listing(Agent::Codex, &[&new])
        };
        assert_eq!(
            project.find("parser", &listed(listing, &codex), cx),
            found,
            "{n}"
        );
        assert_eq!(project.notes(cx), notes, "{n}");
        let of_the_project = cx.read(|cx| {
            let search = project.search.read(cx);
            let mut found = search.found().iter();
            found.all(|found| found.project.as_ref() == Some(&project.root()))
        });
        assert!(of_the_project, "{n}");
    }
}

/// Where an ACP agent's listing was cut, its older chats are searched too, by the text Glint
/// kept of them. Kept text goes only once a listing names every chat the agent has of the
/// project and not this one: then the chat was deleted in the agent's own app.
#[gpui_kit::test]
fn what_an_acp_listing_means_for_kept_chats(cx: &mut TestAppContext) {
    // The text of the oldest one is from an earlier run.
    let project = Project::keeping("search-acp-listing", &[(Agent::Cursor, "old")], cx);
    let named = project.chat(Agent::Cursor, "named", 60);
    let old = project.chat(Agent::Cursor, "old", 600);
    // The listing may be older than this one.
    let later = project.chat(Agent::Cursor, "later", 10);
    let elsewhere = SessionSummary {
        folder: project.root().join("elsewhere"),
        ..project.chat(Agent::Cursor, "elsewhere", 900)
    };
    for chat in [&named, &later, &elsewhere] {
        project.show(chat, cx);
    }
    for (what, chats, cut, complete, found, keeps_old) in [
        (
            "cut",
            &[&named][..],
            true,
            false,
            &["named", "old"][..],
            true,
        ),
        ("maybe not all", &[&named], false, false, &["named"], true),
        ("signed out", &[], false, true, &[], true),
        ("all it has", &[&named], false, true, &["named"], false),
    ] {
        let listing = Listing {
            cut,
            complete,
            ..project.listing(Agent::Cursor, chats)
        };
        let ids = project.find("parser", &listed(listing, ""), cx);
        assert_eq!(ids, found, "{what}");
        let kept =
            ["named", "later", "elsewhere", "old"].map(|id| project.keeps(Agent::Cursor, id, cx));
        assert_eq!(kept, [true, true, true, keeps_old], "{what}");
    }
    project.show(&old, cx);
    assert!(project.keeps(Agent::Cursor, "old", cx), "shown again");
}

/// Where an ACP agent's listing was cut, the search asks the agent for every chat it has of the
/// project, page after page: one that was deleted in Cursor is found no more, and its kept text
/// goes. While Cursor cannot list them all, nothing goes.
#[cfg(unix)]
#[gpui_kit::test]
fn a_cut_acp_listing_is_listed_whole_for_the_search(cx: &mut TestAppContext) {
    let project = Project::new("search-acp-every", cx);
    let new = project.chat(Agent::Cursor, "cu-new", 10);
    let old = project.chat(Agent::Cursor, "cu-old", 600);
    let deleted = project.chat(Agent::Cursor, "cu-deleted", 700);
    project.show(&old, cx);
    project.show(&deleted, cx);
    for (second, found) in [
        (None, &["cu-old", "cu-deleted"][..]),
        (Some(&[&old][..]), &["cu-old"]),
    ] {
        let dir = project.root().join(format!("cursor-{}", found.len()));
        let listing = Listing {
            cut: true,
            acp: Some(cursor(&dir, &[&new], second)),
            ..project.listing(Agent::Cursor, &[&new])
        };
        assert_eq!(project.find("parser", &listed(listing, ""), cx), found);
        assert!(project.keeps(Agent::Cursor, "cu-old", cx), "{found:?}");
        let keeps_deleted = project.keeps(Agent::Cursor, "cu-deleted", cx);
        assert_eq!(keeps_deleted, second.is_none(), "{found:?}");
    }
}

/// An older chat past an ACP agent's cut listing is found in the search's first pass, in its
/// place among the other agents' chats, and stays found while the list lists its chats again (a
/// chat ended a turn): rows only ever join the end. The agent is asked for all its chats once a
/// search. The order of the background work changes with each seed.
#[cfg(unix)]
#[gpui_kit::test(iterations = 8)]
fn an_older_acp_chat_stays_found_while_the_list_lists_again(cx: &mut TestAppContext) {
    let project = Project::new("search-acp-steady", cx);
    let day = 24 * 60;
    let old = project.chat(Agent::Cursor, "cu-old", 2 * day);
    project.show(&old, cx);
    let folder = project.root().join("transcripts");
    transcript(&folder, "c-old", 3 * day);
    let new = |minutes| project.chat(Agent::Cursor, "cu-new", minutes);
    let dir = project.root().join("cursor");
    let every = cursor(&dir, &[&new(day)], Some(&[&old]));
    let scope = |minutes: u64| Scope {
        listed: vec![Listing {
            cut: true,
            acp: Some(every.clone()),
            ..project.listing(Agent::Cursor, &[&new(minutes)])
        }],
        ..transcripts(&folder)
    };
    let started = || {
        let lines = received(&dir);
        let starts = lines.iter().filter(|line| line.contains("\"initialize\""));
        starts.count()
    };
    // Every list of found chats the search shows, in turn.
    let shown: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let keep = shown.clone();
    let _watch = cx.update(|cx| {
        cx.observe(&project.search, move |search, cx| {
            keep.borrow_mut().push(ids(search.read(cx)))
        })
    });

    let found = ["cu-old", "c-old"];
    assert_eq!(project.find("parser", &scope(day), cx), found);
    let again = scope(day - 1);
    cx.update(|cx| {
        project
            .search
            .update(cx, |search, cx| search.set_scope(again, cx))
    });
    assert_eq!(project.found(cx), found);
    for pair in shown.borrow().windows(2) {
        assert!(pair[1].starts_with(&pair[0]), "rows moved: {pair:?}");
    }
    assert_eq!(started(), 1, "once a search");
    // Another project comes into the list: the agent was not asked for its chats yet.
    let mut both = scope(day - 1);
    both.listed.push(Listing {
        project: project.root().join("another"),
        ..both.listed[0].clone()
    });
    cx.update(|cx| {
        project
            .search
            .update(cx, |search, cx| search.set_scope(both, cx))
    });
    assert_eq!(project.found(cx), found);
    assert_eq!(started(), 3, "both projects' chats");
    assert_eq!(project.find("parser", &scope(day - 1), cx), found);
    assert_eq!(started(), 4, "a new search asks again");
}

/// The text of a thread that was archived in Codex's own app goes once Codex listed every thread
/// of the project without it, though the list's own older answer still names the thread and
/// Codex could still read it. While Codex cannot list them all, or is not there, nothing goes.
/// Unarchived, the thread is read and found again.
#[cfg(unix)]
#[gpui_kit::test]
fn kept_text_goes_with_a_thread_codex_no_longer_lists(cx: &mut TestAppContext) {
    // Text of an earlier run, which is read in only after the first listing came.
    let project = Project::keeping("search-codex-archived", &[(Agent::Codex, "t-archived")], cx);
    let new = project.chat(Agent::Codex, "t-new", 10);
    let archived = project.chat(Agent::Codex, "t-archived", 600);
    let (new, archived) = (&new, &archived);
    let both = &["t-new", "t-archived"];
    let root = project.root();
    let reads = codex(root.join("reads"), &[new], Some(&[]), both);
    let cannot_read = codex(root.join("cannot-read"), &[new], Some(&[]), &["t-new"]);
    let unarchived = codex(root.join("unarchived"), &[new], Some(&[archived]), both);
    let short = codex(root.join("short"), &[new], None, both);
    let not_there = "/nonexistent/codex".to_string();
    for (step, codex, list, keeps) in [
        ("an earlier run's text", &reads, &[new][..], false),
        ("unarchived", &unarchived, &[new], true),
        ("only the first page", &short, &[new], true),
        ("no Codex", &not_there, &[new], true),
        ("archived", &reads, &[new, archived], false),
        ("searched again", &reads, &[new, archived], false),
        ("not to be read", &cannot_read, &[new, archived], false),
        ("unarchived again", &unarchived, &[new], true),
    ] {
        let scope = listed(project.listing(Agent::Codex, list), codex);
        let found = project.find("parser", &scope, cx);
        assert_eq!(found[0], "t-new", "{step}");
        assert_eq!(
            project.keeps(Agent::Codex, "t-archived", cx),
            keeps,
            "{step}"
        );
        // Kept, it is searched once Codex names it again.
        let searched = std::ptr::eq(codex, &unarchived);
        assert_eq!(found.len(), 1 + usize::from(searched), "{step}: {found:?}");
        assert!(project.notes(cx).is_empty(), "{step}");
    }
}

/// A chat Glint shows right after its text was to go (it went to the Trash, its agent's listing
/// left it out) keeps what it showed, though forgetting it still waited for other work.
#[gpui_kit::test]
fn a_chat_shown_right_after_it_went_keeps_its_text(cx: &mut TestAppContext) {
    let project = Project::new("search-shown-after-going", cx);
    let chat = |id: &str| project.chat(Agent::Cursor, id, 10);
    let said = || vec![Part::agent(REPLY)];
    project.show(&chat("first"), cx);
    cx.update(|cx| {
        // Keeping another chat's text runs first; what follows waits for it.
        chat_search::keep_shown(&chat("other"), said(), cx);
        chat_search::forget(Agent::Cursor, "shown", cx);
        chat_search::keep_shown(&chat("shown"), said(), cx);
        chat_search::keep_shown(&chat("beside"), said(), cx);
    });
    cx.run_until_parked();
    for id in ["other", "shown", "beside"] {
        assert!(project.keeps(Agent::Cursor, id, cx), "{id}");
    }
}

/// A chat sent to the Trash and put back from it, the same file as it was, is read and found by
/// its text again, not only by its title.
#[gpui_kit::test]
fn a_chat_put_back_from_the_trash_is_found_by_its_text_again(cx: &mut TestAppContext) {
    let project = Project::new("search-put-back", cx);
    let folder = project.root().join("transcripts");
    let path = transcript(&folder, "c-1", 10);
    let trash = project.root().join("c-1.jsonl");
    let scope = transcripts(&folder);
    assert_eq!(project.find("parser", &scope, cx), ["c-1"]);
    std::fs::rename(&path, &trash).expect("to the Trash");
    cx.update(|cx| chat_search::forget(Agent::Claude, "c-1", cx));
    assert!(project.find("parser", &scope, cx).is_empty());
    std::fs::rename(&trash, &path).expect("put back");
    assert_eq!(project.find("parser", &scope, cx), ["c-1"]);
}
