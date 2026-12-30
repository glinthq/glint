//! The file changes on disk at random moments while the person types and saves, saves included that
//! are still being written. After every step the text, the file, "unsaved" and the conflict are a
//! plain model's: no text is lost, and a conflict shows when both the buffer and the file changed.
//!
//! Glint's documents read and write through `std::fs` (no file-system layer to stand
//! in for), so the file is a real one in this run's own temporary folder; every external
//! write changes the file's size, so the change shows on any file system's clock.
//!
//! Runs on GPUI's deterministic scheduler: the seed orders the document's tasks and the
//! steps alike. Replay a failure with the seed it prints:
//! `SEED=<seed> cargo test -p glint-editor random_disk_changes`.

extern crate gpui_kit as gpui;

use glint_platform::seeds;
use glint_platform::temp;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use glint_editor::{Document, SaveOptions};
use glint_text::ChangeSet;
use gpui_kit::{AppContext as _, Entity, Task, TestAppContext};
use seeds::Rng;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// This run's folder, removed on drop.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let dir = temp::run_dir(&format!(
            "glint-editor-random-disk-{}",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        if let Err(error) = fs::create_dir_all(&dir) {
            panic!("the test's folder {}: {error}", dir.display());
        }
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// What the person should see, and what the file should hold.
#[derive(Debug)]
struct Model {
    buffer: String,
    dirty: bool,
    conflict: bool,
    /// The file's text and how many times it was written.
    disk: String,
    disk_writes: u64,
    /// The write the document last read, saved or adopted (`disk_writes` then).
    known: u64,
    /// The text of that write (an external write always changes the size from it).
    known_text: String,
}

impl Model {
    fn disk_changed(&self) -> bool {
        self.disk_writes != self.known
    }

    fn adopt_disk(&mut self) {
        self.known = self.disk_writes;
        self.known_text = self.disk.clone();
    }
}

fn read(path: &Path) -> String {
    match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => panic!("read {}: {error}", path.display()),
    }
}

fn write(path: &Path, text: &str) {
    if let Err(error) = fs::write(path, text) {
        panic!("write {}: {error}", path.display());
    }
}

fn random_word(rng: &mut Rng) -> String {
    const WORDS: &[&str] = &["a", "bc", "def", " ", "\n", "é", "x\n"];
    (0..rng.in_range(1..4))
        .map(|_| *rng.pick(WORDS).unwrap_or(&"a"))
        .collect()
}

/// The person types `word` at a random place.
fn type_word(rng: &mut Rng, cx: &mut TestAppContext, doc: &Entity<Document>, model: &mut Model) {
    let word = random_word(rng);
    let mut at = rng.below(model.buffer.len() + 1);
    while !model.buffer.is_char_boundary(at) {
        at -= 1;
    }
    let typed =
        cx.update(|cx| doc.update(cx, |d, cx| d.edit(ChangeSet::insert(at, word.as_str()), cx)));
    assert!(typed, "the document takes the edit");
    model.buffer.insert_str(at, &word);
    model.dirty = true;
}

/// Another program writes the file: a text whose size differs from the one the document
/// knows.
fn write_outside(rng: &mut Rng, path: &Path, model: &mut Model) {
    let mut text = format!("outside {}\n", rng.below(1000));
    while text.len() == model.known_text.len() {
        text.push('!');
    }
    write(path, &text);
    model.disk = text;
    model.disk_writes += 1;
}

/// A save started now: the text it writes.
fn start_save(
    cx: &mut TestAppContext,
    doc: &Entity<Document>,
    overwrite: bool,
) -> Task<std::io::Result<()>> {
    cx.update(|cx| {
        doc.update(cx, |d, cx| {
            if overwrite {
                d.save_overwriting(SaveOptions::default(), cx)
            } else {
                d.save(SaveOptions::default(), cx)
            }
        })
    })
}

#[gpui::test(iterations = 20)]
fn random_disk_changes_lose_no_text(cx: &mut TestAppContext) {
    let mut rng = Rng::new(cx.executor().rng().random::<u64>());
    let folder = Folder::new();
    let path = folder.0.join("notes.txt");
    let initial = format!("start {}\n", rng.below(100));
    write(&path, &initial);
    let doc = cx.update(|cx| cx.new(|cx| Document::open(path.clone(), cx)));
    cx.run_until_parked();
    let mut model = Model {
        buffer: initial.clone(),
        dirty: false,
        conflict: false,
        disk: initial.clone(),
        disk_writes: 0,
        known: 0,
        known_text: initial,
    };
    let mut log: Vec<String> = Vec::new();
    for step in 0..40 {
        let conflict = usize::from(model.conflict);
        match rng.weighted(&[5, 3, 3, 3, 3, 2 * conflict, 2 * conflict, conflict, 2]) {
            0 => {
                log.push("type".into());
                type_word(&mut rng, cx, &doc, &mut model);
            }
            1 => {
                log.push("another program writes the file".into());
                write_outside(&mut rng, &path, &mut model);
            }
            2 => {
                // A watcher event or the window coming to the front.
                log.push("check the disk".into());
                cx.update(|cx| doc.update(cx, |d, cx| d.check_disk(cx)));
                cx.run_until_parked();
                if model.disk_changed() {
                    if model.dirty {
                        model.conflict = true;
                    } else {
                        model.buffer = model.disk.clone();
                        model.adopt_disk();
                    }
                }
            }
            3 => {
                log.push("save".into());
                let task = start_save(cx, &doc, false);
                cx.run_until_parked();
                let result = cx.foreground_executor().block_test(task);
                if model.disk_changed() {
                    assert!(
                        result.is_err(),
                        "a changed file is not overwritten; {log:#?}"
                    );
                    model.conflict = model.conflict || model.dirty;
                } else {
                    assert!(result.is_ok(), "{result:?}; {log:#?}");
                    model.disk = model.buffer.clone();
                    model.disk_writes += 1;
                    model.adopt_disk();
                    model.dirty = false;
                    model.conflict = false;
                }
            }
            4 => {
                // Saves still being written while the person types, and maybe another
                // program writes the file before they finish.
                let saves = rng.in_range(1..3);
                let outside = rng.chance(30);
                log.push(format!(
                    "{saves} save(s) while typing, outside write {outside}"
                ));
                let mut tasks = Vec::new();
                // The text each save writes, oldest first.
                let mut snapshots = Vec::new();
                for _ in 0..saves {
                    snapshots.push(model.buffer.clone());
                    tasks.push(start_save(cx, &doc, false));
                    type_word(&mut rng, cx, &doc, &mut model);
                }
                // Maybe one more save, after the last word.
                let finished = rng.chance(50);
                if finished {
                    snapshots.push(model.buffer.clone());
                    tasks.push(start_save(cx, &doc, false));
                }
                let changed_before = model.disk_changed();
                if outside {
                    write_outside(&mut rng, &path, &mut model);
                }
                cx.run_until_parked();
                let results: Vec<bool> = tasks
                    .into_iter()
                    .map(|task| cx.foreground_executor().block_test(task).is_ok())
                    .collect();
                if changed_before || outside {
                    assert!(
                        results.iter().all(|ok| !ok),
                        "no save overwrites a changed file: {results:?}; {log:#?}"
                    );
                    model.conflict = true;
                } else {
                    // The newest snapshot ends up on disk; the buffer stays unsaved
                    // unless the last save holds all of it.
                    assert!(results.iter().all(|ok| *ok), "{results:?}; {log:#?}");
                    model.disk = snapshots.last().cloned().unwrap_or_default();
                    model.disk_writes += 1;
                    model.adopt_disk();
                    model.dirty = !finished;
                    model.conflict = false;
                }
            }
            5 => {
                log.push("keep mine".into());
                cx.update(|cx| doc.update(cx, |d, cx| d.keep_local(cx)));
                cx.run_until_parked();
                model.conflict = false;
                model.adopt_disk();
            }
            6 => {
                log.push("reload".into());
                cx.update(|cx| doc.update(cx, |d, cx| d.reload(cx)));
                cx.run_until_parked();
                model.buffer = model.disk.clone();
                model.adopt_disk();
                model.dirty = false;
                model.conflict = false;
            }
            8 => {
                // Another program writes the file while a save is under way: before its
                // disk check or after its write, as the scheduler's steps fall.
                let ticks = rng.below(6);
                log.push(format!("save, {ticks} step(s), another program writes"));
                let snapshot = model.buffer.clone();
                let changed_before = model.disk_changed();
                let task = start_save(cx, &doc, false);
                for _ in 0..ticks {
                    cx.executor().tick();
                }
                let written_before = read(&path) == snapshot && !changed_before;
                write_outside(&mut rng, &path, &mut model);
                cx.run_until_parked();
                let result = cx.foreground_executor().block_test(task);
                if result.is_ok() {
                    // It wrote before the other program: the other program's text stays, and
                    // the document knows its own write, so the change shows at the next check.
                    assert!(
                        !changed_before && written_before,
                        "a save went through over a changed file; {log:#?}"
                    );
                    model.disk_writes += 1;
                    model.known = model.disk_writes - 1;
                    model.known_text = snapshot;
                    model.dirty = false;
                } else {
                    model.conflict = model.conflict || model.dirty;
                }
            }
            _ => {
                log.push("overwrite".into());
                let task = start_save(cx, &doc, true);
                cx.run_until_parked();
                let result = cx.foreground_executor().block_test(task);
                assert!(result.is_ok(), "{result:?}; {log:#?}");
                model.disk = model.buffer.clone();
                model.disk_writes += 1;
                model.adopt_disk();
                model.dirty = false;
                model.conflict = false;
            }
        }
        let (text, dirty, conflict) = cx.update(|cx| {
            let d = doc.read(cx);
            (d.text().to_string(), d.is_dirty(), d.has_conflict())
        });
        let context = || format!("step {step}; model {model:#?}; steps {log:#?}");
        assert_eq!(text, model.buffer, "the text; {}", context());
        assert_eq!(read(&path), model.disk, "the file; {}", context());
        assert_eq!(dirty, model.dirty, "unsaved; {}", context());
        assert_eq!(conflict, model.conflict, "the conflict; {}", context());
    }
}
