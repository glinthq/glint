//! Runs one turn with an installed agent, or one for each prompt given, and prints the conversation
//! as the chat would show it: a check of the backend against the real CLI. A goal (`/goal`) is
//! followed until it rests.
//!
//! ```text
//! cargo run -p glint-agent --example agent_turn -- codex /path/to/project "What is in note.txt?"
//! cargo run -p glint-agent --example agent_turn -- claude . "Say hi" --allow
//! cargo run -p glint-agent --example agent_turn -- codex . "Add a line" /review /compact --allow
//! cargo run -p glint-agent --example agent_turn -- claude . "Explain it" "/btw Why so?"
//! cargo run -p glint-agent --example agent_turn -- claude . "/goal Count to nine" +clear --allow
//! ```
//!
//! A prompt that begins with `/btw` is asked beside the chat while the turn of the prompt before it
//! runs, several of them one after another.
//!
//! `+clear` and `+stop` after a prompt clear its goal or stop its turn, as the chat's buttons do,
//! once the agent took its first step for that goal.
//!
//! The turn runs in the agent's "ask" mode. A permission request is declined,
//! or allowed with `--allow`. It uses the account the CLI is signed in with.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::tools::{self, ToolBody};
use glint_agent::{Agent, Decision, EntryKind, Session};

fn usage() -> ! {
    eprintln!(
        "usage: agent_turn <claude|codex> <project dir> <prompt> [+clear|+stop]... [--allow]"
    );
    std::process::exit(2);
}

/// Whether a turn runs, or the next one of a goal is on its way.
fn busy(session: &Session) -> bool {
    let thread = session.thread();
    thread.is_running() || thread.awaits_goal_turn(Instant::now())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let allow = args.iter().any(|arg| arg == "--allow");
    args.retain(|arg| arg != "--allow");
    let [agent, cwd, prompts @ ..] = args.as_slice() else {
        usage();
    };
    if prompts.is_empty() {
        usage();
    }
    let Some(agent) = Agent::from_name(agent) else {
        eprintln!("unknown agent {agent:?}: claude or codex");
        std::process::exit(2);
    };
    let cwd = PathBuf::from(cwd)
        .canonicalize()
        .expect("the project directory exists");
    let mut session = Session::with_agent(agent, &cwd, "");
    let mut prompts = prompts.iter().peekable();
    while let Some(prompt) = prompts.next() {
        let mut beside = Vec::new();
        while let Some(question) = prompts.next_if(|next| next.starts_with("/btw ")) {
            beside.push(&question["/btw ".len()..]);
        }
        let mut beside = beside.into_iter();
        let mut click = prompts.next_if(|next| matches!(next.as_str(), "+clear" | "+stop"));
        let before = session.thread().entries().len();
        session.send(prompt, &[], Instant::now());
        let deadline = Instant::now() + Duration::from_secs(600);
        // What comes just after an end (a goal that was reached, a command's notice) is waited for.
        let mut last_busy = Instant::now();
        while last_busy.elapsed() < Duration::from_secs(3) && Instant::now() < deadline {
            session.pump(Instant::now());
            if busy(&session) || session.side().waiting().is_some() {
                last_busy = Instant::now();
            }
            if session.session_id().is_some()
                && session.side().waiting().is_none()
                && let Some(question) = beside.next()
            {
                println!(
                    "[asked beside, a turn runs: {}] {question}",
                    session.thread().is_running()
                );
                session.ask_beside(question);
                last_busy = Instant::now();
            }
            let mut since = session.thread().entries().iter().skip(before);
            let took_a_step = since
                .any(|entry| matches!(entry.kind, EntryKind::Tool(_) | EntryKind::Text { .. }));
            if took_a_step
                && session.thread().is_running()
                && session.open_goal().is_some()
                && let Some(click) = click.take()
            {
                if click == "+clear" {
                    session.clear_goal(Instant::now());
                } else {
                    session.interrupt();
                }
                println!("[{click}, a turn runs] {:?}", session.goal_clearing());
                last_busy = Instant::now();
            }
            let pending = session.thread().pending_permissions().to_vec();
            for request in pending {
                let question = tools::permission_question(
                    &request.request.tool_name,
                    &request.request.input,
                    Some(&cwd),
                );
                println!(
                    "[asks] {question} {} → {}",
                    request.request.input,
                    if allow { "allowed" } else { "declined" }
                );
                let decision = if allow {
                    Decision::Allow {
                        input: request.request.input.clone(),
                        permissions: Vec::new(),
                    }
                } else {
                    Decision::Deny {
                        message: "The user declined this action.".into(),
                        interrupt: false,
                    }
                };
                session.decide(&request.request_id, decision);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if busy(&session) {
            eprintln!("{prompt:?} did not end in ten minutes");
            break;
        }
        println!("[goal after {prompt:?}] {:?}", session.open_goal());
        println!(
            "[context after {prompt:?}] {:?}",
            session.thread().context()
        );
    }
    println!(
        "session {:?}, models {:?}",
        session.session_id(),
        session
            .models()
            .iter()
            .map(|model| model.title())
            .collect::<Vec<_>>()
    );
    for item in session.side().items() {
        println!(
            "[beside] {}\n         {:?} {}",
            item.question, item.state, item.answer
        );
    }
    for entry in session.thread().entries() {
        match &entry.kind {
            EntryKind::User { text, .. } => println!("[you] {text}"),
            EntryKind::Text { text, .. } => println!("[{}] {text}", agent.label()),
            EntryKind::Thinking { text, .. } => println!("[thinking] {text}"),
            EntryKind::Tool(tool) => {
                let view = tools::describe(tool, Some(&cwd));
                println!(
                    "[step] {}{}",
                    view.title,
                    view.detail.map(|d| format!(" · {d}")).unwrap_or_default()
                );
                match view.body {
                    ToolBody::Command { command, output } => {
                        println!("         $ {command}");
                        for line in output.lines().take(6) {
                            println!("         {line}");
                        }
                    }
                    ToolBody::Diff(lines) => {
                        for line in lines.iter().take(8) {
                            println!("         {:?} {}", line.kind, line.text);
                        }
                    }
                    ToolBody::Picture(file) => println!("         picture {file:?}"),
                    _ => {}
                }
            }
            EntryKind::Notice { text, .. } => println!("[notice] {text}"),
            EntryKind::TurnEnd(end) => println!(
                "[end] {:?}{}{}",
                end.duration,
                if end.stopped { " stopped" } else { "" },
                end.error
                    .as_deref()
                    .map(|e| format!(" error: {e}"))
                    .unwrap_or_default()
            ),
        }
    }
}
