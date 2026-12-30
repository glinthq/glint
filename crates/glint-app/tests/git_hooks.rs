//! Git's hooks find the person's tools. In a repository with husky, a push must not fail with
//! ".husky/pre-push: line 1: npm: command not found" when the same push from a terminal works.
//! An app started from Finder or the Dock has a bare `PATH`, so git in a trusted folder runs
//! with the login shell's.
#![cfg(unix)]

use std::ffi::OsString;

use glint_base::project::{git_options, use_program_path};
use glint_git_ui::git::ops;
use glint_project::git::{CommitOptions, GitPath, Repository};
use glint_tools::test_support::isolated_git_env;

use crate::common::Project;

/// Commit, Publish and Push run hooks that find `npm` where only the login shell's `PATH` has
/// it. In a folder nobody trusts no hook runs, and git is given no `PATH`.
#[test]
fn hooks_get_the_login_path_only_in_a_trusted_folder() {
    let project = Project::rust();
    project.commit();
    let remote = Project::new(&[]);
    remote.git(&["init", "-q", "--bare"]);
    let remote = remote.root().to_str().expect("a path in UTF-8");
    project.git(&["remote", "add", "origin", remote]);
    project.program(
        ".git/login/hook-npm",
        "#!/bin/sh\necho \"$1\" >> .git/ran\n",
    );
    for hook in ["pre-commit", "pre-push"] {
        let script = format!("#!/bin/sh\nhook-npm {hook}\n");
        project.program(&format!(".git/hooks/{hook}"), &script);
    }
    let own = std::env::var_os("PATH").unwrap_or_default();
    let mut login: OsString = project.path(".git/login").into();
    login.push(":");
    login.push(own);
    use_program_path(GitPath::new(move || login.clone()));

    let open = |trusted| {
        let mut options = git_options(trusted);
        options.env.extend(isolated_git_env());
        assert_eq!(options.path.is_some(), trusted);
        let found = Repository::discover_with(project.root(), options).expect("no error");
        found.expect("a repository")
    };
    let commit = |repo: &Repository, file: &str| {
        project.write(file, "new\n");
        repo.stage(&[file]).expect("staged");
        repo.commit(file, CommitOptions::default())
            .expect("a commit");
    };
    let trusted = open(true);
    commit(&trusted, "a.txt");
    ops::publish(&trusted).expect("published");
    commit(&trusted, "b.txt");
    ops::push(&trusted).expect("pushed");
    let ran = "pre-commit\npre-push\npre-commit\npre-push\n";
    assert_eq!(project.read(".git/ran"), ran);

    commit(&open(false), "c.txt");
    assert_eq!(
        project.read(".git/ran"),
        ran,
        "no hook of an untrusted folder"
    );
}
