//! A task made from an issue: its files, its link, and what an Update replaces.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use glint_tasks::issue::{
    Attached, Comment, Issue, Link, NotCopied, Now, Taken, find, record, safe_name, take, update,
};
use glint_tasks::{Config, Stage, json};

const SERVER: &str = "https://yt.example.com";

fn issue() -> Issue {
    Issue {
        server: SERVER.into(),
        id: "ADM-12".into(),
        entity: "2-1734".into(),
        url: format!("{SERVER}/issue/ADM-12"),
        title: "Orders list: [slow] after 500 rows".into(),
        description: "Scroll the list.\n\n## Steps\n\n1. Open Orders\n2. Scroll".into(),
        state: Some("In Progress".into()),
        reporter: "Dana Example".into(),
        created: 1_797_841_625_000,
        updated: 1_797_928_025_000,
        fields: vec![
            ("State".into(), "In Progress".into()),
            ("Notes".into(), "one\ntwo".into()),
        ],
        comments: vec![Comment {
            author: "Kim Example".into(),
            created: 1_797_841_700_000,
            text: "It is the totals row.".into(),
            limited: false,
        }],
        files: vec![file("shot.png")],
        ..Issue::default()
    }
}

fn file(name: &str) -> Attached {
    Attached {
        name: name.into(),
        size: 5,
        url: format!("{SERVER}/api/files/1?sign=x"),
        limited: false,
    }
}

/// Writes each file's index as its text.
fn fetch(index: usize, out: &mut dyn Write) -> Result<(), NotCopied> {
    out.write_all(format!("file {index}").as_bytes())
        .map_err(|e| NotCopied::Failed(e.to_string()))
}

fn made(project: &Path, issue: &Issue) -> (u32, PathBuf) {
    match take(project, &Config::legacy(), issue, &mut fetch).expect("taken") {
        Taken::Made(number, folder) => (number, folder),
        Taken::Already(number) => panic!("already task {number}"),
    }
}

fn read(folder: &Path, name: &str) -> String {
    fs::read_to_string(folder.join(name)).expect(name)
}

/// The names in `folder`, sorted.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn makes_a_task() {
    let project = super::common::temp("issue-makes-a-task");
    let (number, folder) = made(&project, &issue());
    assert_eq!(number, 1);

    let task = json::task(&folder);
    assert_eq!(task.problems, []);
    assert_eq!(task.fields.stage, Stage::Inbox);
    assert_eq!(
        task.title.as_deref(),
        Some("Orders list: [slow] after 500 rows")
    );
    // The issue's own headings stay in the description: they are not the task's sections.
    assert_eq!(
        read(&folder, "description.md"),
        "Scroll the list.\n\n## Steps\n\n1. Open Orders\n2. Scroll\n\nContext:\n\
         - https://yt.example.com/issue/ADM-12\n- youtrack.md\n"
    );
    assert_eq!(read(&folder, "youtrack/shot.png"), "file 0");

    let copy = read(&folder, "youtrack.md");
    let today = glint_tasks::format::today();
    assert!(
        copy.starts_with(&format!(
            "A copy of ADM-12 from YouTrack, taken {today}. Glint replaces this file on Update; \
             write in notes.md.\n"
        )),
        "{copy}"
    );
    for part in [
        "# ADM-12 Orders list: [slow] after 500 rows",
        "- Link: https://yt.example.com/issue/ADM-12",
        "- Reporter: Dana Example",
        "- State: In Progress",
        "- Notes: one\n  two",
        "1. Open Orders",
        "### Kim Example, 2026-12-21",
        "It is the totals row.",
        "- [shot.png](<youtrack/shot.png>), 5 B",
    ] {
        assert!(copy.contains(part), "no {part:?} in:\n{copy}");
    }

    let document = json::read(&folder).expect("task.json");
    assert_eq!(document["docs"]["youtrack"], "youtrack.md");
    let link = Link::of(&document).expect("link");
    assert_eq!(link.tracker, "youtrack");
    assert_eq!(link.server, SERVER);
    assert_eq!(link.entity, "2-1734");
    assert_eq!(link.state.as_deref(), Some("In Progress"));
    assert_eq!(link.seen, 1_797_928_025_000);
    assert!(!link.changed());
    // Nothing of the making is left beside the task.
    assert_eq!(
        names(&project.join("tasks")),
        [
            "001-orders-list-slow-after".to_owned(),
            "README.md".to_owned()
        ]
    );

    // The same issue again, also under a new id, is the same task.
    let mut moved = issue();
    moved.id = "WEB-3".into();
    assert_eq!(
        take(&project, &Config::legacy(), &moved, &mut fetch).expect("taken"),
        Taken::Already(1)
    );
    // The same entity on another server is another issue.
    let mut other = issue();
    other.server = "https://other.example.com".into();
    assert_eq!(made(&project, &other).0, 2);
}

#[test]
fn the_link_is_kept() {
    let project = super::common::temp("issue-link-kept");
    let (_, folder) = made(&project, &issue());
    json::update(&folder, |v| {
        v["issue"]["future"] = serde_json::json!({"x": 1});
        Ok(())
    })
    .expect("update");
    let before = json::read(&folder).expect("task.json")["issue"].clone();
    for args in [
        &["status", "plan"][..],
        &["ready"],
        &["step", "add", "First"],
        &["step", "1", "done"],
    ] {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        json::command(&folder, &args, "agent").expect("command");
    }
    json::change(&folder, &glint_tasks::Change::Stage(Stage::Review)).expect("change");
    let after = json::read(&folder).expect("task.json");
    assert_eq!(after["issue"], before);
    assert_eq!(after["docs"]["youtrack"], "youtrack.md");

    // What YouTrack says later changes the link only, and never the stage.
    let now = Now {
        id: "WEB-3".into(),
        url: format!("{SERVER}/issue/WEB-3"),
        state: Some("Fixed".into()),
        resolved: true,
        updated: 1_797_999_999_000,
    };
    record(&folder, SERVER, "2-1734", Some(&now)).expect("record");
    let document = json::read(&folder).expect("task.json");
    let link = Link::of(&document).expect("link");
    assert!(link.changed() && link.resolved);
    assert_eq!(link.id, "WEB-3");
    assert_eq!(document["stage"], "review");
    assert_eq!(document["issue"]["future"]["x"], 1);

    record(&folder, SERVER, "2-1734", None).expect("record");
    let document = json::read(&folder).expect("task.json");
    assert!(Link::of(&document).expect("link").gone);
    assert_eq!(document["stage"], "review");
    record(&folder, SERVER, "2-1734", Some(&now)).expect("record");
    assert!(json::read(&folder).expect("task.json")["issue"]["gone"].is_null());

    // Another issue's answer changes nothing.
    let before = fs::read(folder.join("task.json")).expect("task.json");
    record(&folder, SERVER, "2-9", None).expect("record");
    assert_eq!(
        fs::read(folder.join("task.json")).expect("task.json"),
        before
    );
    assert_eq!(
        find(&project.join("tasks"), SERVER, "2-1734"),
        Some(1),
        "found by its entity"
    );
}

#[test]
fn file_names_are_safe() {
    let project = super::common::temp("issue-file-names");
    let mut issue = issue();
    let names_there = [
        "../../x",
        "CON",
        "a:b",
        "one.txt",
        "one.txt",
        "ONE.txt",
        "..",
        r"..\..\y.txt",
        "nul.tar.gz",
        "tab\there.txt",
        ".hidden",
        "dots...",
    ];
    issue.files = names_there.iter().map(|n| file(n)).collect();
    let (_, folder) = made(&project, &issue);

    let files = folder.join("youtrack");
    let saved = names(&files);
    assert_eq!(saved.len(), names_there.len(), "{saved:?}");
    let mut texts: Vec<String> = saved
        .iter()
        .map(|name| fs::read_to_string(files.join(name)).expect("file"))
        .collect();
    texts.sort();
    let mut wanted: Vec<String> = (0..names_there.len())
        .map(|i| format!("file {i}"))
        .collect();
    wanted.sort();
    assert_eq!(texts, wanted, "each file is there with its own text");
    // Nothing came out of the folder.
    assert!(!project.join("x").exists() && !project.join("tasks").join("x").exists());

    for (name, safe) in [
        ("../../x", "x"),
        ("CON", "_CON"),
        ("con.txt", "_con.txt"),
        ("COM1.log", "_COM1.log"),
        ("common.txt", "common.txt"),
        ("a:b", "a-b"),
        ("..", "file"),
        ("", "file"),
        ("dots. .", "dots"),
        ("Отчёт за май.xlsx", "Отчёт за май.xlsx"),
    ] {
        assert_eq!(safe_name(name), safe, "{name:?}");
    }
    let long = format!("{}.png", "щ".repeat(300));
    let safe = safe_name(&long);
    assert!(safe.len() <= 180 && safe.ends_with("щ.png"), "{safe}");
}

/// Text and files of limited visibility never come into the project, only their number does. A
/// file that is too large or cut off is named, and no half of it is left.
#[test]
fn what_is_not_copied_is_counted_or_named() {
    let project = super::common::temp("issue-not-copied");
    let mut issue = issue();
    for text in ["The password is hunter2", "Only for the board"] {
        issue.comments.push(Comment {
            author: "Kim Example".into(),
            text: text.into(),
            limited: true,
            ..Comment::default()
        });
    }
    let limited = Attached {
        limited: true,
        ..file("salaries.xlsx")
    };
    issue.files = vec![
        file("shot.png"),
        file("video.mov"),
        limited,
        file("log.txt"),
    ];
    let mut fetch = |index: usize, out: &mut dyn Write| {
        out.write_all(b"half").expect("write");
        match index {
            0 => Ok(()),
            1 => Err(NotCopied::TooLarge(25 * 1024 * 1024)),
            3 => Err(NotCopied::Failed("the connection closed".into())),
            _ => panic!("the limited file was asked for"),
        }
    };
    take(&project, &Config::legacy(), &issue, &mut fetch).expect("taken");
    let folder = project.join("tasks").join("001-orders-list-slow-after");
    let copy = read(&folder, "youtrack.md");
    for said in [
        "It is the totals row.",
        "2 comments with limited visibility were not copied.",
        "1 file with limited visibility was not copied.",
        "- video.mov, 5 B: not copied, it is over 25 MB. https://",
        "- log.txt, 5 B: not copied, the download failed (the connection",
    ] {
        assert!(copy.contains(said), "{said:?} is not in\n{copy}");
    }
    for hidden in ["hunter2", "board", "salaries"] {
        assert!(!copy.contains(hidden), "{copy}");
    }
    assert_eq!(names(&folder.join("youtrack")), ["shot.png"]);
}

/// A download that fails during an Update takes nothing away: the file of the copy before
/// stays, and the copy says where it is from.
#[test]
fn update_keeps_a_file_that_does_not_come_again() {
    let project = super::common::temp("issue-update-failed");
    let mut issue = issue();
    let sized = |name: &str, size| Attached { size, ..file(name) };
    // `fetch` writes six bytes.
    issue.files = vec![sized("log.txt", 6), sized("log.txt", 6), sized("a.png", 6)];
    let (_, folder) = made(&project, &issue);
    let files = folder.join("youtrack");
    assert_eq!(names(&files), ["a.png", "log-2.txt", "log.txt"]);

    // The second log and the picture do not come; the picture is another one by now.
    issue.files[2].size = 7;
    issue.updated += 60_000;
    let mut some = |index: usize, out: &mut dyn Write| match index {
        0 => out
            .write_all(b"newer!")
            .map_err(|e| NotCopied::Failed(e.to_string())),
        _ => Err(NotCopied::Failed("503".into())),
    };
    assert_eq!(update(&folder, &issue, &mut some).expect("updated"), 2);
    assert_eq!(names(&files), ["log-2.txt", "log.txt"]);
    assert_eq!(read(&files, "log.txt"), "newer!");
    assert_eq!(read(&files, "log-2.txt"), "file 1");
    let copy = read(&folder, "youtrack.md");
    assert!(
        copy.contains(
            "(<youtrack/log-2.txt>), 6 B, from the copy before: the download failed now (503)"
        ),
        "{copy}"
    );
    assert!(copy.contains("- a.png, 7 B: not copied"), "{copy}");
}

#[test]
fn update_replaces_the_copy_alone() {
    let project = super::common::temp("issue-update");
    let (_, folder) = made(&project, &issue());
    fs::write(folder.join("description.md"), "Mine\n").expect("write");
    fs::write(folder.join("notes.md"), "## Decisions\n- Mine\n").expect("write");
    json::update(&folder, |v| {
        v["title"] = "Mine".into();
        v["stage"] = "in-progress".into();
        Ok(())
    })
    .expect("update");

    let mut newer = issue();
    newer.title = "Another title".into();
    newer.description = "Another text".into();
    newer.updated += 60_000;
    newer.files = vec![file("new.png")];
    update(&folder, &newer, &mut fetch).expect("updated");
    assert_eq!(read(&folder, "description.md"), "Mine\n");
    assert_eq!(read(&folder, "notes.md"), "## Decisions\n- Mine\n");
    let document = json::read(&folder).expect("task.json");
    assert_eq!(document["title"], "Mine");
    assert_eq!(document["stage"], "in-progress");
    assert!(!Link::of(&document).expect("link").changed());
    assert!(read(&folder, "youtrack.md").contains("Another text"));
    assert_eq!(names(&folder.join("youtrack")), ["new.png"]);

    newer.files.clear();
    update(&folder, &newer, &mut fetch).expect("updated");
    assert!(!folder.join("youtrack").exists());

    // Another issue cannot take the link over.
    newer.entity = "2-9".into();
    update(&folder, &newer, &mut fetch).unwrap_err();
    assert_eq!(names(&project.join("tasks")).len(), 2);
}
