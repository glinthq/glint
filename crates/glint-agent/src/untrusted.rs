//! What Claude Code is told in a folder the person has not trusted: a chat there runs none
//! of the folder's own code.
//!
//! A CLI started by another program shows no trust prompt, so in such a folder Claude Code ran the
//! folder's `.claude/settings.json` hooks, `env` and `apiKeyHelper` and its `.mcp.json` servers.
//! Checked against Claude Code 2.1.332 in throwaway folders:
//!
//! - `--setting-sources user` leaves out every setting the folder supplies, shared and local,
//!   with its `.mcp.json`, skills, agents, commands and saved workflows; the person's own
//!   user-level setup, and flag settings (`--settings`), stay.
//! - It also leaves out the person's own local-scope MCP servers (`claude mcp add`'s default
//!   scope), which Claude Code keeps in the person's `~/.claude.json`, not in the folder. They
//!   are passed back with `--mcp-config` ([`local_mcp_servers`]), in a file only the person can
//!   read: their `env` and `headers` often hold tokens, and any local user can read another's
//!   command line.
//! - `--setting-sources user,local` would bring those back but also loads the folder's own
//!   `.claude/settings.local.json`, which a downloaded folder can carry; `--safe-mode` drops the
//!   person's own setup too and still ran the folder's `apiKeyHelper`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use glint_platform::Platform;
use serde_json::{Value, json};

use crate::paths::strip_verbatim;

/// What a CLI is started with in a folder the person has not trusted.
#[derive(Debug, Default)]
pub struct UntrustedStart {
    /// Added after its other arguments.
    pub args: Vec<String>,
    /// Files made for this start, to remove once the CLI has ended.
    pub files: Vec<PathBuf>,
}

/// What Claude Code is started with in `folder` when the person has not trusted it. Reads the
/// person's `~/.claude.json` and may write a file: not on the UI thread.
pub fn claude_start(folder: &Path, env: &[(String, String)]) -> UntrustedStart {
    let mut start = UntrustedStart {
        args: vec!["--setting-sources".to_owned(), "user".to_owned()],
        files: Vec::new(),
    };
    let servers = config_file(env)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|config| local_mcp_servers(&config, folder, Platform::native()));
    if let Some(servers) = servers {
        let servers = json!({ "mcpServers": servers }).to_string();
        match write_private(&private_dir(), "mcp", "json", &servers) {
            Ok(file) => {
                start.args.push("--mcp-config".to_owned());
                start.args.push(file.to_string_lossy().into_owned());
                start.files.push(file);
            }
            Err(error) => log::warn!("agent: the person's MCP servers stay out: {error}"),
        }
    }
    start
}

/// The person's own local-scope MCP servers for `folder` in `config` (their `~/.claude.json`):
/// `projects[<key>].mcpServers`, keyed as Claude Code 2.1.332 keys a project
/// (`getProjectPathForConfig`): by [`project_root`], spelled by [`config_key`]. `None` when
/// there are none.
pub fn local_mcp_servers(config: &Value, folder: &Path, platform: Platform) -> Option<Value> {
    let key = config_key(&project_root(folder), platform);
    config
        .get("projects")?
        .get(key.as_str())?
        .get("mcpServers")
        .filter(|servers| {
            servers
                .as_object()
                .is_some_and(|servers| !servers.is_empty())
        })
        .cloned()
}

/// The folder Claude Code keys a project by: the git repository's root (the nearest folder
/// above with a `.git`), the main repository's for a linked worktree, else the folder itself,
/// as the system resolves it.
fn project_root(folder: &Path) -> PathBuf {
    let folder = canonical(folder);
    let Some(top) = folder.ancestors().find(|dir| dir.join(".git").exists()) else {
        return folder;
    };
    main_of_linked_worktree(top).unwrap_or_else(|| top.to_path_buf())
}

/// The main repository's root of the linked worktree at `top` (a bare repository's own
/// folder): its `.git` file names `<common>/worktrees/<id>`, whose `commondir` names the common
/// `.git`. Only when that record lies in the repository's `worktrees` and names `top` back, so
/// a folder's `.git` cannot claim another repository's entry.
fn main_of_linked_worktree(top: &Path) -> Option<PathBuf> {
    let dot_git = top.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let record = top.join(text.lines().next()?.strip_prefix("gitdir:")?.trim());
    let back = std::fs::read_to_string(record.join("gitdir")).ok()?;
    if canonical(&record.join(back.trim())) != canonical(&dot_git) {
        return None;
    }
    let common = std::fs::read_to_string(record.join("commondir")).ok()?;
    let common = canonical(&record.join(common.trim()));
    // The record is one of the repository's own: a folder cannot keep it itself.
    if canonical(record.parent()?) != common.join("worktrees") {
        return None;
    }
    if common.file_name()? == ".git" {
        return common.parent().map(Path::to_path_buf);
    }
    // A bare repository (`repo.git`) is keyed by its own folder.
    (!common.join(".git").exists()).then_some(common)
}

/// How Claude Code spells a project's key in `~/.claude.json` (`normalizePathForConfigKey`,
/// 2.1.332): the path as it is, and on Windows without the `\\?\` a resolved path carries,
/// with `/` between its folders (`C:/Users/me/proj`).
pub fn config_key(path: &Path, platform: Platform) -> String {
    let text = path.to_string_lossy();
    let plain = strip_verbatim(&text, platform);
    if platform.is_windows() {
        plain.replace('\\', "/")
    } else {
        plain.into_owned()
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The person's `~/.claude.json` (`$CLAUDE_CONFIG_DIR/.claude.json` when that is set), where Claude
/// Code keeps its user and local MCP servers. A profile's folder, in the variables `env` the CLI
/// starts with, wins over the app's own: the servers are that account's.
fn config_file(env: &[(String, String)]) -> Option<PathBuf> {
    let profile = env
        .iter()
        .find(|(name, value)| name == "CLAUDE_CONFIG_DIR" && !value.is_empty())
        .map(|(_, value)| std::ffi::OsString::from(value));
    match profile.or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty())) {
        Some(dir) => Some(PathBuf::from(dir).join(".claude.json")),
        None => dirs::home_dir().map(|home| home.join(".claude.json")),
    }
}

/// A folder for the servers' files, this run's own: on Linux the temporary folder is shared by
/// every account, and one of them may already own a folder of a fixed name.
fn private_dir() -> PathBuf {
    glint_platform::temp::run_dir("glint-claude-mcp")
}

/// Writes what Claude Code is told to a file of its own, for `--append-system-prompt-file`: it
/// can hold a project's memory, which is nobody else's to read.
pub(crate) fn instructions_file(text: &str) -> std::io::Result<PathBuf> {
    write_private(&private_dir(), "told", "md", text)
}

/// Writes `text` to a new file `<name>-….<extension>` in `dir` that only this account can read
/// (the folder too, on Unix; Windows keeps an account's temporary folder to itself).
fn write_private(dir: &Path, name: &str, extension: &str, text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        folder.mode(0o700);
        folder.create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    folder.create(dir)?;
    let file = dir.join(format!(
        "{name}-{}-{}.{extension}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(&file)?.write_all(text.as_bytes())?;
    Ok(file)
}

/// Removes the files of a CLI's start when dropped: with the thread that waits for the CLI.
#[derive(Debug, Default)]
pub(crate) struct Leftovers(pub(crate) Vec<PathBuf>);

impl Drop for Leftovers {
    fn drop(&mut self) {
        for file in &self.0 {
            if let Err(error) = std::fs::remove_file(file)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", file);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;

    /// Which entry of `~/.claude.json` each folder takes, checked against Claude Code 2.1.332
    /// (`findCanonicalGitRoot`): a folder of a repository takes the root's and not its own, a
    /// linked worktree (a chat's) its main repository's, a bare repository's worktree the bare
    /// folder's; a folder outside any repository takes its own exactly. Only what the repository
    /// says of its worktrees counts: a downloaded folder whose `.git` claims to be one of them does
    /// not get the servers.
    #[test]
    fn local_servers_are_found_as_claude_code_finds_them() {
        let root = Folder::new("local-servers");
        let root = canonical(&root);
        for dir in [
            "repo/.git/worktrees/fix",
            "repo/sub",
            "repo/.glint/worktrees/fix/src",
            "repo.git/worktrees/w1",
            "w1",
            "claims",
            "keeps/.own",
            "plain/sub",
        ] {
            std::fs::create_dir_all(root.join(dir)).expect(dir);
        }
        let at = |path: &str| root.join(path).display().to_string();
        for (file, text) in [
            ("repo/.git/worktrees/fix/commondir", "../..".to_owned()),
            (
                "repo/.git/worktrees/fix/gitdir",
                at("repo/.glint/worktrees/fix/.git"),
            ),
            (
                "repo/.glint/worktrees/fix/.git",
                format!("gitdir: {}", at("repo/.git/worktrees/fix")),
            ),
            ("repo.git/worktrees/w1/commondir", "../..".to_owned()),
            ("repo.git/worktrees/w1/gitdir", at("w1/.git")),
            (
                "w1/.git",
                format!("gitdir: {}", at("repo.git/worktrees/w1")),
            ),
            // Names another worktree's record, which does not name it back.
            (
                "claims/.git",
                format!("gitdir: {}", at("repo/.git/worktrees/fix")),
            ),
            // Keeps a record itself, which says it is the repository's.
            ("keeps/.git", "gitdir: .own".to_owned()),
            ("keeps/.own/commondir", at("repo/.git")),
            ("keeps/.own/gitdir", at("keeps/.git")),
        ] {
            std::fs::write(root.join(file), text + "\n").expect(file);
        }
        let mut projects = serde_json::Map::new();
        for folder in [
            "repo",
            "repo/sub",
            "repo/.glint/worktrees/fix",
            "repo.git",
            "w1",
            "claims",
            "keeps",
            "plain",
        ] {
            let key = config_key(&root.join(folder), Platform::native());
            projects.insert(
                key,
                json!({ "mcpServers": { folder: { "command": "db" } } }),
            );
        }
        let config = json!({ "projects": projects });
        for (folder, whose) in [
            ("repo", Some("repo")),
            ("repo/sub", Some("repo")),
            ("repo/.glint/worktrees/fix", Some("repo")),
            ("repo/.glint/worktrees/fix/src", Some("repo")),
            ("w1", Some("repo.git")),
            ("claims", Some("claims")),
            ("keeps", Some("keeps")),
            ("plain", Some("plain")),
            ("plain/sub", None),
        ] {
            let found = local_mcp_servers(&config, &root.join(folder), Platform::native());
            let whose = whose.map(|whose| json!({ whose: { "command": "db" } }));
            assert_eq!(found, whose, "{folder}");
        }
    }

    /// Claude Code writes a Windows key with `/` and without the `\\?\` of a resolved path.
    #[test]
    fn keys_are_spelled_as_claude_code_spells_them() {
        assert_eq!(
            config_key(Path::new(r"\\?\C:\Users\me\proj"), Platform::Windows),
            "C:/Users/me/proj"
        );
        assert_eq!(
            config_key(Path::new(r"C:\Users\me\proj"), Platform::Windows),
            "C:/Users/me/proj"
        );
        assert_eq!(
            config_key(Path::new("/Users/me/proj"), Platform::Mac),
            "/Users/me/proj"
        );
    }

    /// The servers of the account the chat runs under go to Claude Code in a file only the person
    /// can read, never on its command line: their `env` often holds a token. The file goes with the
    /// CLI's thread. Where there are none, no file is made.
    #[test]
    fn the_accounts_own_servers_are_passed_back_in_a_private_file() {
        let account = Folder::new("untrusted-account");
        let [with, without, empty] = ["with", "without", "empty"].map(|name| {
            let folder = account.join(name);
            std::fs::create_dir(&folder).expect("a folder");
            canonical(&folder)
        });
        let servers = json!({ "db": { "command": "db-mcp", "env": { "TOKEN": "secret" } } });
        let key = |folder: &Path| config_key(folder, Platform::native());
        let config = json!({ "projects": {
            key(&with): { "mcpServers": servers },
            key(&empty): { "mcpServers": {} },
        } });
        std::fs::write(account.join(".claude.json"), config.to_string()).expect("a config");
        let folder = account.display().to_string();
        let env = [("CLAUDE_CONFIG_DIR".to_owned(), folder)];

        let start = claude_start(&with, &env);
        let [file] = &start.files[..] else {
            panic!("one file: {start:?}")
        };
        let named = file.display().to_string();
        assert_eq!(
            start.args,
            ["--setting-sources", "user", "--mcp-config", &named]
        );
        let passed = std::fs::read_to_string(file).expect("the file");
        let passed: Value = serde_json::from_str(&passed).expect("JSON");
        assert_eq!(passed, json!({ "mcpServers": servers }));
        let (file, dir) = (file.clone(), file.parent().expect("its folder").to_owned());
        #[cfg(unix)]
        for (path, mode) in [(&file, 0o600), (&dir, 0o700)] {
            use std::os::unix::fs::PermissionsExt as _;
            let metadata = std::fs::metadata(path).expect("metadata");
            assert_eq!(metadata.permissions().mode() & 0o777, mode, "{path:?}");
        }
        drop(Leftovers(start.files));
        assert!(!file.exists());
        for folder in [without, empty] {
            let start = claude_start(&folder, &env);
            assert_eq!(start.args, ["--setting-sources", "user"], "{folder:?}");
            assert!(start.files.is_empty(), "{folder:?}");
        }
        std::fs::remove_dir(dir).expect("an empty folder");
    }
}
