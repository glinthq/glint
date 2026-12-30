//! Random edits sent while the stand-in server answers late and out of order. After every step the
//! server's document equals the text it was told of, though the buffer may have run ahead of it,
//! every request a newer one of its kind replaced before its answer came is cancelled, and no other
//! is.
//!
//! The model is plain: the buffer as a `String`, the edits not told yet with the text after
//! each, and per kind of request the one that is live.
//!
//! Replay a failure with the seed it prints:
//! `SEED=<seed> cargo test -p glint-lsp random_sync`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_lsp::fake::{FakeLauncher, FakeOptions, Held};
use glint_lsp::rpc::RequestId;
use glint_lsp::{Encoding, Event, Events, Manager, Response, ServerState, Signal};
use glint_platform::seeds::{self, Rng};
use glint_platform::timing::HANG_GUARD;
use glint_text::{ChangeSet, Rope};
use serde_json::Value;

const KINDS: [&str; 2] = ["textDocument/completion", "textDocument/hover"];

fn file() -> PathBuf {
    let root = if cfg!(windows) {
        PathBuf::from(r"C:\work\app")
    } else {
        PathBuf::from("/work/app")
    };
    root.join("src").join("main.rs")
}

/// Waits for `check` to hold, saying `what` when it never does.
fn eventually(what: impl Fn() -> String, check: impl Fn() -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !check() {
        assert!(Instant::now() < deadline, "never: {}", what());
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// One to three edits of `text` at once, as many carets make them, and the text after them.
fn random_set(rng: &mut Rng, text: &str) -> (ChangeSet, String) {
    const PIECES: &[&str] = &["a", "bc", " ", "\n", "é", "😀", "x."];
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut from = 0;
    for _ in 0..rng.in_range(1..4) {
        let start = text.ceil_char_boundary(rng.in_range(from..text.len() + 1));
        let end = if rng.chance(50) {
            start
        } else {
            text.floor_char_boundary(rng.in_range(start..text.len() + 1).min(start + 6))
        };
        let insert = (0..rng.below(3))
            .map(|_| *rng.pick(PIECES).unwrap_or(&"a"))
            .collect();
        edits.push((start..end, insert));
        from = end;
    }
    let mut after = text.to_string();
    for (range, insert) in edits.iter().rev() {
        after.replace_range(range.clone(), insert);
    }
    match ChangeSet::from_edits(edits) {
        Ok(set) => (set, after),
        Err(error) => panic!("valid edits: {error:?}"),
    }
}

fn id_value(id: &RequestId) -> Value {
    match serde_json::to_value(id) {
        Ok(value) => value,
        Err(error) => panic!("a request id serializes: {error}"),
    }
}

#[test]
fn random_sync_with_late_and_out_of_order_answers() {
    seeds::run(
        "glint-lsp",
        "random_sync",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            let held = Held::new(&KINDS);
            let encoding = *rng
                .pick(&[Encoding::Utf8, Encoding::Utf16, Encoding::Utf32])
                .unwrap_or(&Encoding::Utf16);
            let incremental = rng.chance(70);
            let launcher = Arc::new(FakeLauncher::new(FakeOptions {
                encoding: Some(encoding),
                incremental,
                held: Some(held.clone()),
                ..FakeOptions::default()
            }));
            let events = Events::new(Signal::new());
            let manager = Manager::new(events.clone(), launcher.clone());
            let path = file();
            let mut buffer = String::from("fn main() {\n    let v = vec.é;\n}\n");
            let mut rope = Rope::from_str(&buffer);
            manager.open(&path, "rust", path.parent().unwrap_or(&path), &rope);
            let deadline = Instant::now() + HANG_GUARD;
            'running: loop {
                for event in events.drain() {
                    if matches!(
                        event,
                        Event::State {
                            state: ServerState::Running,
                            ..
                        }
                    ) {
                        break 'running;
                    }
                }
                assert!(Instant::now() < deadline, "the stand-in never ran");
                std::thread::sleep(Duration::from_millis(2));
            }
            let fake = launcher.started()[0].clone();
            let Some(server) = manager.server_for(&path) else {
                panic!("a running server for the file");
            };

            // What the server was told, and the edits after it with the text each leaves.
            let mut told = buffer.clone();
            let mut untold: Vec<(ChangeSet, String)> = Vec::new();
            // The live request of each kind, and the ids of those replaced unanswered.
            let mut live: [Option<Response<Value>>; 2] = [None, None];
            let mut cancelled: Vec<Value> = Vec::new();
            let mut log: Vec<String> = vec![format!("{encoding:?} incremental {incremental}")];
            for step in 0..60 {
                match rng.weighted(&[10, 6, 6, 1]) {
                    0 => {
                        // Edits come in batches, as an editor's frame sends them.
                        for _ in 0..rng.in_range(1..3) {
                            let (set, after) = random_set(rng, &buffer);
                            log.push(format!("edit {:?}", set.edits()));
                            set.apply(&mut rope);
                            buffer.clone_from(&after);
                            untold.push((set, after));
                        }
                        // The events that tell of them may run behind the buffer.
                        let tell = if rng.chance(70) {
                            untold.len()
                        } else {
                            rng.below(untold.len() + 1)
                        };
                        log.push(format!("tell {tell} of {}", untold.len()));
                        let (changes, after): (Vec<_>, Vec<_>) = untold.drain(..tell).unzip();
                        if let Some(after) = after.last() {
                            told.clone_from(after);
                            manager.change(&path, &changes, &rope);
                        }
                    }
                    1 => {
                        let kind = rng.below(KINDS.len());
                        let mut offset = rng.below(buffer.len() + 1);
                        while !buffer.is_char_boundary(offset) {
                            offset -= 1;
                        }
                        let asked = if kind == 0 {
                            server.completion(&path, &rope, offset, None, false)
                        } else {
                            server.hover(&path, &rope, offset)
                        };
                        let response = match asked {
                            Ok((response, _)) => response,
                            Err(error) => panic!("{} at {offset}: {error:?}", KINDS[kind]),
                        };
                        log.push(format!("ask {} {} at {offset}", KINDS[kind], response.id()));
                        // The newer request replaces the older: dropping it cancels it,
                        // as the app's tasks do.
                        if let Some(old) = live[kind].replace(response) {
                            cancelled.push(id_value(old.id()));
                        }
                    }
                    2 => {
                        let waiting = held.waiting();
                        if waiting.is_empty() {
                            continue;
                        }
                        let index = rng.below(waiting.len());
                        let Some(id) = held.release(index) else {
                            continue;
                        };
                        log.push(format!("answer {id} ({})", waiting[index].1));
                        // The answer to a live request reaches it; one to a replaced
                        // request is dropped by the client.
                        for slot in &mut live {
                            if slot.as_ref().is_some_and(|r| *r.id() == id)
                                && let Some(response) = slot.take()
                                && let Err(error) = response.wait(HANG_GUARD)
                            {
                                panic!("the answer to {id} reaches it: {error:?}; {log:#?}");
                            }
                        }
                    }
                    _ => {
                        // The file was read again, or an edit went missing and the next one
                        // does not fit: the whole buffer goes.
                        if rng.chance(50) {
                            log.push("read again".into());
                            manager.replace(&path, &rope);
                        } else {
                            log.push("an edit past the end".into());
                            let end = told.len() + buffer.len();
                            manager.change(&path, &[ChangeSet::insert(end + 1, "a")], &rope);
                        }
                        told.clone_from(&buffer);
                        untold.clear();
                    }
                }
                let context = || format!("step {step}; log: {log:#?}");
                eventually(
                    || format!("the server's document is what it was told; {}", context()),
                    || fake.text(&path).as_deref() == Some(told.as_str()),
                );
                eventually(
                    || {
                        format!(
                            "cancelled {cancelled:?}, the server saw {:?}; {}",
                            fake.cancelled(),
                            context()
                        )
                    },
                    || fake.cancelled().len() >= cancelled.len(),
                );
                assert_eq!(fake.cancelled(), cancelled, "{}", context());
            }
            drop(live);
            manager.close(&path);
        },
    );
}
