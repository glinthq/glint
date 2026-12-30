use glint_tasks::json::{read, update};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixture() -> PathBuf {
    let dir = glint_platform::temp::run_dir("json").join("001-task");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("task.json"),r#"{ "version":1,"number":1,"stage":"plan","title":"Task","future":{"x":true},"roles":{"planner":"a","future":5},"steps":[],"review":[],"docs":{},"activity":{"events":[],"seen":0},"chats":[],"position":2,"run":{} }"#).unwrap();
    dir
}
#[test]
fn round_trips_every_key() {
    let dir = fixture();
    let path = dir.join("task.json");
    let before = fs::read(&path).unwrap();
    update(&dir, |_| Ok(())).unwrap();
    assert_eq!(before, fs::read(&path).unwrap());
    update(&dir, |v| {
        v["roles"]["planner"] = json!("b");
        Ok(())
    })
    .unwrap();
    assert_eq!(read(&dir).unwrap()["roles"]["future"], 5);
}
#[test]
fn concurrent_writers_keep_both() {
    let dir = fixture();
    std::thread::scope(|s| {
        for key in ["left", "right"] {
            let d = &dir;
            s.spawn(move || {
                let mut seed = 19u32;
                let mut model = 0;
                for _ in 0..30 {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let delta = seed % 23;
                    model += delta;
                    update(d, |v| {
                        v[key] = json!(v[key].as_u64().unwrap_or_default() + u64::from(delta));
                        Ok(())
                    })
                    .unwrap();
                }
                assert_eq!(read(d).unwrap()[key], model);
            });
        }
    });
}
/// A chat is in its task from the moment it starts: its session once that is known, a new
/// session as the chat that goes on from it. Linked to another task it leaves this one.
/// Unlinked it goes with its whole chain, and does not come back when its session's id arrives
/// late.
#[test]
fn a_chats_sessions_and_links_are_kept_in_its_task() {
    let dir = fixture();
    let root = dir.parent().unwrap();
    let second = root.join("002-task");
    fs::create_dir_all(&second).unwrap();
    glint_tasks::json::create(&second, 2, "# Second", None).unwrap();
    let start = |chat| glint_tasks::json::start_chat(&dir, chat).unwrap();
    let session = |id: &str, session: &str| {
        glint_tasks::json::session(&dir, id, "codex", session).unwrap();
    };
    let chats = || read(&dir).unwrap()["chats"].as_array().unwrap().clone();

    let id = start(json!({"agent":"codex","role":"builder","title":"Build"}));
    assert!(chats()[0]["session"].is_null());
    session(&id, "one");
    session(&id, "two");
    let chain = chats();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0]["session"], "one");
    assert_eq!(chain[1]["session"], "two");
    assert_eq!(chain[1]["continues"], id);
    // One row for the whole chat, by its last session.
    let kept = read(&dir).unwrap();
    let rows = glint_tasks::json::chains(&kept);
    assert_eq!(rows, [(&chain[1], 2)]);

    let mut links = glint_tasks::Links::at(root.join("links"));
    links.use_folder(root.into());
    let rounds = glint_tasks::links::ReviewRounds {
        task: 1,
        sent_back: 2,
        sent_open: vec![],
    };
    links.set_rounds(1, Some(rounds.clone())).unwrap();
    assert_eq!(links.rounds(1), Some(&rounds));
    links.set_rounds(1, None).unwrap();
    assert_eq!(links.rounds(1), None);
    links.link("claude", "review", 1).unwrap();
    assert_eq!(chats().len(), 3);
    links.link("claude", "review", 2).unwrap();
    assert_eq!(links.task_of("claude", "review"), Some(2));
    assert_eq!(chats(), chain);

    links.unlink("codex", "two").unwrap();
    assert!(chats().is_empty());
    let kept = read(&dir).unwrap();
    for (agent, session, unlinked) in [
        ("codex", "one", true),
        ("codex", "two", true),
        ("claude", "two", false),
    ] {
        assert_eq!(
            glint_tasks::json::is_unlinked(&kept, agent, session),
            unlinked,
            "{agent} {session}"
        );
    }
    session(&start(json!({"agent":"codex"})), "two");
    assert!(chats().is_empty());
}
/// A drag writes the dragged card alone. Its place is between its neighbours in the column it
/// stands in now, and the cards of the other columns can stand anywhere.
#[test]
fn a_drag_writes_one_task() {
    for (card, column) in [
        // Up over the only card there, down under it, and between two.
        (3, vec![3, 2]),
        (2, vec![3, 2]),
        (1, vec![2, 1, 3]),
    ] {
        let root = glint_platform::temp::run_dir("json-drag").join(card.to_string());
        let folder = |number: u32| root.join(format!("00{number}-task"));
        for number in 1..=4 {
            fs::create_dir_all(folder(number)).unwrap();
            glint_tasks::json::create(&folder(number), number, "# Task", None).unwrap();
        }
        let texts = || [1, 2, 3, 4].map(|n| fs::read(folder(n).join("task.json")).unwrap());
        let before = texts();
        glint_tasks::json::place(&root, card, &column).unwrap();
        let mut stand = glint_tasks::json::places(&root);
        stand.retain(|number| column.contains(number));
        assert_eq!(stand, column, "{card}");
        let written = before.iter().zip(texts()).map(|(old, new)| *old != new);
        let written: Vec<bool> = written.collect();
        assert_eq!(written, [1, 2, 3, 4].map(|number| number == card), "{card}");
    }
}
/// Restore Tasks after `git clean -fdx`: every task comes back as it was last backed up, a
/// folder git still has is filled and keeps git's files, and a task made after the wipe retires
/// nobody's backup (the owner, 2026-12-18: only the person does).
#[test]
fn restore_brings_back_what_a_wipe_took() {
    let root = glint_platform::temp::run_dir("json-restore");
    let tasks = root.join("tasks");
    // The copies are Glint's own, apart from the project.
    glint_tasks::json::set_data_dir(root.join("data"));
    let folder = |name: &str| {
        let dir = tasks.join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    };
    let ready = |dir: &Path| glint_tasks::json::command(dir, &["ready".into()], "you").unwrap();
    let text = |path: PathBuf| fs::read_to_string(path).unwrap();

    let one = folder("001-one");
    glint_tasks::json::create(&one, 1, "# One", None).unwrap();
    fs::write(one.join("notes.md"), "keep").unwrap();
    ready(&one);
    let expected = text(one.join("task.json"));
    // Backed up before and after its conversion: only the newest backup counts.
    let converted = folder("002-converted");
    fs::write(converted.join("task.md"), "# Old").unwrap();
    fs::write(converted.join("attachment"), "old").unwrap();
    let links = glint_tasks::Links::at(root.join("links"));
    let config = glint_tasks::Config::legacy();
    glint_tasks::json::convert_project(&root, &config, &links).unwrap();
    fs::remove_file(converted.join("attachment")).unwrap();
    ready(&converted);
    let tracked = folder("003-tracked");
    glint_tasks::json::create(&tracked, 3, "# Three", None).unwrap();
    fs::write(tracked.join("spec.md"), "backed up").unwrap();
    ready(&tracked);
    let theirs = root.join("another/tasks/005-theirs");
    fs::create_dir_all(&theirs).unwrap();
    glint_tasks::json::create(&theirs, 5, "# Another project's", None).unwrap();
    ready(&theirs);

    fs::remove_dir_all(&tasks).unwrap();
    folder("003-tracked");
    fs::write(tracked.join("spec.md"), "tracked").unwrap();
    let new = folder("004-new");
    glint_tasks::json::create(&new, 4, "# New", None).unwrap();
    ready(&new);
    glint_tasks::json::restore(&tasks).unwrap();

    assert_eq!(text(one.join("task.json")), expected);
    assert_eq!(text(one.join("notes.md")), "keep");
    assert_eq!(text(converted.join("task.md.old")), "# Old");
    for gone in ["task.md", "attachment"] {
        assert!(!converted.join(gone).exists(), "{gone} came back");
    }
    assert_eq!(text(tracked.join("spec.md")), "tracked");
    assert!(tracked.join("notes.md").is_file());
    assert!(!tasks.join("005-theirs").exists(), "another project's");
    for dir in [&converted, &tracked, &new] {
        assert_eq!(read(dir).unwrap()["ready"], true, "{dir:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_lock_cannot_truncate_another_file() {
    let dir = fixture();
    let target = dir.join("keep");
    fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("task.json.lock")).unwrap();
    assert!(update(&dir, |_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "keep");
}

#[test]
fn legacy_handoff_cannot_export_or_remove_a_json_task() {
    let dir = fixture();
    let project = dir.parent().unwrap();
    let config = glint_tasks::Config {
        folder: "".into(),
        ..Default::default()
    };
    glint_tasks::files_to_take(project, 1, "task", glint_tasks::Stage::Plan, &config).unwrap_err();
    assert!(glint_tasks::release_main_copy(project, "001-task", &config).is_err());
    assert_eq!(read(&dir).unwrap()["stage"], "plan");
}

/// The task is written before its backup is taken, so a backup that fails must not report
/// the change as failed: an agent would run `Glint task` again and add the step twice.
#[test]
fn a_failed_backup_does_not_fail_the_write() {
    let dir = fixture();
    let blocked = dir.parent().unwrap().join("data-is-a-file");
    fs::write(&blocked, "not a folder").unwrap();
    glint_tasks::json::set_data_dir(blocked);
    glint_tasks::json::command(&dir, &["step".into(), "add".into(), "Build".into()], "you")
        .unwrap();
    assert_eq!(read(&dir).unwrap()["steps"][0]["text"], "Build");
}

/// A broken `task.json` is named with its line, once (serde says it again at the end), no agent
/// starts on it, and no change is written over it.
#[test]
fn a_broken_task_says_its_line_and_is_left_alone() {
    let dir = fixture();
    let broken = "{\n\"stage\": !}";
    fs::write(dir.join("task.json"), broken).unwrap();
    let file = glint_tasks::json::task(&dir);
    let said = file.problems[0].to_string();
    assert!(said.starts_with("task.json: line 2: "), "{said}");
    assert!(!said.contains(" at line "), "{said}");
    assert!(!file.fields.autostart);
    let done = glint_tasks::Change::Stage(glint_tasks::Stage::Done);
    glint_tasks::json::change(&dir, &done).unwrap_err();
    assert_eq!(fs::read_to_string(dir.join("task.json")).unwrap(), broken);
}

#[test]
fn stale_temp_does_not_block_a_retry() {
    let dir = fixture();
    fs::write(
        dir.join(format!("task.json.{}.tmp", std::process::id())),
        "{",
    )
    .unwrap();
    update(&dir, |v| {
        v["title"] = json!("retry");
        Ok(())
    })
    .unwrap();
    assert_eq!(read(&dir).unwrap()["title"], "retry");
}

#[test]
fn notes_and_moved_findings_keep_their_history() {
    let dir = glint_platform::temp::run_dir("notes-history").join("001-one");
    fs::create_dir_all(&dir).unwrap();
    glint_tasks::json::create(
        &dir,
        1,
        "# Task\n\n## Review\n- moved: Later (task 002)",
        None,
    )
    .unwrap();
    for text in ["one", "two"] {
        glint_tasks::json::command(&dir, &["note".into(), text.into()], "you").unwrap();
    }
    let notes = fs::read_to_string(dir.join("notes.md")).unwrap();
    assert_eq!(notes.matches("## Notes").count(), 1);
    glint_tasks::json::command(
        &dir,
        &["finding".into(), "open".into(), "Later".into()],
        "you",
    )
    .unwrap();
    let doc = read(&dir).unwrap();
    assert_eq!(doc["review"][0]["state"], "moved");
    assert_eq!(doc["review"][1]["state"], "open");
    assert!(doc["review"][1]["to"].is_null());
}

/// Glint's settings are JSON with comments and trailing commas, and `Glint task` finds the task in
/// the folder such a file names.
#[test]
fn a_commented_settings_file_names_the_folder() {
    let root = glint_platform::temp::run_dir("commented-settings");
    let dir = root.join("work/backlog/001-task");
    let tree = root.join(".glint/worktrees/001-task/src");
    for folder in [&dir, &tree] {
        fs::create_dir_all(folder).unwrap();
    }
    glint_tasks::json::create(&dir, 1, "# Task", None).unwrap();
    fs::write(
        root.join(".glint/settings.json"),
        "{\n  // where the tasks are\n  \"glint.work.folder\": \"work/backlog\",\n}\n",
    )
    .unwrap();
    assert_eq!(glint_tasks::json::locate(&tree).unwrap(), dir);
}

/// An agent in a sandbox writes the task but not Glint's own folder. Glint makes the missing backup
/// when it reads the task; a broken task never replaces a good backup, and a task somebody writes
/// now is left for the next read.
#[test]
fn a_missed_backup_is_made_later() {
    let root = glint_platform::temp::run_dir("missed-backup");
    let dir = root.join("tasks/001-task");
    fs::create_dir_all(&dir).unwrap();
    glint_tasks::json::set_data_dir(root.join("data"));
    glint_tasks::json::create(&dir, 1, "# Task", None).unwrap();
    assert!(
        !glint_tasks::json::catch_up_backup(&dir).unwrap(),
        "it has one"
    );

    let mut doc = read(&dir).unwrap();
    doc["title"] = json!("By the agent");
    let written = serde_json::to_vec_pretty(&doc).unwrap();
    fs::write(dir.join("task.json"), &written).unwrap();
    let lock = fs::File::open(dir.join("task.json.lock")).unwrap();
    lock.lock().unwrap();
    assert!(!glint_tasks::json::catch_up_backup(&dir).unwrap(), "in use");
    drop(lock);
    assert!(glint_tasks::json::catch_up_backup(&dir).unwrap());
    assert!(!glint_tasks::json::catch_up_backup(&dir).unwrap(), "once");

    fs::write(dir.join("task.json"), "{ broken").unwrap();
    glint_tasks::json::catch_up_backup(&dir).unwrap_err();
    fs::remove_dir_all(&dir).unwrap();
    glint_tasks::json::restore(&root.join("tasks")).unwrap();
    assert_eq!(fs::read(dir.join("task.json")).unwrap(), written);
}

/// The same session going on under another profile is the same chat; its record names the profile
/// it runs on now.
#[test]
fn a_session_that_changes_its_profile_stays_one_chat() {
    let dir = fixture();
    let id =
        glint_tasks::json::start_chat(&dir, json!({"agent":"claude","role":"builder"})).unwrap();
    for profile in ["work", "home"] {
        let now =
            glint_tasks::json::session_with_profile(&dir, &id, "claude", "s-1", Some(profile))
                .unwrap();
        assert_eq!(now, id);
    }
    let doc = read(&dir).unwrap();
    assert_eq!(doc["chats"].as_array().unwrap().len(), 1);
    assert_eq!(doc["chats"][0]["profile"], "home");

    // Another session is a chat of its own that goes on from it, on the profile it names.
    let session = glint_tasks::json::session_with_profile;
    let next = session(&dir, &id, "claude", "s-2", Some("work")).unwrap();
    let doc = read(&dir).unwrap();
    let last = doc["chats"].as_array().unwrap().last().unwrap();
    assert_eq!(last["id"], next);
    assert_eq!(last["continues"], id);
    assert_eq!(last["profile"], "work");
}
