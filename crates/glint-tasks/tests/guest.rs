//! A task on another machine: its copy there, and what goes between the two. The other machine is
//! a folder here; every step between the two can be made the last one.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use glint_platform::seeds;
use glint_tasks::guest::{self, About, Document, Far, FileThere, Here};
use glint_tasks::{Change, Error, MachineError, Result, Stage, json};
use serde_json::{Value, json};

/// The task here and the machine it is on.
struct Two {
    here: Here,
    copy: PathBuf,
    checkout: PathBuf,
    /// How many steps are left before the exchange stops; below zero it never does.
    left: Cell<i32>,
    /// What was asked of the other machine.
    asked: Cell<[u32; 3]>,
}

const LIST: usize = 0;
const READ: usize = 1;
const RECEIVE: usize = 2;

impl Two {
    fn new(name: &str) -> Two {
        let root = crate::common::temp(name);
        let project = root.join("mac/project");
        let dir = project.join(".glint/tasks/001-task");
        fs::create_dir_all(&dir).unwrap();
        let task = json!({
            "version": 1, "number": 1, "stage": "in-progress", "title": "Task",
            "roles": {}, "steps": [{"text": "One", "done": false}, {"text": "Two", "done": false}],
            "review": [], "docs": {"description": "description.md", "notes": "notes.md"},
            "activity": {"events": [], "seen": 0}, "chats": [], "run": {}
        });
        fs::write(dir.join("task.json"), task.to_string()).unwrap();
        fs::write(dir.join("description.md"), "What to do.\n").unwrap();
        fs::write(dir.join("notes.md"), "\n## Notes\n\n- First\n").unwrap();
        let checkout = root.join("pc/clone/.glint/worktrees/001-task");
        fs::create_dir_all(checkout.join("docs")).unwrap();
        let copy = root.join("pc/clone").join(guest::FOLDER).join("001-task");
        let two = Two {
            here: Here {
                dir,
                project,
                kept: root.join("mac/data/exchange"),
                mirror: root.join("mac/data/checkout"),
                about: About {
                    sender: "key".into(),
                    guest: "g-1".into(),
                    machine: "Home PC".into(),
                    checkout: checkout.to_string_lossy().into_owned(),
                    depth: 3,
                },
                git: glint_project::git::GitOptions::default(),
            },
            copy,
            checkout,
            left: Cell::new(-1),
            asked: Cell::default(),
        };
        guest::place(&two.here, "pc", &two, |_| Ok(())).unwrap();
        two
    }

    fn count(&self, what: usize) {
        let mut asked = self.asked.get();
        asked[what] += 1;
        self.asked.set(asked);
    }

    fn step(&self) -> Result<(), MachineError> {
        match self.left.get() {
            0 => Err("the connection broke".into()),
            n => {
                self.left.set(n - 1);
                Ok(())
            }
        }
    }

    fn exchange(&self) -> guest::Exchanged {
        guest::exchange(&self.here, self).unwrap()
    }

    /// The agent's command there.
    fn there(&self, args: &[&str]) -> Result<String> {
        self.agent(&self.copy, args)
    }

    fn agent(&self, dir: &Path, args: &[&str]) -> Result<String> {
        let args = args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        guest::command(dir, &args, "claude builder")
    }

    fn task(&self) -> Value {
        json::read(&self.here.dir).unwrap()
    }

    fn task_there(&self) -> Value {
        json::read(&self.copy).unwrap()
    }

    fn events(&self, kind: &str) -> Vec<Value> {
        events(&self.task(), kind)
    }

    fn doc(&self, name: &str) -> String {
        fs::read_to_string(self.here.dir.join(name)).unwrap()
    }

    fn doc_there(&self, name: &str) -> String {
        fs::read_to_string(self.copy.join(name)).unwrap()
    }

    /// Both sides are the same task, and one more exchange has nothing to do.
    fn assert_equal(&self) {
        assert_eq!(self.task(), self.task_there());
        assert_eq!(files(&self.here.dir), files(&self.copy));
    }
}

fn events(task: &Value, kind: &str) -> Vec<Value> {
    task["activity"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == kind)
        .cloned()
        .collect()
}

/// The documents of a task's folder.
fn files(dir: &Path) -> BTreeMap<String, String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect()
}

fn file_there(path: &Path, name: &str) -> Option<FileThere> {
    let meta = fs::metadata(path).ok()?;
    Some(FileThere {
        name: name.to_owned(),
        len: meta.len(),
        modified: meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            .try_into()
            .unwrap(),
    })
}

impl Far for Two {
    fn list(&self) -> Result<Vec<FileThere>, MachineError> {
        self.count(LIST);
        self.step()?;
        Ok(fs::read_dir(&self.copy)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| file_there(&e.path(), &e.file_name().to_string_lossy()))
            .collect())
    }

    fn find(&self, path: &str) -> Result<Option<FileThere>, MachineError> {
        self.count(LIST);
        self.step()?;
        Ok(file_there(&self.checkout.join(path), path))
    }

    fn read(&self, file: &Document) -> Result<Option<Vec<u8>>, MachineError> {
        self.count(READ);
        self.step()?;
        Ok(fs::read(match file {
            Document::Task(name) => self.copy.join(name),
            Document::Project(path) => self.checkout.join(path),
        })
        .ok())
    }

    fn journal(&self) -> Result<Vec<u8>, MachineError> {
        self.count(READ);
        self.step()?;
        Ok(fs::read(self.copy.join(guest::JOURNAL))?)
    }

    fn receive(&self, bundle: &[u8]) -> Result<Vec<u8>, MachineError> {
        self.count(RECEIVE);
        self.step()?;
        let between = || self.step().map_err(|e| Error::Refused(e.to_string()));
        let said = guest::receive_with(&self.copy, bundle, &between)?;
        // The answer is lost on its way, although the work there is done.
        self.step()?;
        Ok(said.into_bytes())
    }

    fn between(&self) -> Result<(), MachineError> {
        self.step()
    }
}

#[test]
fn commands_there_reach_the_task_here() {
    let two = Two::new("guest-commands");
    fs::write(two.checkout.join("docs/plan.md"), "# Plan\n").unwrap();
    two.there(&["step", "add", "Three"]).unwrap();
    two.there(&["step", "2", "done"]).unwrap();
    two.there(&["finding", "open", "A leak"]).unwrap();
    two.there(&["note", "It was hot"]).unwrap();
    two.there(&["spec", "docs/plan.md"]).unwrap();
    two.there(&["ready"]).unwrap();
    two.there(&["status", "review"]).unwrap();
    // A refusal is the agent's to read there, at once, and never leaves that machine.
    two.there(&["step", "9", "done"]).unwrap_err();
    two.there(&["spec", "docs/none.md"]).unwrap_err();
    two.there(&["spec", "../../other.md"]).unwrap_err();
    // It happened an hour ago; one line's clock is ahead of ours.
    let journal = two.copy.join(guest::JOURNAL);
    let now = glint_tasks::activity::now();
    let shifted = fs::read_to_string(&journal)
        .unwrap()
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let mut entry: Value = serde_json::from_str(line).unwrap();
            entry["at"] = json!(if i == 0 { now + 9000 } else { now - 3600 });
            format!("{entry}\n")
        })
        .collect::<String>();
    fs::write(&journal, shifted).unwrap();

    assert!(two.exchange().here);
    let task = two.task();
    assert_eq!(task["stage"], "review");
    assert_eq!(task["ready"], true);
    assert_eq!(
        task["steps"],
        json!([
            {"text": "One", "done": false}, {"text": "Two", "done": true},
            {"text": "Three", "done": false}
        ])
    );
    assert_eq!(task["review"], json!([{"state": "open", "text": "A leak"}]));
    assert_eq!(task["docs"]["spec"], "../../../docs/plan.md");
    assert_eq!(two.doc("notes.md").matches("- It was hot").count(), 1);
    let times = task["activity"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["at"].as_u64().unwrap()))
        .collect::<Vec<_>>();
    assert!(times[0].1 >= now && times[0].1 < now + 9000, "{times:?}");
    assert_eq!(
        times[1..],
        [
            ("step", now - 3600),
            ("finding", now - 3600),
            ("note", now - 3600),
            ("updated", now - 3600),
            ("plan-ready", now - 3600),
            ("stage", now - 3600),
        ]
    );
    assert_eq!(task["activity"]["events"][1]["actor"], "claude builder");
    // The spec it linked in the project is here to open.
    assert_eq!(
        fs::read_to_string(two.here.mirror.join("docs/plan.md")).unwrap(),
        "# Plan\n"
    );
    two.assert_equal();

    // With nothing new only a listing is asked for.
    two.exchange();
    two.asked.set([0; 3]);
    assert_eq!(two.exchange(), guest::Exchanged::default());
    let [_, read, received] = two.asked.get();
    assert_eq!((read, received), (0, 0));
}

/// An exchange cut at each of its steps in turn, and in the middle of the machine's own work on
/// it: the one after it ends as if nothing had been cut.
#[test]
fn a_stop_between_any_two_steps_changes_nothing() {
    let play = |two: &Two| {
        two.there(&["step", "add", "Three"]).unwrap();
        two.there(&["note", "From there"]).unwrap();
        fs::write(two.copy.join("research.md"), "a\nb\nc\nd\ne\nthere\n").unwrap();
        fs::write(two.here.dir.join("research.md"), "here\nb\nc\nd\ne\nf\n").unwrap();
        fs::write(two.copy.join("description.md"), "Other there.\n").unwrap();
        fs::write(two.here.dir.join("description.md"), "Other here.\n").unwrap();
        two.agent(&two.here.dir, &["note", "From here"]).unwrap();
        two.there(&["finding", "open", "A leak"]).unwrap();
    };
    let start = |name: &str| {
        let two = Two::new(name);
        for dir in [&two.here.dir, &two.copy] {
            fs::write(dir.join("research.md"), "a\nb\nc\nd\ne\nf\n").unwrap();
        }
        two.exchange();
        play(&two);
        two
    };
    let plain = |task: &Value| {
        let mut task = task.clone();
        for event in task["activity"]["events"].as_array_mut().unwrap() {
            event["at"] = json!(0);
        }
        task
    };
    let whole = start("guest-stop-whole");
    whole.exchange();
    whole.exchange();
    let expected = (plain(&whole.task()), files(&whole.here.dir));
    assert_eq!(whole.doc("research.md"), "here\nb\nc\nd\ne\nthere\n");
    assert_eq!(whole.events("kept-both").len(), 1);

    let mut cut = 0;
    loop {
        let two = start(&format!("guest-stop-{cut}"));
        two.left.set(cut);
        let stopped = guest::exchange(&two.here, &two).is_err();
        two.left.set(-1);
        two.exchange();
        two.exchange();
        assert_eq!(plain(&two.task()), expected.0, "cut at step {cut}");
        assert_eq!(files(&two.here.dir), expected.1, "cut at step {cut}");
        two.assert_equal();
        if !stopped {
            break;
        }
        cut += 1;
    }
    assert!(cut > 15, "only {cut} steps to stop at");
}

/// An agent killed while it wrote: its half line is no command, and the next one is not glued to
/// it. One killed between the journal and the task is made up for.
#[test]
fn a_command_cut_short_is_made_up_for() {
    let two = Two::new("guest-torn");
    let journal = two.copy.join(guest::JOURNAL);
    two.there(&["step", "add", "Three"]).unwrap();
    let before = fs::read(two.copy.join("task.json")).unwrap();
    two.there(&["step", "add", "Four"]).unwrap();
    fs::write(two.copy.join("task.json"), before).unwrap();
    let mut text = fs::read_to_string(&journal).unwrap();
    text.push_str("{\"at\":1,\"act");
    fs::write(&journal, text).unwrap();
    two.exchange();
    assert!(two.events("skipped").is_empty());
    two.there(&["step", "add", "Five"]).unwrap();
    two.exchange();
    let steps = two.task()["steps"].as_array().unwrap().clone();
    let steps = steps.iter().map(|s| s["text"].as_str().unwrap());
    assert_eq!(
        steps.collect::<Vec<_>>(),
        ["One", "Two", "Three", "Four", "Five"]
    );
    assert_eq!(two.events("skipped").len(), 1);
    two.assert_equal();
}

#[test]
fn the_owners_later_move_stays() {
    let two = Two::new("guest-stage");
    two.there(&["status", "review"]).unwrap();
    two.there(&["reviewed"]).unwrap();
    json::change(&two.here.dir, &Change::Stage(Stage::Done)).unwrap();
    two.exchange();
    let task = two.task();
    assert_eq!(task["stage"], "done");
    assert!(task["reviewed"].is_null());
    let late = two.events("late");
    assert_eq!(late.len(), 2);
    assert_eq!(late[0]["machine"], "Home PC");
    assert_eq!(late[0]["actor"], "claude builder");
    assert_eq!(late[0]["set"], "review");
    assert_eq!(late[0]["stage"], "done");
    assert!(late[0]["when"].as_u64().unwrap() > 0);
    assert_eq!(late[1]["set"], "reviewed");
    assert!(matches!(
        serde_json::from_value::<glint_tasks::activity::Event>(late[0].clone())
            .unwrap()
            .kind,
        glint_tasks::activity::Kind::Late { .. }
    ));
    two.assert_equal();
}

#[test]
fn a_step_is_found_by_its_text() {
    let two = Two::new("guest-steps");
    two.there(&["step", "1", "done"]).unwrap();
    two.there(&["step", "2", "done"]).unwrap();
    json::update(&two.here.dir, |task| {
        task["steps"] = json!([
            {"text": "New", "done": false}, {"text": "Other", "done": false},
            {"text": "One", "done": false}
        ]);
        Ok(())
    })
    .unwrap();
    two.exchange();
    assert_eq!(
        two.task()["steps"],
        json!([
            {"text": "New", "done": false}, {"text": "Other", "done": false},
            {"text": "One", "done": true}
        ])
    );
    let gone = two.events("step-gone");
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["step"], "Two");
    two.assert_equal();
}

#[test]
fn documents_go_both_ways() {
    let two = Two::new("guest-documents");
    let long = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    fs::write(two.copy.join("spec.md"), long).unwrap();
    fs::write(two.here.dir.join("picture.png"), [0, 159, 146, 150]).unwrap();
    two.exchange();
    // There first: it is here, and the task names it.
    assert_eq!(two.doc("spec.md"), long);
    assert_eq!(two.task()["docs"]["spec"], "spec.md");
    assert_eq!(
        fs::read(two.copy.join("picture.png")).unwrap(),
        [0, 159, 146, 150]
    );
    // Only here.
    fs::write(two.here.dir.join("spec.md"), long.replace('1', "one")).unwrap();
    two.exchange();
    assert_eq!(two.doc_there("spec.md"), long.replace('1', "one"));
    // Both, in different lines, and that machine's line ends.
    let theirs = long.replace('1', "one").replace('9', "nine");
    fs::write(two.copy.join("spec.md"), theirs.replace('\n', "\r\n")).unwrap();
    fs::write(
        two.here.dir.join("spec.md"),
        long.replace('1', "one").replace('5', "five"),
    )
    .unwrap();
    two.exchange();
    let merged = "one\n2\n3\n4\nfive\n6\n7\n8\nnine\n";
    assert_eq!(two.doc("spec.md"), merged);
    two.assert_equal();
    // Both, in one line: this machine's stays and the other one is beside it.
    fs::write(two.copy.join("spec.md"), merged.replace("five", "FIVE")).unwrap();
    fs::write(two.here.dir.join("spec.md"), merged.replace("five", "V")).unwrap();
    two.exchange();
    assert_eq!(two.doc("spec.md"), merged.replace("five", "V"));
    assert_eq!(
        two.doc("spec.from-home-pc.md"),
        merged.replace("five", "FIVE")
    );
    let kept = two.events("kept-both");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["file"], "spec.md");
    assert_eq!(kept[0]["beside"], "spec.from-home-pc.md");
    two.exchange();
    two.assert_equal();
    // A document gone there is not a wish to delete it here; one deleted here goes there.
    fs::remove_file(two.copy.join("spec.md")).unwrap();
    fs::remove_file(two.here.dir.join("spec.from-home-pc.md")).unwrap();
    two.exchange();
    two.assert_equal();
    assert!(two.copy.join("spec.md").is_file());
    assert!(!two.copy.join("spec.from-home-pc.md").exists());
    // Notes are added to on both sides, in one place.
    two.agent(&two.here.dir, &["note", "Here"]).unwrap();
    two.there(&["note", "There"]).unwrap();
    two.exchange();
    let notes = two.doc("notes.md");
    for note in ["- First", "- Here", "- There"] {
        assert_eq!(notes.matches(note).count(), 1, "{notes}");
    }
    two.assert_equal();
}

/// The agent linked a file of its worktree as a document: what the owner changes takes the link's
/// place, the linked file stays as it is, and the task's state goes there all the same.
#[cfg(unix)]
#[test]
fn a_linked_document_does_not_stop_the_task() {
    let two = Two::new("guest-link");
    let linked = two.checkout.join("docs/s.md");
    fs::write(&linked, "Theirs\n").unwrap();
    std::os::unix::fs::symlink(&linked, two.copy.join("spec.md")).unwrap();
    two.exchange();
    assert_eq!(two.doc("spec.md"), "Theirs\n");

    fs::write(two.here.dir.join("spec.md"), "Ours\n").unwrap();
    two.agent(&two.here.dir, &["step", "add", "Three"]).unwrap();
    two.exchange();
    assert_eq!(two.doc_there("spec.md"), "Ours\n");
    assert_eq!(fs::read_to_string(&linked).unwrap(), "Theirs\n");
    two.exchange();
    two.assert_equal();

    // A link here names a file of this machine: neither side's version is touched.
    fs::remove_file(two.here.dir.join("spec.md")).unwrap();
    std::os::unix::fs::symlink(two.here.dir.join("task.json"), two.here.dir.join("spec.md"))
        .unwrap();
    two.agent(&two.here.dir, &["step", "add", "Four"]).unwrap();
    two.exchange();
    assert_eq!(two.doc_there("spec.md"), "Ours\n");
    assert_eq!(two.task(), two.task_there());
}

/// A spec's path as an agent on Windows writes it is the same path here.
#[test]
fn a_windows_path_is_a_path_here() {
    let two = Two::new("guest-windows-path");
    let entry = json!({
        "at": 1, "actor": "claude builder", "stage": "in-progress",
        "args": ["spec", "docs\\specs\\x.md"]
    });
    fs::create_dir_all(two.checkout.join("docs/specs")).unwrap();
    fs::write(two.checkout.join("docs/specs/x.md"), "Spec\n").unwrap();
    fs::write(two.copy.join(guest::JOURNAL), format!("{entry}\n")).unwrap();
    two.exchange();
    assert_eq!(two.task()["docs"]["spec"], "../../../docs/specs/x.md");
    let mirrored = two.here.mirror.join("docs/specs/x.md");
    assert_eq!(fs::read_to_string(mirrored).unwrap(), "Spec\n");
}

/// A copy that is gone is put there once, whoever finds it gone, and wherever that stops: the next
/// exchange goes on with it, and what the agent does in it comes here.
#[test]
fn a_gone_copy_is_put_there_again() {
    for stop in 0.. {
        let two = Two::new("guest-again");
        two.there(&["step", "add", "Three"]).unwrap();
        two.exchange();
        fs::remove_dir_all(&two.copy).unwrap();
        two.left.set(stop);
        let whole = guest::place_again(&two.here, &two).is_ok();
        two.left.set(-1);
        if let Err(gone) = guest::exchange(&two.here, &two) {
            assert!(matches!(gone, Error::CopyGone { .. }), "{stop}: {gone}");
            guest::place_again(&two.here, &two).unwrap();
        }
        two.there(&["step", "add", "Four"]).unwrap();
        // One that found it gone too, and comes second, changes nothing.
        guest::place_again(&two.here, &two).unwrap();
        two.exchange();
        let steps = two.task()["steps"].clone();
        let steps: Vec<_> = steps
            .as_array()
            .unwrap()
            .iter()
            .map(|s| &s["text"])
            .collect();
        assert_eq!(steps, ["One", "Two", "Three", "Four"], "stopped at {stop}");
        two.assert_equal();
        if whole {
            assert!(stop > 3, "it was stopped nowhere");
            break;
        }
    }
}

/// What an earlier copy left under the same name, a linked document too, is not taken for the new
/// one's.
#[test]
#[cfg(unix)]
fn a_new_copy_has_nothing_of_the_old_one() {
    let two = Two::new("guest-leftover");
    let old = two.checkout.join("old.md");
    fs::write(&old, "Old\n").unwrap();
    fs::remove_file(two.copy.join("spec.md")).ok();
    std::os::unix::fs::symlink(&old, two.copy.join("spec.md")).unwrap();
    fs::write(two.here.dir.join("spec.md"), "Ours\n").unwrap();
    let here = Here {
        about: About {
            guest: "g-2".into(),
            ..two.here.about.clone()
        },
        ..two.here.clone()
    };
    guest::place(&here, "pc", &two, |_| Ok(())).unwrap();
    guest::exchange(&here, &two).unwrap();
    assert_eq!(two.doc("spec.md"), "Ours\n");
    assert_eq!(two.doc_there("spec.md"), "Ours\n");
    assert_eq!(fs::read_to_string(&old).unwrap(), "Old\n");
}

#[test]
fn a_broken_line_is_skipped() {
    let two = Two::new("guest-broken");
    let before = two.task();
    let entry = |args: Value| {
        json!({"at": 5, "actor": "claude builder\n<b>", "stage": "in-progress", "args": args})
            .to_string()
    };
    let text = [
        "not json".into(),
        String::new(),
        "{\"args\":7}".into(),
        entry(json!(["title", "Mine"])),
        entry(json!(["status", "nowhere"])),
        entry(json!(["spec", "../../../../etc/passwd.md"])),
        entry(json!(["spec", "/etc/passwd.md"])),
        entry(json!([])),
        entry(json!(["step", "1", "done"])),
        entry(json!(["blocked", "why"])),
        entry(json!(["finding", "open", "Real"])),
    ]
    .join("\n");
    fs::write(two.copy.join(guest::JOURNAL), text + "\n").unwrap();
    two.exchange();
    let mut after = two.task();
    assert_eq!(after["review"], json!([{"state": "open", "text": "Real"}]));
    assert_eq!(after["away"]["applied"], 11);
    let skipped = two.events("skipped");
    assert_eq!(
        skipped
            .iter()
            .map(|e| e["entry"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );
    assert_eq!(two.events("finding")[0]["actor"], "claude builder<b>");
    for key in ["review", "activity", "away"] {
        after[key] = before[key].clone();
    }
    assert_eq!(after, before);
    two.assert_equal();
}

/// A copy takes what its own sender says of it, and nothing outside it.
#[test]
fn a_copy_is_its_senders() {
    let two = Two::new("guest-sender");
    let bundle = |about: &About, place: bool, name: &str| {
        json!({
            "about": about, "place": place, "state": two.task(),
            "documents": [{
                "document": {"task": name}, "content": {"text": "x"}, "expected": null
            }]
        })
        .to_string()
        .into_bytes()
    };
    let mine = &two.here.about;
    let other = About {
        sender: "other".into(),
        ..mine.clone()
    };
    let late = About {
        guest: "g-0".into(),
        ..mine.clone()
    };
    let refused = |dir: &Path, bundle: &[u8]| {
        let before = files(&two.copy);
        guest::receive(dir, bundle).unwrap_err();
        assert_eq!(files(&two.copy), before);
    };
    refused(&two.copy, &bundle(&other, true, "a.md"));
    refused(&two.copy, &bundle(&late, false, "a.md"));
    for name in [
        "../a.md",
        "/a.md",
        "c:a.md",
        "a\\..\\b.md",
        "task.json",
        "guest.json",
        "NUL.md",
        ".git/config",
    ] {
        refused(&two.copy, &bundle(mine, false, name));
    }
    // Only the folder for guests: never one of that machine's own tasks.
    refused(&two.here.dir, &bundle(mine, true, "a.md"));
    guest::receive(&two.copy, &bundle(mine, false, "a.md")).unwrap();
    assert_eq!(two.doc_there("a.md"), "x");
    // Sent again, it starts from nothing.
    let again = About {
        guest: "g-2".into(),
        ..mine.clone()
    };
    two.there(&["step", "add", "Old"]).unwrap();
    guest::receive(&two.copy, &bundle(&again, true, "b.md")).unwrap();
    assert_eq!(files(&two.copy).into_keys().collect::<Vec<_>>(), ["b.md"]);
    assert!(!two.copy.join(guest::JOURNAL).exists());
    // And the folder that went is said to be gone, not taken for an empty task.
    fs::remove_dir_all(&two.copy).unwrap();
    assert!(matches!(
        guest::exchange(&two.here, &two),
        Err(Error::CopyGone { .. })
    ));
}

/// What the task is, said in a few lines.
#[derive(Clone, Debug, PartialEq)]
struct Model {
    stage: String,
    ready: bool,
    steps: Vec<(String, bool)>,
    findings: Vec<(String, String)>,
}

impl Model {
    fn of(task: &Value) -> Model {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let list = |v: &Value| v.as_array().unwrap().clone();
        Model {
            stage: text(&task["stage"]),
            ready: task["ready"] == true,
            steps: list(&task["steps"])
                .iter()
                .map(|s| (text(&s["text"]), s["done"] == true))
                .collect(),
            findings: list(&task["review"])
                .iter()
                .map(|f| (text(&f["text"]), text(&f["state"])))
                .collect(),
        }
    }

    fn apply(&mut self, seen: &str, step: Option<&str>, args: &[String]) {
        match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["status", stage] if self.stage == seen => self.stage = stage.into(),
            ["ready"] if self.stage == seen => self.ready = true,
            ["step", "add", text] => self.steps.push((text.into(), false)),
            ["step", _, state] => {
                let step = step.unwrap();
                if let Some(s) = self.steps.iter_mut().find(|s| s.0 == step) {
                    s.1 = state == "done";
                }
            }
            ["finding", state, text] => match self.findings.iter_mut().find(|f| f.0 == text) {
                Some(f) => f.1 = state.into(),
                None => self.findings.push((text.into(), state.into())),
            },
            _ => {}
        }
    }
}

/// Commands on both sides, documents changed on both sides, whole exchanges and cut ones.
#[test]
fn random_exchanges_match_the_model() {
    seeds::run(
        "glint-tasks",
        "guest::random_exchanges_match_the_model",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            let two = Two::new(&format!("guest-random-{}", rng.next_u64()));
            // Lines far enough apart for a merge: this machine changes the even ones.
            let page = |lines: &[String]| {
                lines
                    .iter()
                    .map(|l| format!("{l}\n-\n-\n-\n"))
                    .collect::<String>()
            };
            let mut spec = vec![String::new(); 6];
            fs::write(two.here.dir.join("spec.md"), page(&spec)).unwrap();
            two.exchange();
            let mut here = Model::of(&two.task());
            let mut there = here.clone();
            // What the agent did that is not known to be here: the stage it saw, the step, the command.
            let mut pending: Vec<(String, Option<String>, Vec<String>)> = Vec::new();
            let mut notes = vec!["- First".to_owned()];
            let mut log = Vec::new();
            let mut cuts = false;
            let stages = ["plan", "in-progress", "review", "done"];
            for n in 0..24 {
                match rng.below(9) {
                    kind @ 0..4 => {
                        let mut step = None;
                        let args = match kind {
                            0 => vec!["status", rng.pick(&stages).unwrap()]
                                .into_iter()
                                .map(str::to_owned)
                                .collect(),
                            1 => vec!["step".into(), "add".into(), format!("step {n}")],
                            2 if !there.steps.is_empty() => {
                                let i = rng.below(there.steps.len());
                                step = Some(there.steps[i].0.clone());
                                let state = if rng.chance(70) { "done" } else { "open" };
                                vec!["step".into(), (i + 1).to_string(), state.into()]
                            }
                            3 if rng.chance(50) => {
                                notes.push(format!("- note {n}"));
                                vec!["note".into(), format!("note {n}")]
                            }
                            3 => vec!["ready".into()],
                            _ => vec![
                                "finding".into(),
                                rng.pick(&["open", "fixed"]).unwrap().to_string(),
                                format!("finding {}", rng.below(3)),
                            ],
                        };
                        log.push(format!("there {args:?}"));
                        guest::command(&two.copy, &args, "claude builder").unwrap();
                        let seen = there.stage.clone();
                        there.apply(&seen, step.as_deref(), &args);
                        pending.push((seen, step, args));
                    }
                    4 => {
                        let stage = *rng.pick(&stages).unwrap();
                        log.push(format!("here {stage}"));
                        json::change(&two.here.dir, &Change::Stage(Stage::parse(stage).unwrap()))
                            .unwrap();
                        here.stage = stage.into();
                    }
                    5 => {
                        log.push("here steps".into());
                        here.steps.reverse();
                        if here.steps.len() > 2 {
                            here.steps.pop();
                        }
                        let steps = here.steps.clone();
                        json::update(&two.here.dir, |task| {
                            task["steps"] = steps
                                .iter()
                                .map(|(text, done)| json!({"text": text, "done": done}))
                                .collect();
                            Ok(())
                        })
                        .unwrap();
                    }
                    6 => {
                        let i = rng.below(3) * 2;
                        for (dir, i) in [(&two.here.dir, i), (&two.copy, i + 1)] {
                            if !rng.chance(70) {
                                continue;
                            }
                            log.push(format!("line {i} of spec.md = {n}"));
                            let text = fs::read_to_string(dir.join("spec.md")).unwrap();
                            let mut lines = text.lines().map(str::to_owned).collect::<Vec<_>>();
                            lines[i * 4] = n.to_string();
                            spec[i] = n.to_string();
                            fs::write(dir.join("spec.md"), lines.join("\n") + "\n").unwrap();
                        }
                        let note = format!("note here {n}");
                        two.agent(&two.here.dir, &["note", &note]).unwrap();
                        notes.push(format!("- {note}"));
                    }
                    _ => {
                        let cut = rng.chance(60).then(|| rng.below(24));
                        two.left.set(cut.map_or(-1, |n| i32::try_from(n).unwrap()));
                        let whole = guest::exchange(&two.here, &two).is_ok();
                        two.left.set(-1);
                        cuts |= !whole;
                        log.push(format!("exchange, whole: {whole}"));
                        // What the numbers say is here, is here once; the rest waits.
                        let applied = two.task()["away"]["applied"].as_u64().unwrap();
                        let total = fs::read_to_string(two.copy.join(guest::JOURNAL))
                            .unwrap_or_default()
                            .lines()
                            .count();
                        let left = total - usize::try_from(applied).unwrap();
                        let taken = pending.len().saturating_sub(left);
                        for (seen, step, args) in pending.drain(..taken) {
                            here.apply(&seen, step.as_deref(), &args);
                        }
                        let mut sent = here.clone();
                        for (seen, step, args) in &pending {
                            sent.apply(seen, step.as_deref(), args);
                        }
                        let now = Model::of(&two.task_there());
                        if whole || now == sent {
                            there = sent;
                        }
                        assert_eq!(now, there, "{log:#?}");
                    }
                }
                assert_eq!(Model::of(&two.task()), here, "{log:#?}");
                assert_eq!(Model::of(&two.task_there()), there, "{log:#?}");
            }
            for _ in 0..2 {
                two.exchange();
            }
            for (seen, step, args) in pending {
                here.apply(&seen, step.as_deref(), &args);
            }
            assert_eq!(Model::of(&two.task()), here, "{log:#?}");
            two.assert_equal();
            // After a cut one side may not know that the other has its lines, and both may change them
            // then: both versions are kept, and no line of either is lost.
            if two.events("kept-both").is_empty() {
                assert_eq!(two.doc("spec.md"), page(&spec), "{log:#?}");
            } else {
                assert!(cuts, "a conflict without a cut: {log:#?}");
                let versions = files(&two.here.dir)
                    .into_iter()
                    .filter(|(name, _)| name.starts_with("spec."))
                    .map(|(_, text)| text)
                    .collect::<Vec<_>>();
                for (i, line) in spec.iter().enumerate() {
                    let kept = versions
                        .iter()
                        .any(|text| text.lines().nth(i * 4) == Some(line.as_str()));
                    assert!(
                        kept,
                        "line {i} is {line} in none of {versions:#?}\n{log:#?}"
                    );
                }
            }
            let text = two.doc("notes.md");
            for note in notes {
                let count = text.lines().filter(|l| *l == note).count();
                assert_eq!(count, 1, "{note} in {text}\n{log:#?}");
            }
            fs::remove_dir_all(two.here.dir.ancestors().nth(5).unwrap()).unwrap();
        },
    );
}
