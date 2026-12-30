//! The patches of a diff's hunks, given to git. Git runs in temp directories, isolated from the
//! user's configuration.

use glint_git_ui::diff::DiffModel;
use glint_git_ui::git::ops;
use glint_project::git::Repository;
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};

/// A hunk's patch stages that hunk alone, takes it out of the index again and takes it back
/// in the file: whatever ends the lines, whatever stands before and after it, and in a file
/// that was empty. No patch file stays in `.git`, also when git refuses the patch.
#[test]
fn a_hunks_patch_applies_alone() {
    // Lines alike: only the numbers of a hunk say where in them it goes.
    let alike = |first: &str, second: &str| {
        let same = |lines: usize| "same\n".repeat(lines);
        [&same(3), first, &same(6), second, &same(3)].concat()
    };
    // Each file as it was, with the first hunk alone, with the second alone, with both.
    let files: [(&str, [String; 4]); 5] = [
        (
            "lf.txt",
            [
                "a\nb\nc\nd\n",
                "a\nB\nc\nd\n",
                "a\nb\nc\nD\n",
                "a\nB\nc\nD\n",
            ]
            .map(String::from),
        ),
        (
            "crlf.txt",
            [
                "a\r\nb\r\nc\r\nd\r\n",
                "a\r\nB\r\nc\r\nd\r\n",
                "a\r\nb\r\nc\r\nD\r\n",
                "a\r\nB\r\nc\r\nD\r\n",
            ]
            .map(String::from),
        ),
        // Both ends of line, and none after the last one.
        (
            "mixed.txt",
            [
                "a\r\nb\nc\r\nd",
                "a\r\nB\nc\r\nd",
                "a\r\nb\nc\r\nD",
                "a\r\nB\nc\r\nD",
            ]
            .map(String::from),
        ),
        (
            "alike.txt",
            [
                alike("", ""),
                alike("new\nand more\n", ""),
                alike("", "last\n"),
                alike("new\nand more\n", "last\n"),
            ],
        ),
        ("empty.txt", ["", "x\n", "", "x\n"].map(String::from)),
    ];
    let dir = TempDir::new("review-hunks").expect("temp dir");
    let root = dir.path();
    init_repo(root).expect("init");
    git(root, &["config", "core.autocrlf", "false"]).expect("config");
    for (name, [base, ..]) in &files {
        write(root, name, base).expect("write");
    }
    git(root, &["add", "-A"]).expect("add");
    git(root, &["commit", "-q", "-m", "base"]).expect("commit");
    let repo = Repository::discover_with(root, git_options())
        .expect("discover")
        .expect("repo");
    let index = |name: &str| repo.index_text(name).expect("index").expect("text");
    for (name, [base, first, second, both]) in &files {
        let model = DiffModel::new(base, both);
        // What stays when a hunk is taken back is the other one.
        let hunks = [(first, second), (second, first)];
        let hunks = &hunks[..model.hunks().len()];
        assert_eq!(hunks.len(), if *name == "empty.txt" { 1 } else { 2 });
        for (ix, (alone, other)) in hunks.iter().enumerate() {
            let patch = model.hunk_patch(ix, name).expect("a patch");
            ops::stage_hunk(&repo, &root.join(name), &patch).expect("stage");
            assert_eq!(index(name), **alone, "{name}: hunk {ix} staged");
            ops::unstage_hunk(&repo, &root.join(name), &patch).expect("unstage");
            assert_eq!(index(name), *base, "{name}: hunk {ix} unstaged");
            write(root, name, both).expect("write");
            ops::revert_hunk(&repo, &root.join(name), &patch).expect("revert");
            let file = std::fs::read_to_string(root.join(name)).expect("read");
            assert_eq!(file, **other, "{name}: hunk {ix} reverted");
        }
    }
    // A hunk that is staged already is refused.
    let patch = DiffModel::new("a\nb\nc\nd\n", "a\nB\nc\nd\n").hunk_patch(0, "lf.txt");
    let patch = patch.expect("a patch");
    ops::stage_hunk(&repo, &root.join("lf.txt"), &patch).expect("stage");
    ops::stage_hunk(&repo, &root.join("lf.txt"), &patch).unwrap_err();

    let left: Vec<_> = std::fs::read_dir(repo.git_dir())
        .expect("git dir")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".patch"))
        .collect();
    assert_eq!(left, [""; 0]);
}

/// A file that is new or deleted is all one hunk, and goes into the index and out of it whole: a
/// patch cannot add a file git does not track, and would leave an empty one behind. Reverting it
/// removes the new file and brings the deleted one back.
#[test]
fn the_hunk_of_a_new_or_a_deleted_file_is_the_file() {
    let dir = TempDir::new("review-whole-hunks").expect("temp dir");
    let root = dir.path();
    init_repo(root).expect("init");
    write(root, "gone.txt", "old\n").expect("write");
    git(root, &["add", "-A"]).expect("add");
    git(root, &["commit", "-q", "-m", "base"]).expect("commit");
    std::fs::remove_file(root.join("gone.txt")).expect("remove");
    write(root, "new.txt", "one\ntwo\n").expect("write");
    let repo = Repository::discover_with(root, git_options())
        .expect("discover")
        .expect("repo");
    for (name, old, new, staged, unstaged) in [
        ("new.txt", "", "one\ntwo\n", "A  new.txt\n", "?? new.txt\n"),
        ("gone.txt", "old\n", "", "D  gone.txt\n", " D gone.txt\n"),
    ] {
        let status = || git(root, &["status", "--porcelain", "--", name]).expect("status");
        let patch = DiffModel::new(old, new).hunk_patch(0, name).expect("patch");
        let path = root.join(name);
        ops::stage_hunk(&repo, &path, &patch).expect("stage");
        assert_eq!(status(), staged);
        ops::unstage_hunk(&repo, &path, &patch).expect("unstage");
        assert_eq!(status(), unstaged);
        ops::revert_hunk(&repo, &path, &patch).expect("revert");
        assert_eq!(status(), "", "{name} reverted");
        assert_eq!(path.exists(), name == "gone.txt");
    }
}
