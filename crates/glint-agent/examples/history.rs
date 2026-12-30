//! `cargo run -p glint-agent --example history -- <project dir>`: lists the
//! project's recorded Claude Code sessions and loads the newest ones.

use std::path::Path;
use std::time::Instant;

use glint_agent::{EntryKind, history};

fn main() {
    let cwd = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let started = Instant::now();
    let sessions = history::list(Path::new(&cwd), 30);
    println!("{} sessions in {:?}", sessions.len(), started.elapsed());
    for session in &sessions {
        let size = std::fs::metadata(&session.path).map_or(0, |m| m.len());
        println!(
            "  {}  {:>9} bytes  {}",
            &session.id[..8.min(session.id.len())],
            size,
            session.title
        );
    }
    for session in sessions.iter().take(3) {
        let started = Instant::now();
        match history::load(&session.path) {
            Ok(thread) => {
                let count = |f: fn(&EntryKind) -> bool| {
                    thread.entries().iter().filter(|e| f(&e.kind)).count()
                };
                println!(
                    "loaded {} in {:?}: {} entries ({} user, {} text, {} tools)",
                    &session.id[..8.min(session.id.len())],
                    started.elapsed(),
                    thread.entries().len(),
                    count(|k| matches!(k, EntryKind::User { .. })),
                    count(|k| matches!(k, EntryKind::Text { .. })),
                    count(|k| matches!(k, EntryKind::Tool(_))),
                );
            }
            Err(error) => println!("failed {}: {error}", session.id),
        }
    }
}
