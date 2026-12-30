//! Agent CLIs find the person's tools. An app started from Finder or the Dock has a bare
//! `PATH`; a Claude Code installed with npm is `#!/usr/bin/env node`, and an agent's
//! commands run the person's `npm` or `gh`. The app gives an agent's CLI the login shell's
//! `PATH` in a trusted folder (a linked worktree of a trusted project is trusted as that
//! project is), for no folder (a sign-in), and in the home folder, where a chat with no
//! folder works. In an untrusted folder it gets that `PATH` without its relative entries,
//! so the folder's own files cannot stand in for `node`.
//!
//! A folder of the test's own stands in for the login shell's `PATH`
//! (`use_program_path`), as Homebrew's and nvm's folders do on a typical machine, with relative
//! entries as some people's profiles have them.
#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use glint_agent::process::Signal;
use glint_base::persistence;
use glint_base::project::{agent_trusts, program_path, use_agent_trust, use_program_path};
use glint_project::git::GitPath;
use glint_tools::test_support::{TempDir, git, init_repo, write};

struct Setup {
    /// The test's "login" `PATH`, relative entries and all.
    login: OsString,
    /// The same without its relative entries.
    absolute: OsString,
    /// A trusted project with one commit.
    trusted: PathBuf,
    /// A folder the person has not trusted.
    untrusted: PathBuf,
}

fn setup() -> &'static Setup {
    static SETUP: OnceLock<Setup> = OnceLock::new();
    SETUP.get_or_init(|| {
        let dir = glint_platform::temp::run_dir("glint-app-agent-path");
        std::fs::create_dir_all(&dir).expect("dir");
        // SAFETY: set once, before any test reads them.
        unsafe {
            std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
            std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
            std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
        }
        let bin = dir.join("login-bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let own: Vec<PathBuf> =
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|entry| entry.is_absolute())
                .collect();
        let relative = [".", "node_modules/.bin", ""].map(PathBuf::from);
        let login = std::env::join_paths(
            std::iter::once(bin.clone())
                .chain(relative.iter().cloned())
                .chain(own.iter().cloned()),
        )
        .expect("joins");
        let absolute =
            std::env::join_paths(std::iter::once(bin).chain(own.iter().cloned())).expect("joins");
        let path = login.clone();
        use_program_path(GitPath::new(move || path.clone()));
        use_agent_trust();

        let trusted = dir.join("trusted");
        std::fs::create_dir_all(&trusted).expect("trusted");
        init_repo(&trusted).expect("init");
        write(&trusted, "README.md", "hello\n").expect("write");
        git(&trusted, &["add", "-A"]).expect("add");
        git(&trusted, &["commit", "-q", "-m", "init"]).expect("commit");
        persistence::trust_folder(&trusted).expect("trust");
        let untrusted = dir.join("untrusted");
        std::fs::create_dir_all(&untrusted).expect("untrusted");
        // The person's own local-scope MCP server for the untrusted folder (`claude mcp add`
        // there), kept in their `~/.claude.json`, not in the folder.
        let key = std::fs::canonicalize(&untrusted).expect("canonical");
        std::fs::create_dir_all(dir.join("claude")).expect("claude");
        std::fs::write(
            dir.join("claude").join(".claude.json"),
            serde_json::json!({ "projects": { key.to_string_lossy(): { "mcpServers": {
                "mydb": { "type": "stdio", "command": "/usr/local/bin/mydb-mcp",
                          "env": { "TOKEN": "secret" } }
            }}}})
            .to_string(),
        )
        .expect(".claude.json");
        Setup {
            login,
            absolute,
            trusted,
            untrusted,
        }
    })
}

/// The `PATH` a folder's agent gets, and whether it may run the folder's own configuration. An
/// untrusted folder's agent finds the person's tools (`node` for an npm CLI), but not through a
/// relative entry (`.`, `node_modules/.bin`, an empty one), which would name the folder's own
/// files.
#[test]
fn a_folders_trust_gives_its_path_and_whose_configuration_runs() {
    let setup = setup();
    let src = setup.trusted.join("src");
    std::fs::create_dir_all(&src).expect("src");
    // Where a chat with no folder works: the person's own folder, as a terminal's first.
    let home = std::env::home_dir().expect("a home folder");
    for (what, folder, path, its_configuration) in [
        ("trusted", &setup.trusted, &setup.login, true),
        ("inside it", &src, &setup.login, true),
        ("home", &home, &setup.login, true),
        ("untrusted", &setup.untrusted, &setup.absolute, false),
    ] {
        assert_eq!(program_path(Some(folder)).as_ref(), Some(path), "{what}");
        assert_eq!(agent_trusts(folder), its_configuration, "{what}");
    }
    // A sign-in and its status: no folder's files are involved.
    assert_eq!(program_path(None).as_ref(), Some(&setup.login));
}

/// A chat's worktree outside its project (`glint.agent.worktreeFolder`) is trusted as its
/// project is, for everything (its window's git, linters, `gh` and agents); a folder whose
/// `.git` only claims to be one is not.
#[test]
fn a_worktree_of_a_trusted_project_is_trusted_as_its_project_is() {
    let setup = setup();
    let outside = TempDir::new("agent-path-worktrees").expect("outside");
    let worktree = outside.path().join("fix");
    git(
        &setup.trusted,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "fix-agent-path",
            &worktree.to_string_lossy(),
        ],
    )
    .expect("worktree");
    assert!(persistence::is_trusted(&worktree));
    assert!(agent_trusts(&worktree));
    assert_eq!(program_path(Some(&worktree)), Some(setup.login.clone()));

    let forged = TempDir::new("agent-path-forged").expect("forged");
    let record = std::fs::canonicalize(setup.trusted.join(".git/worktrees/fix"))
        .expect("the worktree's record");
    write(
        forged.path(),
        ".git",
        &format!("gitdir: {}\n", record.display()),
    )
    .expect("write");
    assert!(!persistence::is_trusted(forged.path()));
    assert_eq!(
        program_path(Some(forged.path())),
        Some(setup.absolute.clone())
    );
}

/// The `PATH` and the arguments Claude Code is started with in `cwd`, as a chat starts it.
fn claude_in(cwd: &Path) -> (String, Vec<String>) {
    let dir = cwd.join(".glint-test-claude");
    std::fs::create_dir_all(&dir).expect("dir");
    let said = dir.join("said");
    let cli = dir.join("claude");
    std::fs::write(
        &cli,
        // Written whole, then renamed: a reader never sees it half written.
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$PATH\" \"$@\" > '{0}.tmp' && mv '{0}.tmp' '{0}'\n",
            said.display()
        ),
    )
    .expect("cli");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let _process = glint_agent::process::Process::start(
        glint_agent::process::SpawnOptions {
            program: cli.display().to_string(),
            cwd: cwd.to_path_buf(),
            ..Default::default()
        },
        Signal::new(),
    );
    until("Claude Code starts", || said.exists());
    let said = std::fs::read_to_string(&said).expect("what it said");
    let mut lines = said.lines().map(str::to_owned);
    (lines.next().expect("its PATH"), lines.collect())
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The app gives glint-agent its trust: Claude Code in an untrusted folder runs none of the
/// folder's own configuration (hooks, `env`, `apiKeyHelper`, `.mcp.json`) and gets the `PATH`
/// without its relative entries; in a trusted one it loads it and gets the login shell's `PATH`.
#[test]
fn claude_in_an_untrusted_folder_loads_only_the_persons_own_settings() {
    let setup = setup();
    let (path, args) = claude_in(&setup.untrusted);
    assert_eq!(path, setup.absolute.to_string_lossy());
    let line = args.join(" ");
    assert!(line.contains("--setting-sources user"), "{line}");
    // The person's own local-scope server is passed back, in a file only they can read:
    // its token is not on the command line, and the file goes once the CLI has ended.
    assert!(!line.contains("secret"), "{line}");
    let at = args.iter().position(|arg| arg == "--mcp-config");
    let file = PathBuf::from(&args[at.expect("--mcp-config") + 1]);
    until("the servers' file goes with the CLI", || !file.exists());

    let (path, args) = claude_in(&setup.trusted);
    assert_eq!(path, setup.login.to_string_lossy());
    let line = args.join(" ");
    assert!(!line.contains("--setting-sources"), "{line}");
}
