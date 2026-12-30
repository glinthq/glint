//! A profile's config folder reaches every process Glint starts for it, as the agent's own variable
//! (`CLAUDE_CONFIG_DIR` for Claude Code, `CODEX_HOME` for Codex); the default profile sets neither
//! and keeps an inherited one; Past Chats reads each profile's folder.
//!
//! Each stand-in CLI appends the variable it was given to a log of the test's own when it
//! starts. The stand-in Codex also answers `app-server`'s requests, a thread of its own per
//! `CODEX_HOME`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use glint_agent::auth::{self, Login, LoginMethod};
use glint_agent::history::{self, ChatFolder};
use glint_agent::one_shot::{Ask, OneShot};
use glint_agent::process::{Process, Signal, SpawnOptions};
use glint_agent::{Agent, Profile, Session, codex};

/// The folders this process inherits as `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, set once
/// before any test of this binary starts a program.
fn inherited() -> &'static (PathBuf, PathBuf) {
    static INHERITED: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    INHERITED.get_or_init(|| {
        let root = glint_platform::temp::run_dir("glint-agent-profiles-inherited");
        let claude = root.join("claude");
        let codex = root.join("codex");
        std::fs::create_dir_all(&claude).expect("claude");
        std::fs::create_dir_all(&codex).expect("codex");
        // SAFETY: set once, before any test of this binary starts a program or reads them.
        unsafe {
            std::env::set_var("CLAUDE_CONFIG_DIR", &claude);
            std::env::set_var("CODEX_HOME", &codex);
        }
        (claude, codex)
    })
}

/// A folder of its own for one test.
fn dir(name: &str) -> PathBuf {
    inherited();
    let dir = glint_platform::temp::run_dir("glint-agent-profiles").join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean");
    }
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).expect("script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// A stand-in Claude Code: notes its `CLAUDE_CONFIG_DIR`; `auth status` answers as the CLI does.
fn claude_cli(dir: &Path, log: &Path) -> PathBuf {
    let path = dir.join("claude");
    script(
        &path,
        &format!(
            "#!/bin/sh\n\
             echo \"${{CLAUDE_CONFIG_DIR-unset}}\" >> '{log}'\n\
             if [ \"$1 $2\" = 'auth status' ]; then echo '{{\"loggedIn\":true,\"email\":\"a@b.c\"}}'; fi\n\
             exit 0\n",
            log = log.display()
        ),
    );
    path
}

/// A stand-in Codex: notes its `CODEX_HOME`, and as `app-server` answers every request,
/// listing one thread named after that folder.
fn codex_cli(dir: &Path, log: &Path) -> PathBuf {
    let path = dir.join("codex");
    script(
        &path,
        &format!(
            r#"#!/bin/sh
echo "${{CODEX_HOME-unset}}" >> '{log}'
[ "$1" = app-server ] || exit 0
home=$(basename "${{CODEX_HOME:-none}}")
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"id":\([0-9]*\),.*/\1/p')
  [ -n "$id" ] || continue
  case "$line" in
    *thread/list*) printf '{{"id":%s,"result":{{"data":[{{"id":"t-%s","preview":"from %s","updatedAt":1000}}]}}}}\n' "$id" "$home" "$home" ;;
    *) printf '{{"id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done
"#,
            log = log.display()
        ),
    );
    path
}

/// The log's lines once it has `count` of them: each process notes itself as it starts.
fn lines(log: &Path, count: usize) -> Vec<String> {
    let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        if lines.len() >= count {
            return lines;
        }
        assert!(
            Instant::now() < deadline,
            "waited for {count} starts, the log has: {lines:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn profile(id: &str, agent: Agent, folder: PathBuf) -> Profile {
    Profile {
        id: id.into(),
        name: format!("{} · {id}", agent.label()),
        agent,
        folder,
        model: None,
    }
}

/// Starts every kind of process Glint runs for an agent, each once the one before noted itself,
/// and gives the folders they noted: a Claude chat, a one-shot request, a sign-in and `auth
/// status`, a Codex chat and Codex's history server. `claude` and `codex` are each agent's
/// profile (`None`: the default).
fn start_each(dir: &Path, claude: Option<&Profile>, codex: Option<&Profile>) -> Vec<String> {
    let log = dir.join("log");
    let claude_program = claude_cli(dir, &log).display().to_string();
    let codex_program = codex_cli(dir, &log).display().to_string();
    let options = SpawnOptions {
        program: claude_program.clone(),
        cwd: dir.to_path_buf(),
        profile: claude.cloned(),
        ..SpawnOptions::default()
    };
    let chat = Process::start(options, Signal::new());
    lines(&log, 1);
    let ask = Ask::new(Agent::Claude, &claude_program, dir.into(), "a diff".into());
    let ask = OneShot::start(ask.with_profile(claude.cloned()), Signal::new());
    lines(&log, 2);
    let method = LoginMethod::Claude;
    let login = Login::start_as(
        Agent::Claude,
        &claude_program,
        method,
        claude,
        Signal::new(),
    );
    lines(&log, 3);
    let status = auth::status_as(&claude_program, claude).expect("a status");
    assert!(status.logged_in);
    let mut session = Session::with_agent(Agent::Codex, dir, &codex_program);
    session.set_profile(codex.cloned());
    session.prepare();
    lines(&log, 5);
    let project = [ChatFolder::project(dir)];
    codex::history::try_list_folders_as(&codex_program, codex, &project, 10).expect("a list");
    drop((chat, ask, login, session));
    lines(&log, 6)
}

/// A Claude profile's chat, one-shot request, sign-in and `auth status` run with its folder as
/// `CLAUDE_CONFIG_DIR`; a Codex profile's chat and history server with its folder as `CODEX_HOME`.
/// For the default profile Glint sets neither: an inherited one stays.
#[test]
fn each_process_gets_its_accounts_folder() {
    let dir = dir("each-process");
    let work = profile("work", Agent::Claude, dir.join("claude-work"));
    let codex_work = profile("codex-work", Agent::Codex, dir.join("codex-work"));
    let (claude_home, codex_home) = inherited();
    for (name, claude, codex) in [
        ("work", Some(&work), Some(&codex_work)),
        ("default", None, None),
    ] {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).expect("a folder");
        let started = start_each(&dir, claude, codex);
        let claude = claude.map_or(claude_home, |profile| &profile.folder);
        let codex = codex.map_or(codex_home, |profile| &profile.folder);
        let expected = [claude, claude, claude, claude, codex, codex];
        assert_eq!(
            started,
            expected.map(|home| home.display().to_string()),
            "{name}"
        );
    }
}

/// A profile's folder that is not there yet is made on first use, and a look at who is signed in is
/// not one.
#[test]
fn a_missing_folder_is_made() {
    let dir = dir("missing");
    let data = dir.join("data");
    let folder = glint_agent::profile::folder_of(None, &data, "work");
    assert_eq!(folder, data.join("profiles").join("work"));
    let work = profile("work", Agent::Claude, folder.clone());
    let log = dir.join("log");
    let program = claude_cli(&dir, &log).display().to_string();
    assert!(auth::status_as(&program, Some(&work)).is_some());
    assert!(!folder.exists());
    let options = SpawnOptions {
        program,
        cwd: dir,
        profile: Some(work),
        ..SpawnOptions::default()
    };
    let chat = Process::start(options, Signal::new());
    lines(&log, 2);
    drop(chat);
    assert!(folder.is_dir());
}

/// Past Chats lists the transcripts of the default profile and of each Claude profile, and the
/// threads of each Codex profile, each knowing its profile.
#[test]
fn history_reads_each_profile() {
    let dir = dir("history");
    let project = dir.join("project");
    std::fs::create_dir_all(&project).expect("project");
    let folders = [ChatFolder::project(&project)];
    let work = profile("work", Agent::Claude, dir.join("claude-work"));
    let transcript = |config: &Path, id: &str, said: &str| {
        let projects = history::project_dir_of(
            Some(&profile("x", Agent::Claude, config.to_path_buf())),
            &project,
        )
        .expect("dir");
        std::fs::create_dir_all(&projects).expect("projects");
        let line = serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": said },
            "uuid": "u1",
        });
        std::fs::write(projects.join(format!("{id}.jsonl")), format!("{line}\n"))
            .expect("transcript");
    };
    transcript(&inherited().0, "default-chat", "asked by default");
    transcript(&work.folder, "work-chat", "asked at work");
    let listed = history::list_folders_of(std::slice::from_ref(&work), &folders, 10);
    let mut seen: Vec<(String, Option<String>)> = listed
        .iter()
        .map(|summary| (summary.id.clone(), summary.profile.clone()))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("default-chat".to_string(), None),
            ("work-chat".to_string(), Some("work".to_string())),
        ]
    );
    assert_eq!(
        history::project_dir_of(Some(&work), &project).map(|dir| dir.starts_with(&work.folder)),
        Some(true)
    );

    let log = dir.join("codex.log");
    let program = codex_cli(&dir, &log).display().to_string();
    let codex_work = profile("codex-work", Agent::Codex, dir.join("codex-work"));
    let threads = codex::history::list_folders_of(&program, &[codex_work], &folders, 10);
    let threads = threads.expect("a list");
    let mut seen: Vec<(String, Option<String>)> = threads
        .iter()
        .map(|summary| (summary.id.clone(), summary.profile.clone()))
        .collect();
    seen.sort();
    let default = inherited()
        .1
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        seen,
        [
            (format!("t-{default}"), None),
            ("t-codex-work".to_string(), Some("codex-work".to_string())),
        ]
    );
}
