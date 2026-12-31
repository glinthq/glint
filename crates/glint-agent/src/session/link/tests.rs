//! A chat on a paired PC whose link breaks, whose Glint closes, whose machine refuses it. The
//! link's helper is played by the scripted stand-in agent: it says [`LinkNote`]s between the
//! agent's lines, as the real one does (`glint_link::cli`, whose own tests hold it to that).

use std::path::Path;

use glint_platform::Platform;
use glint_platform::remote::{Carrier, LINK_ENDS, LINK_RESUME_AT, Machine, Shell};

use super::*;
use crate::fake::{self, Step, codex as server};
use crate::queue::FollowUp;
use crate::remote_chat;
use crate::test_chat::{Chat, Folder};

/// The machine at the other end of the stand-in helper in `dir`. The helper writes down each
/// session it is started for (its name, whether it only takes it up, from where, and whether it
/// ends with Glint) and each that is ended, then plays the script last written there.
fn pc(dir: &Path) -> Remote {
    use std::os::unix::fs::PermissionsExt as _;
    let helper = dir.join("helper");
    let script = format!(
        "#!/bin/sh\n\
         case \" $* \" in\n\
         *' endsession '*) for id; do :; done; echo \"$id\" >> '{dir}/ended'; exit 0 ;;\n\
         *' auth status '*) exit 1 ;;\n\
         esac\n\
         id=; last=\n\
         for arg; do [ \"$last\" = --session ] && [ -z \"$id\" ] && id=$arg; last=$arg; done\n\
         echo \"$id ${{{LINK_RESUME_AT}:-new}} ${{{LINK_ENDS}:-stays}}\" >> '{dir}/begun'\n\
         exec '{dir}/fake-claude' \"$@\"\n",
        dir = dir.display(),
    );
    // Beside it and then in its place, as the stand-in agent's own script: Linux refuses to write
    // to a file that a chat closed a moment ago is just starting ("text file busy").
    let staged = dir.join("helper.new");
    std::fs::write(&staged, script).expect("the helper");
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).expect("it runs");
    std::fs::rename(&staged, &helper).expect("the helper's place");
    Remote {
        machine: Machine {
            ssh: helper,
            target: "a1".into(),
            platform: Platform::Windows,
            shell: Shell::Posix,
            carrier: Carrier::Link {
                state: dir.to_path_buf(),
                addresses: Vec::new(),
            },
        },
        id: "pc".into(),
        name: "Home PC".into(),
        cwd: String::new(),
        folder: r"C:\work\glint".into(),
        claude: String::new(),
        codex: String::new(),
        session: None,
        max: 4,
        chat: false,
    }
}

fn there() -> There {
    There {
        machine: "pc".into(),
        name: "Home PC".into(),
        project: r"C:\work\glint".into(),
        worktree: r"C:\work\glint\.glint\worktrees\fix".into(),
        cwd: r"C:\work\glint\.glint\worktrees\fix".into(),
        branch: "glint/fix".into(),
        base: "main".into(),
        start: "4496b66".into(),
        over: None,
    }
}

/// What was written down in `dir` of the sessions `what` (`begun`, `ended`).
fn sessions(chat: &Chat, what: &str) -> Vec<String> {
    let text = std::fs::read_to_string(chat.dir.join(what)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// A chat with `agent` on the PC, which does `steps`.
fn chat(agent: Agent, name: &str, steps: &[Step]) -> Chat {
    let dir = Folder::new(name);
    fake::write(&dir, steps).expect("the script");
    let mut session = Session::with_agent(agent, &dir, "not used here");
    let record = Record::new(&dir.join("chats"));
    assert!(session.work_there(pc(&dir), there(), record));
    Chat::of(session, dir)
}

/// Glint closes, and is opened again with the PC doing `steps`.
fn reopened(mut chat: Chat, steps: &[Step]) -> Chat {
    chat.keep_now(Instant::now());
    fake::write(&chat.dir, steps).expect("the script");
    let remote = pc(&chat.dir);
    let (session, dir) = chat.apart();
    drop(session);
    let (record, _) = remote_chat::list(&dir.join("chats")).remove(0);
    let kept = record.load().expect("the record");
    let note = "Taken up on Home PC.";
    Chat::of(
        Session::reopen(kept, Some(remote), None, note, Instant::now()),
        dir,
    )
}

fn note(note: LinkNote) -> Step {
    Step::Say(note.to_string())
}

fn says(text: &str) -> Step {
    let said = serde_json::json!({"type": "assistant", "uuid": format!("u-{text}"),
        "message": {"id": format!("m-{text}"), "content": [{"type": "text", "text": text}]}});
    Step::Say(said.to_string())
}

fn result() -> Step {
    Step::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into())
}

fn wait(gate: &str) -> Step {
    Step::Wait(gate.into())
}

fn hears(text: &str) -> Step {
    Step::ReadFor(format!(r#""content":"{text}""#))
}

/// The machine is there: the agent is started, given what was written, and knows its session.
fn starts() -> Vec<Step> {
    vec![
        note(LinkNote::On),
        note(LinkNote::Took(0)),
        Step::ReadFor(r#""subtype":"initialize""#.into()),
        fake::initialized(),
    ]
}

/// How often the agent read `text`.
fn times(chat: &Chat, text: &str) -> usize {
    let read = fake::received(&chat.dir);
    read.iter().filter(|line| line.contains(text)).count()
}

fn opened(chat: &Chat, gate: &str) {
    fake::open_gate(&chat.dir, gate).expect("the gate");
}

#[test]
fn nothing_goes_before_the_machine_is_reached() {
    let mut steps = vec![wait("pc")];
    steps.extend(starts());
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("hello"),
        result(),
        note(LinkNote::At(120)),
    ]);
    let mut chat = chat(Agent::Claude, "link-first", &steps);
    chat.say("hi");
    chat.until("the helper", |chat| !sessions(chat, "begun").is_empty());
    chat.pump(Instant::now());
    assert_eq!(fake::received(&chat.dir), Vec::<String>::new());
    assert!(chat.holds_a_place());
    opened(&chat, "pc");
    chat.until("the reply", |chat| !chat.thread().is_running());
    assert_eq!(chat.told(), ["hi", "· hello", "end"]);
    let begun = sessions(&chat, "begun");
    assert!(begun[0].starts_with("chat-") && begun[0].ends_with(" new stays"));
    // The agent works in the worktree there.
    assert!(fake::args(&chat.dir).contains(&there().cwd));
}

/// The machine does not answer when the message is sent: the message is in the queue, where the
/// person can change it, and goes once when the machine is back.
#[test]
fn a_message_waits_for_the_machine_and_goes_once() {
    let mut steps = vec![note(LinkNote::Away), wait("back")];
    steps.extend(starts());
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("hello"),
        result(),
        note(LinkNote::At(120)),
        Step::Read,
        result(),
    ]);
    let mut chat = chat(Agent::Claude, "link-away-first", &steps);
    chat.say("hi");
    chat.until("no answer", |chat| chat.machine_away().is_some());
    assert_eq!(chat.told(), Vec::<String>::new());
    assert_eq!(chat.queued().len(), 1);
    assert!(!chat.thread().is_running());
    // The second one waits behind it.
    chat.say("and this");
    assert_eq!(chat.queued().len(), 2);
    opened(&chat, "back");
    chat.until("both", |chat| times(chat, "and this") > 0);
    chat.until("their end", |chat| !chat.thread().is_running());
    assert!(chat.machine_away().is_none() && chat.queued().is_empty());
    assert_eq!(times(&chat, r#""content":"hi""#), 1);
    assert_eq!(sessions(&chat, "begun").len(), 1);
    assert_eq!(chat.told()[..3], ["hi", "· hello", "end"]);
}

/// The link breaks in a turn: the chat goes on from where it was, and what was written meanwhile
/// goes once it is back.
#[test]
fn a_turn_goes_on_through_a_lost_link() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("one"),
        note(LinkNote::At(80)),
        note(LinkNote::Away),
        wait("back"),
        note(LinkNote::On),
        note(LinkNote::Took(200)),
        says("two"),
        result(),
        note(LinkNote::At(160)),
        hears("then this"),
        says("three"),
        result(),
    ]);
    let mut chat = chat(Agent::Claude, "link-away-turn", &steps);
    chat.say("hi");
    chat.until("no answer", |chat| chat.machine_away().is_some());
    assert_eq!(chat.told(), ["hi", "· one"]);
    assert!(chat.thread().is_running());
    chat.follow_up("then this", &[], FollowUp::Steer, Instant::now());
    assert_eq!(chat.queued().len(), 1);
    assert!(!chat.give_place_back());
    opened(&chat, "back");
    chat.until("the second reply", |chat| chat.told().len() == 7);
    let all = ["hi", "· one", "· two", "end", "then this", "· three", "end"];
    assert_eq!(chat.told(), all);
    assert_eq!(times(&chat, "then this"), 1);
}

/// A machine that will not have the chat: the message is back, the reason is said, and sending
/// again is the person's to decide.
#[test]
fn a_refused_start_gives_the_message_back() {
    let words = "Home PC runs 4 of 4 agents.";
    let steps = [Step::Warn(words.into()), Step::Fail(255)];
    let mut chat = chat(Agent::Claude, "link-refused", &steps);
    chat.say("hi");
    chat.until("the refusal", |chat| !chat.queued().is_empty());
    assert_eq!(chat.told(), [format!("! {words}")]);
    assert_eq!(chat.queued().len(), 1);
    assert!(chat.take_due().is_none() && !chat.holds_a_place());

    let mut steps = starts();
    steps.extend([hears("hi"), says("hello"), result()]);
    fake::write(&chat.dir, &steps).expect("the script");
    let waits = chat.queued()[0].id;
    assert!(chat.send_queued_now(waits));
    chat.until("the reply", |chat| chat.told().len() == 4);
    let begun = sessions(&chat, "begun");
    assert_ne!(begun[0], begun[1], "a session of its own each time");
}

/// The PC was restarted while the link was down: its session is gone, and the chat says so.
#[test]
fn a_session_that_is_gone_is_said() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        note(LinkNote::Took(1_000_000)),
        says("one"),
        note(LinkNote::At(80)),
        note(LinkNote::Away),
        note(LinkNote::Gone),
        Step::Warn("Home PC has no session chat-1.".into()),
        Step::Fail(255),
    ]);
    let mut chat = chat(Agent::Claude, "link-gone", &steps);
    chat.say("hi");
    chat.until("its end", |chat| !chat.thread().is_running());
    let why = "Claude Code's session on Home PC ended while the connection was down.";
    let told = chat.told();
    assert_eq!(told[..2], ["hi", "· one"]);
    assert!(told[2..].concat().contains(why), "{told:?}");
    // The agent had the message: it does not go again.
    assert!(chat.queued().is_empty());
    assert!(chat.machine_away().is_none() && !chat.holds_a_place());
}

/// Glint closes in a turn, and Claude Code goes on: what it did meanwhile is there once, after a
/// line that says so.
#[test]
fn a_turn_is_taken_up_where_the_chat_was() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("one"),
        note(LinkNote::Took(1_000_000)),
        note(LinkNote::At(100)),
        wait("kept"),
        // Said, but not kept: the next Glint hears it again.
        says("two"),
        wait("never"),
    ]);
    let mut first = chat(Agent::Claude, "link-reopen", &steps);
    first.say("hi");
    first.until("the reply", |chat| {
        chat.link.as_ref().is_some_and(|link| link.at == 100)
    });
    first.keep_now(Instant::now());
    opened(&first, "kept");
    first.until("the next", |chat| chat.told().len() == 3);
    let steps = [
        note(LinkNote::On),
        note(LinkNote::Took(1_000_000)),
        says("two"),
        says("three"),
        result(),
        note(LinkNote::At(300)),
    ];
    let mut chat = reopened(first, &steps);
    assert_eq!(chat.told(), ["hi", "· one"]);
    assert!(chat.thread().is_running());
    chat.until("the end", |chat| !chat.thread().is_running());
    let note = "! Taken up on Home PC.";
    assert_eq!(
        chat.told(),
        ["hi", "· one", note, "· two", "· three", "end"]
    );
    let begun = sessions(&chat, "begun");
    let id = begun[0].strip_suffix(" new stays").expect("the first");
    assert_eq!(begun[1], format!("{id} 100 stays"));
    assert_eq!(sessions(&chat, "ended"), Vec::<String>::new());
    assert_eq!(chat.session_id(), Some("s-1"));
}

/// The machine refused to take the chat up, and the next message starts the agent anew: nothing
/// went on there without Glint, and the chat does not say so.
#[test]
fn a_new_start_is_not_taken_up() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        note(LinkNote::Took(1_000_000)),
        says("one"),
        note(LinkNote::At(100)),
        wait("never"),
    ]);
    let mut first = chat(Agent::Claude, "link-anew", &steps);
    first.say("hi");
    first.until("the reply", |chat| chat.told().len() == 2);
    let mut chat = reopened(first, &[Step::Warn("No.".into()), Step::Fail(255)]);
    chat.until("the refusal", |chat| !chat.thread().is_running());
    let mut steps = starts();
    steps.extend([hears("more"), says("again"), result()]);
    fake::write(&chat.dir, &steps).expect("the script");
    chat.turn("more");
    let told = chat.told();
    assert!(told.contains(&"· again".to_owned()), "{told:?}");
    let note = "! Taken up on Home PC.".to_owned();
    assert!(!told.contains(&note), "{told:?}");
}

/// Its worktree went while its agent was at work: nothing is taken up in it after a restart.
#[test]
fn a_chat_whose_worktree_is_over_is_not_taken_up() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        note(LinkNote::Took(1_000_000)),
        says("one"),
        note(LinkNote::At(100)),
        wait("never"),
    ]);
    let mut first = chat(Agent::Claude, "link-over", &steps);
    first.say("hi");
    first.until("the reply", |chat| chat.told().len() == 2);
    first.worktree_there_is(Over::Gone);
    let chat = reopened(first, &starts());
    assert_eq!(chat.there().and_then(|there| there.over), Some(Over::Gone));
    assert!(!chat.holds_a_place());
    assert!(!chat.thread().is_running(), "{:?}", chat.told());

    // The end alone is kept too, with nothing said since the chat was opened.
    let mut chat = reopened(chat, &starts());
    chat.worktree_there_is(Over::Removed);
    let chat = reopened(chat, &starts());
    assert_eq!(
        chat.there().and_then(|there| there.over),
        Some(Over::Removed)
    );
}

/// Glint closed before the machine had the message: it goes from where the machine stopped.
#[test]
fn what_the_machine_missed_goes_when_it_is_taken_up() {
    let mut steps = starts();
    steps.extend([hears("hi"), wait("never")]);
    let mut first = chat(Agent::Claude, "link-missed", &steps);
    first.say("hi");
    first.until("the message", |chat| times(chat, r#""content":"hi""#) == 1);
    let initialize = fake::received(&first.dir)[0].len() as u64 + 1;
    let steps = [
        note(LinkNote::On),
        note(LinkNote::Took(initialize)),
        Step::Read,
        says("hello"),
        result(),
    ];
    let mut chat = reopened(first, &steps);
    chat.until("the end", |chat| !chat.thread().is_running());
    assert_eq!(
        chat.told(),
        ["hi", "! Taken up on Home PC.", "· hello", "end"]
    );
    let read = fake::received(&chat.dir);
    assert!(read[0].contains(r#""content":"hi""#), "{read:?}");
}

/// A chat with nothing to do is not taken up: its agent there is ended, and the next message goes
/// on in the same conversation.
#[test]
fn an_idle_chat_is_opened_without_its_machine() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("hello"),
        result(),
        note(LinkNote::At(100)),
    ]);
    let mut first = chat(Agent::Claude, "link-idle", &steps);
    first.turn("hi");
    let mut steps = starts();
    steps.extend([hears("more"), says("again"), result()]);
    let mut chat = reopened(first, &steps);
    assert_eq!(chat.told(), ["hi", "· hello", "end"]);
    assert!(!chat.holds_a_place() && chat.machine_away().is_none());
    chat.until("the end of its agent", |chat| {
        sessions(chat, "ended").len() == 1
    });
    let begun = sessions(&chat, "begun");
    assert!(begun[0].starts_with(&sessions(&chat, "ended")[0]));
    chat.turn("more");
    assert_eq!(chat.told()[3..], ["more", "· again", "end"]);
    assert!(fake::args(&chat.dir).contains("--resume\ns-1"));
    assert_ne!(sessions(&chat, "begun")[1], begun[0]);
}

/// After a while without work the place on the machine is given back.
#[test]
fn an_idle_chat_gives_its_place_back() {
    let mut steps = starts();
    steps.extend([
        hears("hi"),
        fake::session_started("s-1"),
        says("one"),
        wait("go"),
        result(),
    ]);
    let mut chat = chat(Agent::Claude, "link-place", &steps);
    chat.say("hi");
    chat.until("the reply", |chat| chat.told().len() == 2);
    assert!(!chat.give_place_back(), "a turn runs");
    opened(&chat, "go");
    chat.until("the end", |chat| !chat.thread().is_running());
    assert!(chat.give_place_back());
    assert!(!chat.holds_a_place() && !chat.give_place_back());
    chat.until("its end there", |chat| sessions(chat, "ended").len() == 1);

    let mut steps = starts();
    steps.extend([hears("more"), says("again"), result()]);
    fake::write(&chat.dir, &steps).expect("the script");
    chat.turn("more");
    assert_eq!(
        chat.told(),
        ["hi", "· one", "end", "more", "· again", "end"]
    );
    assert!(fake::args(&chat.dir).contains("--resume\ns-1"));
}

#[test]
fn a_turn_stopped_before_the_machine_is_reached_never_starts() {
    let mut steps = vec![wait("pc")];
    steps.extend(starts());
    steps.extend([hears("second"), says("hello"), result()]);
    let mut chat = chat(Agent::Claude, "link-stop", &steps);
    chat.say("first");
    chat.interrupt();
    assert!(!chat.thread().is_running());
    opened(&chat, "pc");
    chat.turn("second");
    assert_eq!(times(&chat, "first"), 0);
    assert_eq!(chat.told(), ["first", "end", "second", "· hello", "end"]);
}

/// Codex's server is not taken up: its turn was cut when Glint closed, the chat says so, and the
/// next message goes on in the thread there.
#[test]
fn codex_starts_again() {
    let thread = r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#;
    let mut steps = vec![note(LinkNote::On), note(LinkNote::Took(0))];
    steps.extend(server::handshake(true));
    steps.extend([
        server::request_of("thread/start"),
        server::answer_last(thread),
    ]);
    steps.extend(server::next_turn("turn-1"));
    steps.extend(server::says("m1", "one"));
    steps.extend([note(LinkNote::At(100)), Step::Read]);
    let mut first = chat(Agent::Codex, "link-codex", &steps);
    first.say("hi");
    first.until("the reply", |chat| chat.told().len() == 2);
    first.pump(Instant::now());

    let mut steps = vec![note(LinkNote::On), note(LinkNote::Took(0))];
    steps.extend(server::handshake(true));
    steps.extend([
        server::request_of("thread/resume"),
        server::answer_last(thread),
    ]);
    steps.extend(server::next_turn("turn-2"));
    steps.extend(server::says("m2", "again"));
    steps.extend(server::turn_ended("turn-2"));
    let mut chat = reopened(first, &steps);
    let told = chat.told();
    assert!(!chat.thread().is_running());
    assert_eq!(told[..2], ["hi", "· one"]);
    assert!(told.concat().contains("Codex stopped when Glint closed."));
    chat.turn("more");
    assert_eq!(chat.told()[told.len()..], ["more", "· again", "end"]);
    let begun = sessions(&chat, "begun");
    assert!(begun.iter().all(|one| one.ends_with(" new 1")), "{begun:?}");
}

/// A Codex message the machine was not reached for waits, and goes once.
#[test]
fn codex_waits_for_the_machine_too() {
    let steps = [note(LinkNote::Away), Step::Read];
    let mut chat = chat(Agent::Codex, "link-codex-away", &steps);
    let mut steps = vec![note(LinkNote::Away), wait("back"), note(LinkNote::On)];
    steps.push(note(LinkNote::Took(0)));
    steps.extend(server::handshake(true));
    steps.extend(server::thread("th-1"));
    steps.extend(server::next_turn("turn-1"));
    steps.extend(server::says("m1", "hello"));
    steps.extend(server::turn_ended("turn-1"));
    chat.say("hi");
    chat.until("its start", |chat| sessions(chat, "begun").len() == 1);
    fake::write(&chat.dir, &steps).expect("the script");
    chat.until("the queue", |chat| !chat.queued().is_empty());
    assert_eq!(chat.told(), Vec::<String>::new());
    assert!(chat.machine_away().is_some());
    opened(&chat, "back");
    chat.until("the reply", |chat| chat.told().len() == 3);
    assert_eq!(chat.told(), ["hi", "· hello", "end"]);
    assert_eq!(times(&chat, "turn/start"), 1);
}

/// The machine was taken out of the settings: the chat can be read, and says why nothing goes.
#[test]
fn a_chat_whose_machine_is_unknown_can_be_read() {
    let mut steps = starts();
    steps.extend([hears("hi"), says("hello"), result(), note(LinkNote::At(9))]);
    let mut first = chat(Agent::Claude, "link-unknown", &steps);
    first.turn("hi");
    first.keep_now(Instant::now());
    let record = first.record().expect("its record").clone();
    let kept = record.load().expect("the record");
    let mut session = Session::reopen(kept, None, None, "", Instant::now());
    session.send("more", &[], Instant::now());
    let said = session.thread().entries().last().expect("a notice");
    let crate::thread::EntryKind::Notice { text, .. } = &said.kind else {
        panic!("{said:?}");
    };
    assert_eq!(text, "Home PC is no longer among Glint's machines.");
    assert_eq!(session.queued().len(), 1);
    assert_eq!(session.there(), Some(&there()));
    assert!(session.take_due().is_none());
}
