//! Where a new worktree's setup commands come from: Glint's own `glint.agent.worktreeSetup`, else
//! the file a project already carries for another tool, read as that tool reads it.
//!
//! The first source that is there, and only that one:
//!
//! 1. `glint.agent.worktreeSetup`: a list of commands, or `{"unix": […], "windows": […]}`.
//!    `[]` runs nothing and no file is read.
//! 2. Grok Build's `.cursor/worktrees.json`: `setup-worktree-unix` / `setup-worktree-windows`
//!    over `setup-worktree`; a list of commands, or a string naming a script relative to the
//!    file.
//! 3. Codex's `.codex/environments/environment.toml`: `[setup] script`, on macOS and Linux.
//! 4. Orca's `orca.yaml`: `scripts.setup`.
//! 5. T3 Code's `t3.json`: each of `scripts` with `"runOnWorktreeCreate": true`.
//! 6. Conductor's `conductor.json`: `scripts.setup`.
//!
//! Each file is read in the new worktree first (the committed copy), then in the project
//! folder (one git ignores). A file with no setup in it is not a source. A file that is
//! there but cannot be read is a failure that names it: nothing falls through to the next
//! source, which would run something the person did not write for this project.
//!
//! Cleanup before Remove Worktree comes from `glint.agent.worktreeCleanup`, else Orca's or
//! Conductor's `scripts.archive`, in the project folder only. Shared folders come from
//! Orca's `worktree.sharedDirectories`, else `glint.agent.worktreeSharedFolders`.

use std::path::{Path, PathBuf};

use glint_l10n::{Locale, tr};
use glint_platform::Platform;
use glint_platform::error::Shared;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// The settings key of the setup commands.
pub const SETUP_KEY: &str = "glint.agent.worktreeSetup";
/// The settings key of the cleanup commands.
pub const CLEANUP_KEY: &str = "glint.agent.worktreeCleanup";
/// The settings key of the shared folders.
pub const SHARED_FOLDERS_KEY: &str = "glint.agent.worktreeSharedFolders";

/// Grok Build's file.
pub const CURSOR_FILE: &str = ".cursor/worktrees.json";
/// Codex's file.
pub const CODEX_FILE: &str = ".codex/environments/environment.toml";
/// Orca's file.
pub const ORCA_FILE: &str = "orca.yaml";
/// T3 Code's file.
pub const T3_FILE: &str = "t3.json";
/// Conductor's file.
pub const CONDUCTOR_FILE: &str = "conductor.json";

/// `glint.agent.worktreeSetup` or `glint.agent.worktreeCleanup`: commands for every
/// system, or a list for each kind of system. A value of another shape is kept as
/// [`WorktreeCommands::Invalid`], so that it runs nothing rather than letting the next
/// source run (the settings' diagnostics name it: [`commands_problem`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeCommands {
    /// The same commands on every system.
    Commands(Vec<String>),
    /// `unix` on macOS and Linux, `windows` on Windows; a list left out is none.
    BySystem {
        /// For macOS and Linux.
        unix: Vec<String>,
        /// For Windows.
        windows: Vec<String>,
    },
    /// A value Glint cannot use: why.
    Invalid(CommandsError),
}

/// Why a value of `glint.agent.worktreeSetup` or `glint.agent.worktreeCleanup` cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandsError {
    /// Neither a list nor an object.
    #[error("expected a list of commands, or {{\"unix\": [...], \"windows\": [...]}}")]
    Kind,
    /// A system's commands are not a list.
    #[error("expected a list of commands")]
    NotAList,
    /// A command that is not a string.
    #[error("every command must be a string")]
    NotText,
    /// A key that is no system.
    #[error("unknown key `{0}`: use \"unix\" and \"windows\"")]
    UnknownKey(String),
}

impl WorktreeCommands {
    /// Reads a settings value; `Err` says why it cannot be used.
    pub fn from_value(value: &Value) -> Result<Self, CommandsError> {
        fn list(value: &Value) -> Result<Vec<String>, CommandsError> {
            let Value::Array(items) = value else {
                return Err(CommandsError::NotAList);
            };
            items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_owned)
                        .ok_or(CommandsError::NotText)
                })
                .collect()
        }
        match value {
            Value::Array(_) => list(value).map(WorktreeCommands::Commands),
            Value::Object(map) => {
                if let Some(other) = map.keys().find(|key| *key != "unix" && *key != "windows") {
                    return Err(CommandsError::UnknownKey(other.clone()));
                }
                let unix = map.get("unix").map(list).transpose()?.unwrap_or_default();
                let windows = map
                    .get("windows")
                    .map(list)
                    .transpose()?
                    .unwrap_or_default();
                Ok(WorktreeCommands::BySystem { unix, windows })
            }
            _ => Err(CommandsError::Kind),
        }
    }

    /// The commands for `platform`; `Err` for a value that cannot be used.
    pub fn for_platform(&self, platform: Platform) -> Result<&[String], &CommandsError> {
        match self {
            WorktreeCommands::Commands(commands) => Ok(commands),
            WorktreeCommands::BySystem { unix, windows } => {
                Ok(if platform.is_windows() { windows } else { unix })
            }
            WorktreeCommands::Invalid(why) => Err(why),
        }
    }

    fn to_value(&self) -> Value {
        match self {
            WorktreeCommands::Commands(commands) => Value::from(commands.clone()),
            WorktreeCommands::BySystem { unix, windows } => serde_json::json!({
                "unix": unix,
                "windows": windows,
            }),
            WorktreeCommands::Invalid(_) => Value::Null,
        }
    }
}

impl<'de> Deserialize<'de> for WorktreeCommands {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(WorktreeCommands::from_value(&value).unwrap_or_else(WorktreeCommands::Invalid))
    }
}

impl Serialize for WorktreeCommands {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl JsonSchema for WorktreeCommands {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "WorktreeCommands".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                { "type": "array", "items": { "type": "string" } },
                {
                    "type": "object",
                    "properties": {
                        "unix": { "type": "array", "items": { "type": "string" } },
                        "windows": { "type": "array", "items": { "type": "string" } }
                    },
                    "additionalProperties": false
                }
            ]
        })
    }
}

/// What is wrong with a value of `key` (`glint.agent.worktreeSetup` or
/// `glint.agent.worktreeCleanup`), for the settings' diagnostics; `None`: nothing.
pub fn commands_problem(key: &str, value: &Value) -> Option<String> {
    WorktreeCommands::from_value(value)
        .err()
        .map(|why| format!("`{key}`: {why}; nothing runs until it is fixed"))
}

/// Where a setup's (or a cleanup's) commands come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupFrom {
    /// A settings key (`glint.agent.worktreeSetup`).
    Settings(&'static str),
    /// Another tool's file: where it is, and its name as the step says it
    /// (`.cursor/worktrees.json`).
    File {
        /// The file.
        path: PathBuf,
        /// Its name relative to the folder it was found in.
        name: &'static str,
    },
}

impl SetupFrom {
    /// What the step says after "From ": the key, or the file's name.
    pub fn label(&self) -> &'static str {
        match self {
            SetupFrom::Settings(key) => key,
            SetupFrom::File { name, .. } => name,
        }
    }

    /// The file, when it is one: a click on its name opens it.
    pub fn path(&self) -> Option<&Path> {
        match self {
            SetupFrom::Settings(_) => None,
            SetupFrom::File { path, .. } => Some(path),
        }
    }
}

/// Commands to run in a worktree, and where they come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Where they were read.
    pub from: SetupFrom,
    /// Each runs as one command line, in order.
    pub commands: Vec<String>,
}

/// A source that is there but cannot be read: the setup fails with this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupError {
    /// Where it was.
    pub from: SetupFrom,
    /// Why, as the step says it: "Could not read .cursor/worktrees.json: …".
    pub message: String,
    /// The kind of failure, with the system's or the reader's own error.
    pub cause: Error,
}

/// What is wrong with a setup's source, in English, as the file's readers say it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The settings value cannot be used.
    #[error("{0}")]
    Settings(#[source] CommandsError),
    /// The file could not be read.
    #[error("{0}")]
    Read(#[source] Shared<std::io::Error>),
    /// It is not JSON.
    #[error("{0}")]
    Json(#[source] Shared<serde_json::Error>),
    /// It is not TOML.
    #[error("{}", .0.message())]
    Toml(#[source] Shared<toml::de::Error>),
    /// It is not YAML.
    #[error("{0}")]
    Yaml(#[source] Shared<yaml_serde::Error>),
    /// The whole file is something else than an object.
    #[error("expected an object")]
    NotAnObject,
    /// A command under this key is not a string.
    #[error("every command of \"{0}\" must be a string")]
    Command(String),
    /// This key is neither a list of commands nor a script's path.
    #[error("\"{0}\" must be a list of commands or a script's path")]
    Commands(String),
    /// This script is not a string.
    #[error("{0} must be a string")]
    Script(String),
    /// T3 Code's `scripts` is not a list.
    #[error("\"scripts\" must be a list")]
    Scripts,
    /// One of T3 Code's scripts for a new worktree runs nothing.
    #[error("a script that runs on worktree creation has no \"command\"")]
    NoCommand,
    /// Orca's shared folders are not a list.
    #[error("worktree.sharedDirectories is not a list")]
    SharedFolders,
}

impl SetupError {
    /// The file `name` at `path` cannot be read, said in `locale`.
    fn file(path: &Path, name: &'static str, cause: Error, locale: Locale) -> Self {
        SetupError {
            from: SetupFrom::File {
                path: path.to_path_buf(),
                name,
            },
            message: tr!(
                locale,
                "Could not read {file}: {problem}",
                file = name,
                problem = &cause
            ),
            cause,
        }
    }
}

/// The setup for a new worktree: `key` is `glint.agent.worktreeSetup` as the settings
/// read it, `folder` the chat's folder in the new worktree, `project` the project's
/// folder. `Ok(None)`: nothing to run. Reads files: never on the UI thread.
pub fn find_setup(
    key: Option<&WorktreeCommands>,
    folder: &Path,
    project: &Path,
    platform: Platform,
    locale: Locale,
) -> Result<Option<Setup>, SetupError> {
    if let Some(key) = key {
        return from_key(SETUP_KEY, key, platform);
    }
    let places = places(folder, project);
    type Reader = fn(&Path, &str, Platform) -> Result<Option<Vec<String>>, Error>;
    let mut readers: Vec<(&'static str, Reader)> = vec![(CURSOR_FILE, read_cursor)];
    // Codex runs its setup script on macOS and Linux only.
    if !platform.is_windows() {
        readers.push((CODEX_FILE, read_codex));
    }
    readers.push((ORCA_FILE, |_, text, _| read_orca(text, "setup")));
    readers.push((T3_FILE, read_t3));
    readers.push((CONDUCTOR_FILE, |_, text, _| read_conductor(text, "setup")));
    for (name, read) in readers {
        for place in &places {
            if let Some(setup) = read_file(place, name, platform, locale, read)? {
                return Ok(Some(setup));
            }
        }
    }
    Ok(None)
}

/// The cleanup before a worktree is removed: `key` is `glint.agent.worktreeCleanup`,
/// else Orca's or Conductor's `scripts.archive`, read in `project` only (the worktree is
/// about to go). `Ok(None)`: nothing to run. Reads files: never on the UI thread.
pub fn find_cleanup(
    key: Option<&WorktreeCommands>,
    project: &Path,
    platform: Platform,
    locale: Locale,
) -> Result<Option<Setup>, SetupError> {
    if let Some(key) = key {
        return from_key(CLEANUP_KEY, key, platform);
    }
    if let Some(setup) = read_file(project, ORCA_FILE, platform, locale, |_, text, _| {
        read_orca(text, "archive")
    })? {
        return Ok(Some(setup));
    }
    read_file(project, CONDUCTOR_FILE, platform, locale, |_, text, _| {
        read_conductor(text, "archive")
    })
}

/// The folders shared into a new worktree, relative to the repository: Orca's
/// `worktree.sharedDirectories` in `project`, else `key` (`glint.agent.worktreeSharedFolders`).
/// A broken `orca.yaml` fails with its name. Reads files: never on the UI thread.
pub fn shared_folders(
    key: &[String],
    project: &Path,
    locale: Locale,
) -> Result<Vec<PathBuf>, SetupError> {
    let path = project.join(ORCA_FILE);
    if path.is_file() {
        let failed = |cause| SetupError::file(&path, ORCA_FILE, cause, locale);
        let value = std::fs::read_to_string(&path)
            .map_err(|error| Error::Read(error.into()))
            .and_then(|text| yaml(without_bom(&text)))
            .map_err(failed)?;
        if let Some(folders) = value
            .get("worktree")
            .and_then(|w| w.get("sharedDirectories"))
        {
            let Some(folders) = folders.as_array() else {
                return Err(failed(Error::SharedFolders));
            };
            return Ok(folders
                .iter()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect());
        }
    }
    Ok(key.iter().map(PathBuf::from).collect())
}

fn from_key(
    key: &'static str,
    value: &WorktreeCommands,
    platform: Platform,
) -> Result<Option<Setup>, SetupError> {
    match value.for_platform(platform) {
        // `[]` turns setup off: no file is read.
        Ok([]) => Ok(None),
        Ok(commands) => Ok(Some(Setup {
            from: SetupFrom::Settings(key),
            commands: commands.to_vec(),
        })),
        Err(why) => Err(SetupError {
            from: SetupFrom::Settings(key),
            message: format!("{key}: {why}"),
            cause: Error::Settings(why.clone()),
        }),
    }
}

/// The worktree's folder first, then the project's (once when they are the same).
fn places(folder: &Path, project: &Path) -> Vec<PathBuf> {
    let mut places = vec![folder.to_path_buf()];
    if folder != project {
        places.push(project.to_path_buf());
    }
    places
}

/// Reads `name` in `place` with `read`: `Ok(None)` when it is not there or holds no setup.
fn read_file(
    place: &Path,
    name: &'static str,
    platform: Platform,
    locale: Locale,
    read: impl Fn(&Path, &str, Platform) -> Result<Option<Vec<String>>, Error>,
) -> Result<Option<Setup>, SetupError> {
    let path = place.join(name);
    if !path.is_file() {
        return Ok(None);
    }
    let commands = std::fs::read_to_string(&path)
        .map_err(|error| Error::Read(error.into()))
        .and_then(|text| read(&path, without_bom(&text), platform))
        .map_err(|cause| SetupError::file(&path, name, cause, locale))?;
    Ok(commands
        .filter(|commands| !commands.is_empty())
        .map(|commands| Setup {
            from: SetupFrom::File { path, name },
            commands,
        }))
}

/// `text` without the byte order mark a Windows editor may save a file with.
fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// `.cursor/worktrees.json`, as Grok Build reads it.
fn read_cursor(path: &Path, text: &str, platform: Platform) -> Result<Option<Vec<String>>, Error> {
    let Value::Object(map) = json(text)? else {
        return Err(Error::NotAnObject);
    };
    let own = if platform.is_windows() {
        "setup-worktree-windows"
    } else {
        "setup-worktree-unix"
    };
    let Some((key, value)) = [own, "setup-worktree"]
        .into_iter()
        .find_map(|key| map.get(key).map(|value| (key, value)))
    else {
        return Ok(None);
    };
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| Error::Command(key.to_owned()))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        // A script, relative to the file's folder, run as one command.
        Value::String(script) => {
            let folder = path.parent().unwrap_or(Path::new("."));
            let script = folder.join(script);
            Ok(Some(vec![quote(&script.to_string_lossy(), platform)]))
        }
        _ => Err(Error::Commands(key.to_owned())),
    }
}

/// A path as one word of the system's command line.
fn quote(path: &str, platform: Platform) -> String {
    if platform.is_windows() {
        format!("\"{path}\"")
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// `.codex/environments/environment.toml`: `[setup] script`.
fn read_codex(_: &Path, text: &str, _: Platform) -> Result<Option<Vec<String>>, Error> {
    let value: toml::Value = toml::from_str(text).map_err(|error| Error::Toml(error.into()))?;
    let Some(script) = value.get("setup").and_then(|setup| setup.get("script")) else {
        return Ok(None);
    };
    let Some(script) = script.as_str() else {
        return Err(Error::Script("[setup] script".to_owned()));
    };
    Ok(nonblank(script))
}

fn json(text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(|error| Error::Json(error.into()))
}

fn yaml(text: &str) -> Result<Value, Error> {
    yaml_serde::from_str(text).map_err(|error| Error::Yaml(error.into()))
}

/// `orca.yaml`: `scripts.<which>` (`setup`, `archive`), a string run as one script.
fn read_orca(text: &str, which: &str) -> Result<Option<Vec<String>>, Error> {
    script_of(&yaml(text)?, which)
}

/// `conductor.json`: `scripts.<which>`, a string run as one script.
fn read_conductor(text: &str, which: &str) -> Result<Option<Vec<String>>, Error> {
    script_of(&json(text)?, which)
}

fn script_of(value: &Value, which: &str) -> Result<Option<Vec<String>>, Error> {
    let Some(script) = value.get("scripts").and_then(|scripts| scripts.get(which)) else {
        return Ok(None);
    };
    match script {
        Value::Null => Ok(None),
        Value::String(script) => Ok(nonblank(script)),
        _ => Err(Error::Script(format!("scripts.{which}"))),
    }
}

/// `t3.json`: each entry of `scripts` with `"runOnWorktreeCreate": true`, its `command`.
fn read_t3(_: &Path, text: &str, _: Platform) -> Result<Option<Vec<String>>, Error> {
    let value = json(text)?;
    let Some(scripts) = value.get("scripts") else {
        return Ok(None);
    };
    let scripts = scripts.as_array().ok_or(Error::Scripts)?;
    let mut commands = Vec::new();
    for script in scripts {
        if script.get("runOnWorktreeCreate").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        match script.get("command").and_then(Value::as_str) {
            Some(command) if !command.trim().is_empty() => commands.push(command.to_owned()),
            _ => return Err(Error::NoCommand),
        }
    }
    Ok(Some(commands))
}

fn nonblank(script: &str) -> Option<Vec<String>> {
    (!script.trim().is_empty()).then(|| vec![script.to_owned()])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::TempDir;

    const UNIX: Platform = Platform::Linux;

    /// What sets up `worktree` of `project` in `dir`, on `platform` with the key's `value`.
    fn find(
        dir: &TempDir,
        value: Option<Value>,
        platform: Platform,
    ) -> Result<Option<Setup>, SetupError> {
        let key = value.map(|value| WorktreeCommands::from_value(&value).expect("commands"));
        let [worktree, project] = ["worktree", "project"].map(|name| dir.path().join(name));
        find_setup(key.as_ref(), &worktree, &project, platform, Locale::En)
    }

    /// Where the commands come from, and what they are.
    fn found(setup: Result<Option<Setup>, SetupError>) -> (&'static str, Vec<String>) {
        let setup = setup.expect("read").expect("a setup");
        (setup.from.label(), setup.commands)
    }

    /// The key, then each tool's file, in the worktree before the project.
    #[test]
    fn the_first_source_there_is_runs() {
        let dir = TempDir::new("setup-order");
        let files = [
            (CURSOR_FILE, r#"{ "setup-worktree": ["IT"] }"#),
            (CODEX_FILE, "[setup]\nscript = \"IT\"\n"),
            (ORCA_FILE, "scripts:\n  setup: IT\n"),
            (
                T3_FILE,
                r#"{ "scripts": [{ "name": "a", "command": "IT", "runOnWorktreeCreate": true }] }"#,
            ),
            (CONDUCTOR_FILE, r#"{ "scripts": { "setup": "IT" } }"#),
        ];
        let places = files.map(|(file, text)| {
            ["worktree", "project"].map(|folder| {
                let path = dir.write(&format!("{folder}/{file}"), &text.replace("IT", folder));
                (file, folder, path)
            })
        });
        let own = json!(["npm ci", "cp \"$ROOT_WORKTREE_PATH/.env\" .env"]);
        let (from, commands) = found(find(&dir, Some(own.clone()), UNIX));
        assert_eq!((from, json!(commands)), (SETUP_KEY, own));
        for (platform, command) in [(Platform::Mac, "make"), (Platform::Windows, "nmake")] {
            let own = json!({ "unix": ["make"], "windows": ["nmake"] });
            let (_, commands) = found(find(&dir, Some(own), platform));
            assert_eq!(commands, [command]);
        }
        // An empty list is a wish too: nothing runs.
        assert_eq!(find(&dir, Some(json!([])), UNIX), Ok(None));
        for (file, folder, path) in places.into_iter().flatten() {
            let setup = find(&dir, None, UNIX);
            let from = setup
                .as_ref()
                .ok()
                .and_then(|setup| setup.as_ref()?.from.path());
            assert_eq!(from, Some(path.as_path()));
            assert_eq!(found(setup), (file, vec![folder.to_owned()]));
            std::fs::remove_file(path).expect("remove");
        }
        assert_eq!(find(&dir, None, UNIX), Ok(None));

        // Codex's script is for a Unix shell.
        dir.write(
            &format!("project/{CODEX_FILE}"),
            "[setup]\nscript = \"make\"\n",
        );
        assert_eq!(found(find(&dir, None, Platform::Mac)).0, CODEX_FILE);
        assert_eq!(find(&dir, None, Platform::Windows), Ok(None));
        // A file that sets nothing up leaves it to the next.
        let dir = TempDir::new("setup-none");
        dir.write(
            &format!("project/{ORCA_FILE}"),
            "defaultTabs:\n  - terminal\n",
        );
        let dev = r#"{ "scripts": [{ "name": "dev", "command": "bun dev" }] }"#;
        dir.write(&format!("project/{T3_FILE}"), dev);
        dir.write(&format!("project/{CONDUCTOR_FILE}"), files[4].1);
        assert_eq!(found(find(&dir, None, UNIX)).0, CONDUCTOR_FILE);
    }

    #[test]
    fn each_tools_file_reads_as_the_tool_reads_it() {
        let dir = TempDir::new("setup-files");
        let script = dir.path().join("worktree").join(".cursor").join("setup.sh");
        let [unix, windows] =
            ["'", "\""].map(|quote| format!("{quote}{}{quote}", script.display()));
        for (file, text, on_unix, on_windows) in [
            (
                CURSOR_FILE,
                r#"{ "setup-worktree": ["a"], "setup-worktree-unix": ["b"], "setup-worktree-windows": ["c"] }"#,
                vec!["b"],
                vec!["c"],
            ),
            (
                CURSOR_FILE,
                r#"{ "setup-worktree": ["a", "b"], "setup-worktree-windows": ["c"] }"#,
                vec!["a", "b"],
                vec!["c"],
            ),
            // A text is a script beside the file.
            (
                CURSOR_FILE,
                r#"{ "setup-worktree": "setup.sh" }"#,
                vec![unix.as_str()],
                vec![windows.as_str()],
            ),
            // As a Windows editor saves it.
            (
                CURSOR_FILE,
                "\u{feff}{ \"setup-worktree\": [\"a\"] }",
                vec!["a"],
                vec!["a"],
            ),
            (
                T3_FILE,
                r#"{ "scripts": [
                    { "name": "a", "command": "one", "runOnWorktreeCreate": false },
                    { "name": "b", "command": "two", "runOnWorktreeCreate": true, "async": true },
                    { "name": "c", "command": "three" },
                    { "name": "d", "command": "four", "runOnWorktreeCreate": true }
                ] }"#,
                vec!["two", "four"],
                vec!["two", "four"],
            ),
            (
                ORCA_FILE,
                "scripts:\n  setup: |\n    pnpm install\n    pnpm build\n",
                vec!["pnpm install\npnpm build\n"],
                vec!["pnpm install\npnpm build\n"],
            ),
        ] {
            let path = dir.write(&format!("worktree/{file}"), text);
            for platform in Platform::ALL {
                let commands = found(find(&dir, None, platform)).1;
                let expected = if platform.is_windows() {
                    &on_windows
                } else {
                    &on_unix
                };
                assert_eq!(commands, *expected, "{platform}: {text}");
            }
            std::fs::remove_file(path).expect("remove");
        }
    }

    /// Nothing runs then, not even a good file after it: the worktree would be set up otherwise
    /// than the project says.
    #[test]
    fn a_broken_file_says_why() {
        for [file, text, why] in [
            [
                CURSOR_FILE,
                "{\n  \"setup-worktree\": [\"a\"\n  \"b\"]\n}",
                "expected `,` or `]` at line 3 column 3",
            ],
            [CODEX_FILE, "[setup\n", "unclosed table, expected `]`"],
            [
                ORCA_FILE,
                "scripts: [\n",
                "did not find expected node content at line 2 column 1, while parsing a flow node",
            ],
            [
                T3_FILE,
                "{ \"scripts\": ",
                "EOF while parsing a value at line 1 column 13",
            ],
            [
                CONDUCTOR_FILE,
                "{ scripts }",
                "key must be a string at line 1 column 3",
            ],
        ] {
            let dir = TempDir::new("setup-broken");
            dir.write(&format!("worktree/{file}"), text);
            let good = r#"{ "scripts": { "setup": "later" } }"#;
            dir.write(&format!("project/{CONDUCTOR_FILE}"), good);
            let error = find(&dir, None, UNIX).expect_err(file);
            assert_eq!(error.message, format!("Could not read {file}: {why}"));
            assert_eq!(error.from.label(), file);
        }
    }

    #[test]
    fn a_wrong_key_is_a_diagnostic() {
        let dir = TempDir::new("setup-wrong-key");
        let text = r#"{ "setup-worktree": ["cursor"] }"#;
        dir.write(&format!("worktree/{CURSOR_FILE}"), text);
        let mut store = crate::settings::SettingsStore::new();
        let report = store.set_text(
            crate::settings::LayerKind::Project,
            r#"{ "glint.agent.worktreeSetup": "npm ci" }"#,
        );
        let problems: Vec<_> = report.diagnostics.iter().map(ToString::to_string).collect();
        let wrong = "1:32: error: `glint.agent.worktreeSetup`: expected a list of commands, or {\"unix\": [...], \"windows\": [...]}; nothing runs until it is fixed";
        assert_eq!(problems, [wrong]);
        // The key still holds it, so that the setup fails too and Cursor's file does not run.
        let wrong = store.settings().glint.agent_worktree_setup.clone();
        let [worktree, project] = ["worktree", "project"].map(|name| dir.path().join(name));
        let error = find_setup(wrong.as_ref(), &worktree, &project, UNIX, Locale::En);
        assert_eq!(
            error.expect_err("a failure").message,
            "glint.agent.worktreeSetup: expected a list of commands, or {\"unix\": [...], \"windows\": [...]}"
        );
    }

    #[test]
    fn cleanup_sources() {
        let dir = TempDir::new("setup-cleanup");
        let project = dir.path().join("project");
        let cleanup = |value: Option<Value>| {
            let key = value.map(|value| WorktreeCommands::from_value(&value).expect("commands"));
            find_cleanup(key.as_ref(), &project, UNIX, Locale::En)
        };
        // The worktree's own copy is not read: it is about to go.
        let worktrees = "scripts:\n  archive: worktree\n";
        dir.write(&format!("worktree/{ORCA_FILE}"), worktrees);
        assert_eq!(cleanup(None), Ok(None));
        let conductor = r#"{ "scripts": { "archive": "one" } }"#;
        dir.write(&format!("project/{CONDUCTOR_FILE}"), conductor);
        assert_eq!(found(cleanup(None)), (CONDUCTOR_FILE, vec!["one".into()]));
        let orca = "scripts:\n  setup: no\n  archive: two\n";
        dir.write(&format!("project/{ORCA_FILE}"), orca);
        assert_eq!(found(cleanup(None)), (ORCA_FILE, vec!["two".into()]));
        let own = found(cleanup(Some(json!(["make clean"]))));
        assert_eq!(own, (CLEANUP_KEY, vec!["make clean".into()]));
        assert_eq!(cleanup(Some(json!([]))), Ok(None));
    }

    #[test]
    fn shared_folders_come_from_orca_then_the_key() {
        let dir = TempDir::new("setup-shared");
        let project = dir.path().join("project");
        let shared = || shared_folders(&[".cache".to_owned()], &project, Locale::En);
        assert_eq!(shared(), Ok(vec![PathBuf::from(".cache")]));
        let orca = "worktree:\n  sharedDirectories:\n    - node_modules\n    - .venv\n";
        dir.write(&format!("project/{ORCA_FILE}"), orca);
        assert_eq!(shared(), Ok(vec!["node_modules".into(), ".venv".into()]));
    }
}
