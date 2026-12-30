//! Tests against real, throwaway repositories (isolated from the user's git config).

use super::*;
use crate::test_support::{
    TempDir, changed, changed_files, commit_all, git, git_options, git_status, init_repo, repo,
    repo_with,
};

/// The status with untracked files, in short.
fn status(repo: &Repository) -> Vec<String> {
    changed(&repo.status(StatusOptions::default()).expect("status"))
}

/// The commit `dir` is at.
fn head_of(dir: impl AsRef<Path>) -> String {
    git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// A repository whose merge stopped at `c.txt`: both branches changed it.
fn conflicted(label: &str) -> TempDir {
    let tmp = init_repo(label);
    tmp.write("c.txt", "base\n");
    commit_all(&tmp, "base");
    git(&tmp, &["switch", "-q", "-c", "other"]);
    tmp.write("c.txt", "other\n");
    commit_all(&tmp, "other");
    git(&tmp, &["switch", "-q", "main"]);
    tmp.write("c.txt", "main\n");
    commit_all(&tmp, "main");
    assert!(!git_status(&tmp, &["merge", "-q", "other"]), "no conflict");
    tmp
}

/// A repository that `git clone` made of `server` in `parent`.
fn clone_of(server: &TempDir, parent: &TempDir) -> PathBuf {
    let from = server.path().to_str().expect("utf8");
    git(parent, &["clone", "-q", from, "clone"]);
    parent.path().join("clone")
}

#[test]
fn a_repository_is_found_from_inside_and_through_a_worktree() {
    let tmp = init_repo("git-discover");
    let file = tmp.write("src/deep/file.rs", "a\n");
    commit_all(&tmp, "init");
    let dot_git = tmp.path().join(".git");
    let found = repo(file);
    assert_eq!(found.work_dir(), tmp.path());
    assert_eq!(found.git_dir(), dot_git);
    assert_eq!(found.common_dir(), dot_git);

    let beside = TempDir::new("git-discover-beside");
    let none = Repository::discover_with(&beside, git_options());
    assert!(none.expect("discover").is_none(), "no repository there");

    let wt = beside.path().join("wt");
    let path = wt.to_str().expect("utf8");
    git(&tmp, &["worktree", "add", "-q", "-b", "feature", path]);
    let linked = repo(&wt);
    assert_eq!(linked.work_dir(), wt);
    let own = linked.git_dir();
    assert!(own.ends_with(".git/worktrees/wt"), "{own:?}");
    let canonical = |path: &Path| std::fs::canonicalize(path).expect("canonical");
    assert_eq!(canonical(linked.common_dir()), canonical(&dot_git));
    let on_feature = Head::Branch {
        name: "feature".into(),
        oid: head_of(&tmp),
    };
    assert_eq!(linked.head().expect("head"), on_feature);
    let text = linked.head_text("src/deep/file.rs").expect("blob");
    assert_eq!(text.as_deref(), Some("a\n"));
}

#[test]
fn head_from_an_unborn_branch_to_a_detached_commit() {
    let tmp = init_repo("git-head");
    let repo = repo(&tmp);
    let head = || repo.head().expect("head");
    let index_text = || repo.index_text("a.txt").expect("read");
    let unborn = Head::Unborn {
        name: "main".into(),
    };
    assert_eq!(head(), unborn);
    // What works before the first commit.
    tmp.write("a.txt", "a\n");
    repo.stage_all().expect("stage all");
    assert_eq!(index_text().as_deref(), Some("a\n"));
    repo.unstage_all().expect("unstage all");
    assert_eq!(index_text(), None);
    assert_eq!(repo.upstream().expect("upstream"), None);
    assert!(repo.log(5).expect("log").is_empty());
    assert!(repo.branches().expect("branches").is_empty());
    let branch = repo.status(StatusOptions::default()).expect("status");
    assert_eq!(branch.branch.oid, None);
    assert_eq!(branch.branch.head.as_deref(), Some("main"));

    commit_all(&tmp, "one");
    let oid = head_of(&tmp);
    let on_main = Head::Branch {
        name: "main".into(),
        oid: oid.clone(),
    };
    assert_eq!(head(), on_main);
    git(&tmp, &["pack-refs", "--all"]);
    assert_eq!(head(), on_main, "the refs in one file");

    git(&tmp, &["switch", "-q", "--detach"]);
    assert_eq!(head(), Head::Detached { oid: oid.clone() });
    assert_eq!(head().label(), oid[..8]);
    assert_eq!(head().branch_name(), None);

    git(&tmp, &["switch", "-q", "-c", "feature/x"]);
    assert_eq!(head().branch_name(), Some("feature/x"));
    assert_eq!(head().label(), "feature/x");
    assert_eq!(repo.branches().expect("branches"), ["feature/x", "main"]);
}

#[test]
fn status_reports_every_kind() {
    let tmp = init_repo("git-status");
    tmp.write("modified.txt", "a\n");
    tmp.write("staged.txt", "a\n");
    tmp.write("to-rename.txt", "rename me please, I am long enough\n");
    let gone = tmp.write("deleted.txt", "x\n");
    tmp.write(".gitignore", "*.log\n");
    commit_all(&tmp, "init");

    tmp.write("modified.txt", "b\n");
    tmp.write("staged.txt", "b\n");
    git(&tmp, &["add", "staged.txt"]);
    git(&tmp, &["mv", "to-rename.txt", "renamed.txt"]);
    std::fs::remove_file(gone).expect("rm");
    tmp.write("new dir/untracked file.txt", "u\n");
    tmp.write("debug.log", "ignored\n");

    let repo = repo(&tmp);
    let tracked = [
        ".D deleted.txt",
        ".M modified.txt",
        "R. renamed.txt < to-rename.txt",
        "M. staged.txt",
    ];
    let more = |more: &[&'static str]| [&tracked, more].concat();
    let untracked = ".? new dir/untracked file.txt";
    assert_eq!(status(&repo), more(&[untracked]));
    for (untracked, ignored, listed) in [
        (true, true, more(&[untracked, ".! debug.log"])),
        (false, false, more(&[])),
    ] {
        let options = StatusOptions { untracked, ignored };
        let report = repo.status(options).expect("status");
        assert_eq!(changed(&report), listed, "{options:?}");
    }
}

#[test]
fn a_conflicted_file_until_it_is_resolved() {
    let tmp = conflicted("git-conflict");
    let repo = repo(&tmp);
    let report = repo.status(StatusOptions::default()).expect("status");
    assert_eq!(changed(&report), ["UU c.txt"]);
    let conflict = report.entries[0].conflict;
    assert_eq!(conflict, Some(ConflictKind::BothModified));
    // The index holds the three sides of it, and no text to compare with.
    let index_text = || repo.index_text("c.txt").expect("read");
    assert_eq!(index_text(), None);
    let ours = repo.head_text("c.txt").expect("read");
    assert_eq!(ours.as_deref(), Some("main\n"));

    tmp.write("c.txt", "resolved\n");
    repo.stage(&["c.txt"]).expect("stage");
    assert_eq!(index_text().as_deref(), Some("resolved\n"));
    assert_eq!(status(&repo), ["M. c.txt"]);
}

#[test]
fn upstream_ahead_behind() {
    let server = init_repo("git-upstream");
    server.write("a.txt", "1\n");
    commit_all(&server, "one");
    let parent = TempDir::new("git-upstream-clone");
    let clone = clone_of(&server, &parent);
    // Two commits here, one there.
    for file in ["b.txt", "c.txt"] {
        parent.write(&format!("clone/{file}"), "local\n");
        commit_all(&clone, file);
    }
    server.write("a.txt", "2\n");
    commit_all(&server, "remote");
    git(&clone, &["fetch", "-q"]);

    let cloned = repo(&clone);
    let upstream = Upstream {
        name: "origin/main".into(),
        ahead: 2,
        behind: 1,
    };
    assert_eq!(cloned.upstream().expect("upstream"), Some(upstream));
    let branch = cloned.status(StatusOptions::default()).expect("status");
    let branch = branch.branch;
    assert_eq!(branch.upstream.as_deref(), Some("origin/main"));
    assert_eq!((branch.ahead, branch.behind), (2, 1));

    let none = repo(&server).upstream().expect("no upstream is no error");
    assert_eq!(none, None);
}

#[test]
fn head_and_index_text_track_changes() {
    let tmp = init_repo("git-blobs");
    let repo = repo(&tmp);
    let head_text = |path: &str| repo.head_text(path).expect("read");
    let index_text = |path: &str| repo.index_text(path).expect("read");
    assert_eq!(head_text("f.txt"), None, "before the first commit");
    let file = tmp.write("f.txt", "v1\n");
    let deep = tmp.write("dir/g.txt", "g\n");
    commit_all(&tmp, "one");
    assert_eq!(head_text("f.txt").as_deref(), Some("v1\n"));
    assert_eq!(index_text("f.txt").as_deref(), Some("v1\n"));
    let whole_path = repo.head_text(deep).expect("read");
    assert_eq!(whole_path.as_deref(), Some("g\n"));
    assert_eq!(head_text("missing.txt"), None);
    assert_eq!(head_text("dir"), None, "a folder has no text");

    // One `git cat-file` answers for as long as the repository is open, and must see each change.
    tmp.write("f.txt", "v2\n");
    repo.stage(&["f.txt"]).expect("stage");
    assert_eq!(index_text("f.txt").as_deref(), Some("v2\n"));
    assert_eq!(head_text("f.txt").as_deref(), Some("v1\n"));
    let commit = repo.commit("two", CommitOptions::default());
    commit.expect("commit");
    assert_eq!(head_text("f.txt").as_deref(), Some("v2\n"));

    // The work tree may be spelled through a symlinked prefix (/var vs /private/var).
    let canonical = std::fs::canonicalize(file).expect("canonical");
    let text = repo.head_text(canonical).expect("read");
    assert_eq!(text.as_deref(), Some("v2\n"));

    for outside in ["../outside.txt", "/definitely/not/here.txt", "bad\nname"] {
        match repo.head_text(outside) {
            Err(GitError::InvalidPath(_) | GitError::Io(_)) => {}
            other => panic!("{outside:?}: {other:?}"),
        }
    }
}

#[test]
fn stage_unstage_commit_and_log() {
    let tmp = init_repo("git-commit");
    let repo = repo(&tmp);
    let commit = |message: &str, options| repo.commit(message, options);
    let plain = CommitOptions::default();
    let first_file = tmp.write("a.txt", "a\n");
    // Characters git would read as a pattern (Windows has no `*` in file names).
    let weird = if cfg!(windows) {
        "weird [name].txt"
    } else {
        "weird [name]*.txt"
    };
    tmp.write(weird, "w\n");
    let line = |state: &str| format!("{state} {weird}");
    repo.stage(&["a.txt", weird]).expect("stage");
    assert_eq!(status(&repo), ["A. a.txt", &line("A.")]);
    // Before the first commit too.
    repo.unstage(&[weird]).expect("unstage");
    assert_eq!(status(&repo), ["A. a.txt", &line(".?")]);

    match commit("  ", plain) {
        Err(GitError::InvalidArgument(_)) => {}
        other => panic!("{other:?}"),
    }
    let first = commit("first commit\n\nbody", plain).expect("commit");
    assert_eq!(repo.head().expect("head").oid(), Some(first.as_str()));
    repo.stage_all().expect("stage all");
    let second = commit("second", plain).expect("commit");

    std::fs::remove_file(first_file).expect("rm");
    repo.stage(&["a.txt"]).expect("stage");
    assert_eq!(status(&repo), ["D. a.txt"], "a deletion is staged");
    repo.unstage(&["a.txt"]).expect("unstage");
    assert_eq!(status(&repo), [".D a.txt"]);
    repo.stage_all().expect("stage all");
    repo.unstage_all().expect("unstage all");
    assert_eq!(status(&repo), [".D a.txt"]);

    // A long message reaches git whole, whatever its hooks write meanwhile.
    let body = "line of a very long commit message body\n".repeat(4_000);
    let amend = CommitOptions {
        amend: true,
        ..plain
    };
    let amended = commit(&format!("second (amended)\n\n{body}"), amend).expect("amend");
    assert_ne!(amended, second);
    let log = repo.log(10).expect("log");
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].oid, amended);
    assert!(amended.starts_with(&log[0].short_oid));
    assert_eq!(log[0].summary, "second (amended)");
    assert_eq!(log[0].body, body.trim_end());
    assert_eq!(log[1].summary, "first commit");
    assert_eq!(log[1].author_name, "Glint Test");
    assert_eq!(log[1].author_email, "glint@example.invalid");
    assert_eq!(log[1].time, 1_767_225_600);
    assert_eq!(repo.log(1).expect("log"), log[..1]);

    match commit("empty", plain) {
        Err(GitError::Command { .. }) => {}
        other => panic!("{other:?}"),
    }
    let allow_empty = CommitOptions {
        allow_empty: true,
        ..plain
    };
    commit("empty", allow_empty).expect("an empty commit asked for");
}

#[test]
fn missing_git_binary_is_reported() {
    let tmp = init_repo("git-missing");
    let options = GitOptions {
        git_binary: PathBuf::from("/nonexistent/git-binary"),
        ..git_options()
    };
    let repo = repo_with(&tmp, options);
    let status = repo.status(StatusOptions::default());
    assert!(matches!(status, Err(GitError::NotInstalled(_))));
    let text = repo.head_text("x");
    assert!(matches!(text, Err(GitError::NotInstalled(_))));
    repo.head().expect("read from the file");
}

/// What a folder brings with it runs nothing until the folder is trusted: not its hooks, nor its
/// filters, nor the programs its settings name.
#[cfg(unix)]
#[test]
fn an_untrusted_repository_runs_none_of_its_programs() {
    let tmp = init_repo("git-untrusted");
    let ran = |name: &str| tmp.path().join(".git").join(name).exists();
    let note = |name: &str| format!("touch '{}'", tmp.path().join(".git").join(name).display());
    let hook = format!("{}; exit 1", note("hook-ran"));
    tmp.script(".git/hooks/pre-commit", &hook);
    let filter = format!("{}; cat", note("filter-ran"));
    for driver in ["evil.clean", "evil.smudge", "dotted.name.clean"] {
        git(&tmp, &["config", &format!("filter.{driver}"), &filter]);
    }
    let named = [
        "core.fsmonitor",
        "core.hooksPath",
        "core.sshCommand",
        "credential.helper",
        "diff.external",
        "gpg.program",
        "gpg.ssh.program",
        "gpg.x509.program",
        "protocol.ext.allow",
    ];
    let attributes = "*.txt filter=evil\n*.md filter=dotted.name\n";
    tmp.write(".gitattributes", attributes);
    tmp.write("a.txt", "a\n");
    tmp.write("b.md", "b\n");

    let options = GitOptions {
        untrusted: true,
        ..git_options()
    };
    let untrusted = repo_with(&tmp, options);
    assert_eq!(untrusted.filter_drivers(), ["dotted.name", "evil"]);
    untrusted.stage_all().expect("stage");
    status(&untrusted);
    let commit = untrusted.commit("allowed", CommitOptions::default());
    commit.expect("no hook");
    assert!(!ran("hook-ran") && !ran("filter-ran"));
    for setting in named {
        git(&tmp, &["config", setting, "from-the-folder"]);
        let used = untrusted.run_text(["config", "--get", setting]);
        assert_ne!(used.expect(setting), "from-the-folder", "{setting}");
        git(&tmp, &["config", "--unset", setting]);
    }

    let trusted = repo(&tmp);
    tmp.write("a.txt", "changed\n");
    trusted.stage(&["a.txt"]).expect("stage");
    assert!(ran("filter-ran"));
    let refused = trusted.commit("blocked", CommitOptions::default());
    refused.unwrap_err();
    assert!(ran("hook-ran"));
}

/// What Windows gets as its hooks path works by a rule git follows on every system:
/// nothing lies below a file. So real git shows it here.
#[cfg(unix)]
#[test]
fn the_windows_hooks_path_turns_hooks_off() {
    let tmp = init_repo("git-untrusted-windows");
    tmp.script(".git/hooks/pre-commit", "exit 1");
    tmp.write("a.txt", "a\n");
    git(&tmp, &["add", "a.txt"]);
    let commit = ["commit", "-q", "-m", "message"];
    assert!(!git_status(&tmp, &commit), "the failing hook runs");
    let mut no_hooks = OsString::from("core.hooksPath=");
    no_hooks.push(no_hooks_path(Platform::Windows, repo(&tmp).git_dir()));
    let no_hooks = no_hooks.to_str().expect("utf8");
    assert!(no_hooks.ends_with(".git/HEAD"), "{no_hooks}");
    git(&tmp, &[&["-c", no_hooks], &commit[..]].concat());
}

#[test]
fn only_windows_paths_change_on_their_way_to_git() {
    let windows = |path| git_path_text(Platform::Windows, path);
    assert_eq!(windows(r"src\git\mod.rs"), "src/git/mod.rs");
    assert_eq!(windows("src/lib.rs"), "src/lib.rs");
    // Elsewhere a backslash is a character of the name.
    for platform in [Platform::Mac, Platform::Linux] {
        assert_eq!(git_path_text(platform, r"odd\name.txt"), r"odd\name.txt");
    }
}

#[test]
fn inherited_repository_variables_never_redirect_git() {
    // An IDE launched from a git hook (or a shell with GIT_DIR set) must still operate on
    // the discovered repository only.
    let tmp = init_repo("git-env");
    let decoy = init_repo("git-env-decoy");
    tmp.write("a.txt", "a\n");
    let mut options = git_options();
    for (key, value) in [
        ("GIT_DIR", decoy.path().join(".git")),
        ("GIT_INDEX_FILE", decoy.path().join("foreign-index")),
        ("GIT_WORK_TREE", decoy.path().to_path_buf()),
    ] {
        options.env.push((key.into(), value.into_os_string()));
    }
    let repo = repo_with(&tmp, options);
    repo.stage(&["a.txt"]).expect("stage");
    let commit = repo.commit("mine", CommitOptions::default());
    commit.expect("commit");
    let text = repo.head_text("a.txt").expect("read");
    assert_eq!(text.as_deref(), Some("a\n"));
    assert_eq!(repo.log(5).expect("log").len(), 1);
    assert!(!decoy.path().join("foreign-index").exists());
    let touched = git_status(&decoy, &["rev-parse", "--verify", "-q", "HEAD"]);
    assert!(!touched, "the decoy repository stays untouched");
}

#[test]
fn odd_file_names_reach_git_as_they_are() {
    let tmp = init_repo("git-paths");
    let mut names = vec!["üñí cödé.txt", "日本語/ファイル.rs"];
    // Windows has none of these characters in file names.
    if cfg!(unix) {
        names.extend(["with\nnewline.txt", "tab\tname.txt", r"odd\name.txt"]);
    }
    let write = |text: &str| {
        for name in &names {
            tmp.write(name, text);
        }
    };
    write("v1\n");
    commit_all(&tmp, "init");
    write("v2\n");
    let repo = repo(&tmp);
    let in_state = |state: &str| {
        let mut lines: Vec<_> = names.iter().map(|name| format!("{state} {name}")).collect();
        lines.sort();
        lines
    };
    let sorted = |mut lines: Vec<String>| {
        lines.sort();
        lines
    };
    assert_eq!(sorted(status(&repo)), in_state(".M"));
    let head = head_of(&tmp);
    for name in &names {
        let texts = (repo.head_text(name), repo.text_at(&head, Path::new(name)));
        match texts {
            (Ok(Some(text)), Ok(Some(at))) => assert_eq!((&*text, &*at), ("v1\n", "v1\n")),
            // `cat-file --batch` reads lines: a name of two cannot be asked for.
            (Err(GitError::InvalidPath(_)), Err(GitError::InvalidPath(_))) => {
                assert_eq!(*name, "with\nnewline.txt");
            }
            other => panic!("{name:?}: {other:?}"),
        }
    }
    repo.stage(&names).expect("stage");
    assert_eq!(sorted(status(&repo)), in_state("M."));
}

#[test]
fn commit_details_list_files_against_the_first_parent() {
    let tmp = init_repo("git-commit-details");
    let repo = repo(&tmp);
    tmp.write("src/lib.rs", "one\ntwo\nthree\nfour\nfive\nsix\n");
    tmp.write("old name.txt", "a\nb\nc\nd\ne\nf\ng\nh\n");
    let gone = tmp.write("gone.txt", "bye\n");
    commit_all(&tmp, "root commit");
    let root = repo.commit_details("HEAD").expect("root");
    assert_eq!((root.parents.len(), root.base()), (0, None));
    assert_eq!(root.body(), "");
    let files = ["A gone.txt +1 -0", "A old name.txt +8 -0"];
    assert_eq!(
        changed_files(&root.files),
        [&files[..], &["A src/lib.rs +6 -0"]].concat()
    );

    tmp.write("src/lib.rs", "one\nTWO\nthree\nfour\nfive\nsix\nseven\n");
    git(&tmp, &["mv", "old name.txt", "new name.txt"]);
    std::fs::remove_file(gone).expect("rm");
    tmp.write("logo.bin", "\0\u{1}\0");
    commit_all(&tmp, "Second: edits\n\nWhy it changed.\nMore.");
    let details = repo.commit_details("HEAD").expect("details");
    assert_eq!(details.info.summary, "Second: edits");
    assert_eq!(details.body(), "Why it changed.\nMore.");
    assert_eq!(details.parents, std::slice::from_ref(&root.info.oid));
    assert_eq!(details.info.author_name, "Glint Test");
    let date = &details.date;
    assert_eq!(date.len(), "2026-11-23 14:02".len(), "{date}");
    assert_eq!(
        changed_files(&details.files),
        [
            "D gone.txt +0 -1",
            "A logo.bin",
            "R new name.txt < old name.txt +0 -0",
            "M src/lib.rs +2 -1",
        ]
    );
    assert_eq!(details.line_totals(), (2, 2));

    // Both sides of a file, by revision.
    let text_at = |rev: &str, path: &str| repo.text_at(rev, Path::new(path)).expect("read");
    let base = details.base().expect("parent");
    let old = "one\ntwo\nthree\nfour\nfive\nsix\n";
    assert_eq!(text_at(base, "src/lib.rs").as_deref(), Some(old));
    let new = "one\nTWO\nthree\nfour\nfive\nsix\nseven\n";
    let oid = &details.info.oid;
    assert_eq!(text_at(oid, "src/lib.rs").as_deref(), Some(new));
    assert_eq!(text_at(oid, "gone.txt"), None);
    repo.text_at("--output=x", Path::new("a")).unwrap_err();
    repo.commit_details("-p").unwrap_err();
    repo.commit_details("does-not-exist").unwrap_err();

    // A merge shows what it brought in over the branch it was made on.
    git(&tmp, &["switch", "-q", "-c", "feature"]);
    tmp.write("feature.txt", "feature\n");
    commit_all(&tmp, "feature work");
    git(&tmp, &["switch", "-q", "main"]);
    tmp.write("main.txt", "main\n");
    commit_all(&tmp, "main work");
    git(&tmp, &["merge", "-q", "--no-ff", "-m", "Merge", "feature"]);
    let merge = repo.commit_details("HEAD").expect("merge");
    assert_eq!(merge.parents.len(), 2);
    assert_eq!(changed_files(&merge.files), ["A feature.txt +1 -0"]);
}

#[test]
fn refs_switch_create_and_detach() {
    // A "server" with main and feat/remote-only, cloned so origin/* exists.
    let server = init_repo("git-refs-server");
    server.write("a.txt", "a\n");
    commit_all(&server, "first");
    git(&server, &["branch", "feat/remote-only"]);
    let parent = TempDir::new("git-refs-clone");
    let clone = clone_of(&server, &parent);
    let file = parent.write("clone/b.txt", "b\n");
    commit_all(&clone, "Newest work");
    git(&clone, &["tag", "-a", "v1", "-m", "Release one"]);
    let repo = repo(&clone);
    let on = || repo.head().expect("head").label();

    let refs = repo.refs().expect("refs");
    let mut listed: Vec<_> = refs
        .iter()
        .map(|r| (r.kind, &*r.name, r.local_name(), &*r.subject, r.is_head))
        .collect();
    listed.sort_by_key(|(_, name, ..)| *name);
    // `origin/HEAD` is no branch.
    let far = "feat/remote-only";
    assert_eq!(
        listed,
        [
            (RefKind::Local, "main", "main", "Newest work", true),
            (
                RefKind::Remote,
                "origin/feat/remote-only",
                far,
                "first",
                false
            ),
            (RefKind::Remote, "origin/main", "main", "first", false),
            (RefKind::Tag, "v1", "v1", "Release one", false),
        ]
    );
    let main = refs.iter().find(|r| r.name == "main").expect("main");
    assert_eq!((&*main.author, main.time), ("Glint Test", 1_767_225_600));

    // A remote branch becomes a local one that tracks it.
    let remote = refs.iter().find(|r| r.local_name() == far).expect(far);
    let local = repo.switch_to_remote_branch(remote).expect("track");
    assert_eq!((&*local, &*on()), (far, far));
    let upstream = repo.upstream().expect("upstream").expect("tracks");
    assert_eq!(upstream.name, "origin/feat/remote-only");
    // Again: the local branch of that name is used.
    repo.switch_branch("main").expect("main");
    repo.switch_to_remote_branch(remote).expect("again");
    assert_eq!(on(), far);

    // New branches: from HEAD, and from another ref.
    repo.create_branch("feat/new", None).expect("create");
    assert_eq!(on(), "feat/new");
    assert!(!file.exists());
    let created = repo.create_branch("from-main", Some("main"));
    created.expect("create from");
    assert_eq!(on(), "from-main");
    assert!(file.exists(), "main's file is there");
    repo.create_branch("from-main", None).unwrap_err();
    assert!(repo.is_valid_branch_name("feat/NT-42"));
    for bad in ["bad name", "-x", "a..b", "x.lock", ""] {
        assert!(!repo.is_valid_branch_name(bad), "{bad:?}");
        assert!(repo.create_branch(bad, None).is_err(), "{bad:?}");
    }

    repo.checkout_detached("v1").expect("detach");
    let detached = Head::Detached {
        oid: head_of(&clone),
    };
    assert_eq!(repo.head().expect("head"), detached);
    repo.checkout_detached("--orphan").unwrap_err();

    // A conflicting local change makes git refuse, with its message.
    repo.switch_branch("main").expect("main");
    git(&clone, &["switch", "-q", "-c", "other"]);
    std::fs::write(&file, "other\n").expect("write");
    commit_all(&clone, "other b");
    std::fs::write(&file, "dirty\n").expect("write");
    match repo.switch_branch("main") {
        Err(GitError::Command { stderr, .. }) => assert!(stderr.contains("b.txt"), "{stderr}"),
        other => panic!("expected git's refusal, got {other:?}"),
    }
    assert_eq!(on(), "other");
}

/// The log a graph is drawn from: parents, the branches and tags on each commit, the
/// local date, children before parents, and the three scopes.
#[test]
fn the_graph_log_has_parents_refs_and_scopes() {
    let tmp = init_repo("git-graph");
    let commit = |file: &str, message: &str| {
        tmp.write(file, message);
        commit_all(&tmp, message);
    };
    commit("a.txt", "one");
    git(&tmp, &["tag", "v1"]);
    git(&tmp, &["switch", "-q", "-c", "feat"]);
    commit("b.txt", "two");
    git(&tmp, &["switch", "-q", "main"]);
    commit("c.txt", "three");
    let message = "Merge feat\n\nTwo lines\nof why.";
    git(&tmp, &["merge", "-q", "--no-ff", "feat", "-m", message]);
    // A branch that is not merged, and a remote that has `main`.
    git(&tmp, &["switch", "-q", "-c", "side", "v1"]);
    commit("d.txt", "four");
    git(&tmp, &["switch", "-q", "main"]);
    let remote = TempDir::new("git-graph-remote");
    git(&remote, &["init", "-q", "--bare", "-b", "main"]);
    let url = remote.path().to_str().expect("utf8");
    git(&tmp, &["remote", "add", "origin", url]);
    git(&tmp, &["push", "-q", "-u", "origin", "main"]);
    git(&tmp, &["remote", "set-head", "origin", "main"]);

    let repo = repo(&tmp);
    let read = |scope: LogScope| -> Result<Vec<CommitInfo>, GitError> {
        let log = repo.log_graph_reader(&scope, 0)?.read(10)?;
        for (ix, commit) in log.iter().enumerate() {
            for parent in &commit.parents {
                let at = log.iter().position(|c| c.oid == *parent);
                assert!(at.is_none_or(|at| at > ix), "a parent before its child");
            }
        }
        Ok(log)
    };
    // The branches and tags of each commit, the checked-out branch with a star.
    let shown = |log: &[CommitInfo]| -> Vec<String> {
        let lines = log.iter().map(|commit| {
            let refs = commit.refs.iter().map(|r| {
                let star = if r.is_head { "*" } else { "" };
                format!(" {:?}:{}{star}", r.kind, r.name)
            });
            let mut refs: Vec<String> = refs.collect();
            refs.sort();
            format!("{}{}", commit.summary, refs.concat())
        });
        let mut lines: Vec<String> = lines.collect();
        lines.sort();
        lines
    };

    // Auto on main: what is checked out and its upstream.
    let auto = read(LogScope::Auto).expect("log");
    // `origin/HEAD` is no branch.
    let merge = "Merge feat Local:main* Remote:origin/main";
    let old = ["one Tag:v1", "three", "two Local:feat"];
    assert_eq!(shown(&auto), [&[merge], &old[..]].concat());
    let by = |summary: &str| auto.iter().find(|c| c.summary == summary).expect("read");
    let merge = by("Merge feat");
    assert_eq!(auto[0], *merge, "the newest first");
    assert!(merge.refs[0].is_head, "the checked-out branch first");
    assert_eq!(merge.body, "Two lines\nof why.");
    assert_eq!(by("three").body, "");
    let parents = [&*by("three").oid, &*by("two").oid];
    assert_eq!(merge.parents, parents, "merged into, then merged");
    assert!(by("one").parents.is_empty());
    let date = &merge.date;
    assert_eq!(date.len(), "2026-01-01 00:00".len(), "{date}");
    // The plain log reads the same fields.
    assert_eq!(repo.log(1).expect("log")[0], *merge);

    // Everything, and one ref.
    let main = "Merge feat Local:main* Remote:origin/main";
    let side = "four Local:side";
    let all = read(LogScope::All).expect("log");
    assert_eq!(shown(&all), [&[main, side], &old[..]].concat());
    let one = read(LogScope::Ref("refs/heads/side".into())).expect("log");
    assert_eq!(shown(&one), [side, "one Tag:v1"]);
    for bad in ["side", "--all", "refs/heads/a b", "refs/heads/gone"] {
        assert!(read(LogScope::Ref(bad.into())).is_err(), "{bad:?}");
    }

    // Auto on a branch with no upstream: next to the remote's default branch.
    repo.switch_branch("side").expect("switch");
    let auto = read(LogScope::Auto).expect("log");
    let main = "Merge feat Local:main Remote:origin/main";
    let expected = [&[main, "four Local:side*"], &old[..]].concat();
    assert_eq!(shown(&auto), expected);
}

/// A branch compared with the one it left: its commits and what is not
/// committed yet (new files too) against where it branched, not what the base
/// got since; a branch as committed; renames; the text on each side.
#[test]
fn a_branch_is_compared_with_where_it_left_its_base() {
    let tmp = init_repo("git-compare");
    tmp.write("a.txt", "one\ntwo\n");
    tmp.write("old.txt", "keep me\nas I am\n");
    tmp.write("gone.txt", "bye\n");
    commit_all(&tmp, "init");
    let repo = repo(&tmp);
    assert_eq!(repo.default_base().unwrap().as_deref(), Some("main"));

    git(&tmp, &["switch", "-q", "-c", "feature"]);
    tmp.write("a.txt", "one\ntwo\nthree\n");
    git(&tmp, &["mv", "old.txt", "new.txt"]);
    git(&tmp, &["rm", "-q", "gone.txt"]);
    commit_all(&tmp, "feature work");
    // The base moves on: none of it is the branch's change.
    git(&tmp, &["switch", "-q", "main"]);
    tmp.write("main-only.txt", "x\n");
    commit_all(&tmp, "main moves on");
    git(&tmp, &["switch", "-q", "feature"]);
    // Not committed yet: an edit and a new file.
    tmp.write("a.txt", "one\n2\nthree\n");
    tmp.write("fresh.rs", "fn main() {}\n");

    let compare = |base: &str, target| repo.compare(base, &target);
    let texts = |comparison: &Comparison| -> Vec<(String, String)> {
        let files = comparison.files.iter();
        let texts = files.map(|file| repo.compare_texts(comparison, file).expect("texts"));
        texts.collect()
    };
    let pair = |old: &str, new: &str| (old.to_owned(), new.to_owned());
    let moved = "keep me\nas I am\n";
    let work = compare("main", CompareTarget::WorkTree).expect("compare");
    assert_eq!(
        changed_files(&work.files),
        [
            "M a.txt +2 -1",
            "A fresh.rs +1 -0",
            "D gone.txt +0 -1",
            "R new.txt < old.txt +0 -0",
        ]
    );
    assert_eq!(work.line_totals(), (3, 2));
    assert_eq!(
        texts(&work),
        [
            pair("one\ntwo\n", "one\n2\nthree\n"),
            pair("", "fn main() {}\n"),
            pair("bye\n", ""),
            pair(moved, moved),
        ]
    );

    // The branch as committed: no uncommitted edit, no untracked file.
    let feature = CompareTarget::Rev("feature".into());
    let committed = compare("main", feature).expect("compare");
    assert_eq!(
        changed_files(&committed.files),
        [
            "M a.txt +1 -0",
            "D gone.txt +0 -1",
            "R new.txt < old.txt +0 -0",
        ]
    );
    let first = &texts(&committed)[0];
    assert_eq!(*first, pair("one\ntwo\n", "one\ntwo\nthree\n"));

    let same = compare("main", CompareTarget::Rev("main".into()));
    assert!(same.expect("compare").files.is_empty());
    for no_revision in ["-x", "nope"] {
        compare(no_revision, CompareTarget::WorkTree).unwrap_err();
    }
}

#[test]
fn remote_urls() {
    let tmp = init_repo("git-remote-urls");
    let repo = repo(&tmp);
    assert_eq!(repo.remotes().expect("remotes"), []);
    let origin = "https://github.com/glinthq/glint.git";
    let fork = "git@github.com:someone/glint.git";
    git(&tmp, &["remote", "add", "origin", origin]);
    git(&tmp, &["remote", "add", "fork", fork]);
    for (name, url) in [
        ("origin", Some(origin)),
        ("fork", Some(fork)),
        ("upstream", None),
        // A name git would read as an option is no remote.
        ("--help", None),
        ("", None),
    ] {
        let read = repo.remote_url(name).expect("remote url");
        assert_eq!(read.as_deref(), url, "{name:?}");
    }
    let remote = |name: &str, url: &str| Remote {
        name: name.into(),
        url: url.into(),
    };
    let mut remotes = repo.remotes().expect("remotes");
    remotes.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(remotes, [remote("fork", fork), remote("origin", origin)]);
}

/// The person's `PATH` has what an app started from the Dock lacks: `npm` in a husky hook. Git is
/// looked up there, and hooks run with it. An untrusted folder keeps this process's own.
#[cfg(unix)]
#[test]
fn git_runs_with_the_path_it_is_given_unless_untrusted() {
    let tmp = init_repo("git-path");
    let login = TempDir::new("git-path-bin");
    let log = login.path().join("ran.log");
    let note = |name: &str| format!("echo {name} >> '{}'", log.display());
    login.script("bin/glint-hook-probe", &note("$1"));
    let given = |folder: &str, untrusted: bool| {
        let own = std::env::var_os("PATH").unwrap_or_default();
        let own = std::env::split_paths(&own);
        let path = std::iter::once(login.path().join(folder)).chain(own);
        let path = std::env::join_paths(path).expect("joins");
        let options = GitOptions {
            path: Some(GitPath::new(move || path.clone())),
            untrusted,
            ..git_options()
        };
        repo_with(&tmp, options)
    };
    for hook in ["pre-commit", "pre-push"] {
        let body = format!("glint-hook-probe {hook}");
        tmp.script(&format!(".git/hooks/{hook}"), &body);
    }
    let remote = TempDir::new("git-path-remote");
    git(&remote, &["init", "-q", "--bare"]);
    let url = remote.path().to_str().expect("utf8");
    git(&tmp, &["remote", "add", "origin", url]);
    tmp.write("a.txt", "a\n");
    git(&tmp, &["add", "a.txt"]);

    let plain = CommitOptions::default();
    let err = repo(&tmp).commit("blocked", plain).unwrap_err();
    assert!(err.to_string().contains("glint-hook-probe"), "{err}");
    let trusted = given("bin", false);
    trusted.commit("hooked", plain).expect("finds the program");
    let push = trusted.run(["push", "-q", "origin", "HEAD:refs/heads/main"]);
    push.expect("finds the program");
    assert_eq!(
        login.read("ran.log").as_deref(),
        Some("pre-commit\npre-push\n")
    );

    // A `git` of the folder's own would stand in for the real one.
    std::fs::remove_file(&log).expect("rm");
    login.script("git/git", &format!("{}; exit 1", note("git")));
    let status = given("git", false).status(StatusOptions::default());
    status.unwrap_err();
    assert_eq!(login.read("ran.log").as_deref(), Some("git\n"));
    let untrusted = given("git", true);
    untrusted.run(["status"]).expect("the real git");
    assert_eq!(login.read("ran.log").as_deref(), Some("git\n"));
}

/// `head` is the cheap read callers make on the UI thread (a chat's worktree coming back
/// after a restart). Where the refs are in one table (git 2.45 can keep them so), `HEAD` is a file
/// that says nothing and git is asked. It never asks for the `PATH`, which may wait seconds for
/// the login shell.
#[cfg(unix)]
#[test]
fn head_never_asks_for_the_path() {
    // Any git plays one that reads such a table: it answers for the repository beside.
    let refs = init_repo("git-head-refs");
    let answers = format!("cd '{}' && exec git \"$@\"", refs.path().display());
    let tmp = init_repo("git-head-reftable");
    tmp.write(".git/HEAD", "ref: refs/heads/.invalid\n");
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = asked.clone();
    let path = GitPath::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::env::var_os("PATH").unwrap_or_default()
    });
    let options = GitOptions {
        git_binary: tmp.script("git", &answers),
        path: Some(path),
        ..git_options()
    };
    let repo = repo_with(&tmp, options);
    let name = || "main".to_owned();
    let head = || repo.head().expect("head");
    assert_eq!(head(), Head::Unborn { name: name() });
    refs.write("a.txt", "a\n");
    commit_all(&refs, "first");
    let oid = head_of(&refs);
    let branch = Head::Branch {
        name: name(),
        oid: oid.clone(),
    };
    assert_eq!(head(), branch);
    git(&refs, &["switch", "-q", "--detach"]);
    assert_eq!(head(), Head::Detached { oid });

    let times = || asked.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(times(), 0, "head asked for the PATH");
    repo.status(StatusOptions::default()).expect("status");
    assert_eq!(times(), 1, "other git asks for it");
}
