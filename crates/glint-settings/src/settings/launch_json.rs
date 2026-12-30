//! Claude Code's `.claude/launch.json`: the dev servers Claude's desktop app starts for a folder,
//! which Glint's Preview starts too.
//!
//! The file is the desktop app's, read as it reads it
//! (<https://code.claude.com/docs/en/desktop>, "Preview"): `{"version": "0.0.1",
//! "configurations": [{"name": "my-app", "runtimeExecutable": "npm", "runtimeArgs": ["run",
//! "dev"], "port": 3000}]}`, with `program` and `args` (a script run with `node`), `cwd`,
//! `env`, `autoPort` and `url`. Read with the JSONC reader, so comments and trailing commas
//! are taken.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_l10n::{Locale, tr};
use glint_platform::error::Shared;
use serde_json::Value;

use crate::Diagnostic;
use crate::jsonc::JsoncDocument;

/// The file, relative to a folder.
pub const LAUNCH_JSON: &str = ".claude/launch.json";

/// The port a configuration serves when it names none, as Claude's app has it.
pub const DEFAULT_PORT: u16 = 3000;

/// `${workspaceFolder}` in `cwd`: the folder the server runs for.
const WORKSPACE_FOLDER: &str = "${workspaceFolder}";

/// One entry of `configurations`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchConfiguration {
    /// Its name in menus and on its terminal tab.
    pub name: String,
    /// The program (`npm`).
    pub runtime_executable: Option<String>,
    /// Its arguments (`["run", "dev"]`).
    pub runtime_args: Vec<String>,
    /// A script run with `node` (`server.js`).
    pub program: Option<String>,
    /// The script's arguments.
    pub args: Vec<String>,
    /// Where it runs, relative to the folder; `${workspaceFolder}` is the folder.
    pub cwd: Option<String>,
    /// Added to its environment.
    pub env: BTreeMap<String, String>,
    /// The port it serves.
    pub port: u16,
    /// `Some(false)`: a taken port is an error. Otherwise Glint moves it to a free one.
    pub auto_port: Option<bool>,
    /// What to open instead of `http://localhost:<port>`; with nothing to run, a server the
    /// person runs already.
    pub url: Option<String>,
    /// Why it cannot be started, when it cannot: the menu lists it dimmed with this.
    pub problem: Option<String>,
}

/// The configurations of a `.claude/launch.json` and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchJson {
    /// The file.
    pub path: PathBuf,
    /// Its configurations, in the file's order.
    pub configurations: Vec<LaunchConfiguration>,
}

/// A `.claude/launch.json` that is there but cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchError {
    /// The file.
    pub path: PathBuf,
    /// Why, as the menu says it: "Could not read .claude/launch.json: …".
    pub message: String,
    /// The kind of failure, with the system's or the reader's own error.
    pub cause: Error,
}

/// Why a `.claude/launch.json` cannot be used. Its `Display` is English; [`Error::text`] says
/// it in the interface's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file could not be read.
    Read(Shared<std::io::Error>),
    /// It is not JSON: what and where.
    Syntax(Diagnostic),
    /// It has no `configurations`.
    NoConfigurations,
    /// `configurations` is something else than a list.
    NotAList,
}

impl Error {
    /// The reason as the menu says it: "Could not read .claude/launch.json: …".
    pub fn text(&self, locale: Locale) -> String {
        match self {
            Error::Read(error) => tr!(
                locale,
                "Could not read .claude/launch.json: {error}",
                error = error
            ),
            Error::Syntax(problem) => tr!(
                locale,
                "Could not read .claude/launch.json: {problem} at line {line}",
                problem = lower_first(&problem.message),
                line = problem.position.line
            ),
            Error::NoConfigurations => tr!(
                locale,
                "Could not read .claude/launch.json: it has no \"configurations\" list"
            )
            .to_owned(),
            Error::NotAList => tr!(
                locale,
                "Could not read .claude/launch.json: \"configurations\" is not a list"
            )
            .to_owned(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text(Locale::En))
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Read(error) => Some(error),
            Error::Syntax(problem) => Some(problem),
            Error::NoConfigurations | Error::NotAList => None,
        }
    }
}

/// Reads the text of a `.claude/launch.json`: its configurations, each with why it cannot run
/// when it cannot; `Err` with the reason when the file itself cannot be used.
pub fn read(text: &str) -> Result<Vec<LaunchConfiguration>, Error> {
    read_in(text, Locale::En)
}

/// [`read`], with what keeps a configuration from running in `locale`, as the interface shows
/// it. The file's own failure is said with [`Error::text`].
pub fn read_in(text: &str, locale: Locale) -> Result<Vec<LaunchConfiguration>, Error> {
    let doc = JsoncDocument::parse(text).map_err(Error::Syntax)?;
    let Some(entries) = doc.value().get("configurations") else {
        return Err(Error::NoConfigurations);
    };
    let Value::Array(entries) = entries else {
        return Err(Error::NotAList);
    };
    let mut out: Vec<LaunchConfiguration> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let mut config = configuration(entry, index, locale);
        if config.problem.is_none()
            && out
                .iter()
                .any(|earlier| earlier.name == config.name && !earlier.name.is_empty())
        {
            config.problem = Some(tr!(
                locale,
                "Another configuration is named \"{name}\".",
                name = config.name.as_str()
            ));
        }
        out.push(config);
    }
    Ok(out)
}

/// The `.claude/launch.json` a server for `folder` comes from: `folder`'s own (a worktree's
/// committed copy), else the project's (`project`, which may be the same folder). `None`:
/// neither has one.
pub fn find(folder: &Path, project: &Path) -> Option<Result<LaunchJson, LaunchError>> {
    find_in(folder, project, Locale::En)
}

/// [`find`], with the reasons in `locale`, as the interface shows them.
pub fn find_in(
    folder: &Path,
    project: &Path,
    locale: Locale,
) -> Option<Result<LaunchJson, LaunchError>> {
    let mut places = vec![folder.join(LAUNCH_JSON)];
    let theirs = project.join(LAUNCH_JSON);
    if theirs != places[0] {
        places.push(theirs);
    }
    let path = places.into_iter().find(|path| path.is_file())?;
    let read = std::fs::read_to_string(&path)
        .map_err(|error| Error::Read(error.into()))
        .and_then(|text| read_in(&text, locale));
    Some(match read {
        Ok(configurations) => Ok(LaunchJson {
            path,
            configurations,
        }),
        Err(cause) => Err(LaunchError {
            path,
            message: cause.text(locale),
            cause,
        }),
    })
}

impl LaunchConfiguration {
    /// The program and its arguments: a `program` runs with `node`. `None`: nothing to run
    /// (a `url` alone, or an entry with a problem).
    pub fn command(&self) -> Option<(String, Vec<String>)> {
        if self.problem.is_some() {
            return None;
        }
        if let Some(program) = &self.program {
            let mut args = vec![program.clone()];
            args.extend(self.args.iter().cloned());
            return Some(("node".to_owned(), args));
        }
        let executable = self.runtime_executable.clone()?;
        Some((executable, self.runtime_args.clone()))
    }

    /// Where it runs for `folder`: `cwd` relative to it, `${workspaceFolder}` being it.
    pub fn working_dir(&self, folder: &Path) -> PathBuf {
        let Some(cwd) = self.cwd.as_deref().filter(|cwd| !cwd.trim().is_empty()) else {
            return folder.to_path_buf();
        };
        let rest = match cwd.strip_prefix(WORKSPACE_FOLDER) {
            Some(rest) => rest.trim_start_matches(['/', '\\']),
            None => cwd,
        };
        if rest.is_empty() {
            folder.to_path_buf()
        } else {
            folder.join(rest)
        }
    }

    /// The arguments with the port changed to `port` where they name one (`--port 3000`,
    /// `--port=3000`, `-p 3000`), as Claude's app rewrites them when it moves a server.
    pub fn args_with_port(args: &[String], port: u16) -> Vec<String> {
        let mut out = Vec::with_capacity(args.len());
        let mut next_is_port = false;
        for arg in args {
            if next_is_port {
                next_is_port = false;
                if arg.parse::<u16>().is_ok() {
                    out.push(port.to_string());
                    continue;
                }
            }
            if arg == "--port" || arg == "-p" {
                next_is_port = true;
                out.push(arg.clone());
            } else if let Some(value) = arg.strip_prefix("--port=")
                && value.parse::<u16>().is_ok()
            {
                out.push(format!("--port={port}"));
            } else {
                out.push(arg.clone());
            }
        }
        out
    }

    /// What to open when it serves `port`: its `url`, with the port changed when the url is
    /// this server's own (on this machine, on the configured port); else
    /// `http://localhost:<port>`.
    pub fn url_for(&self, port: u16) -> String {
        let Some(url) = &self.url else {
            return format!("http://localhost:{port}");
        };
        let Some((scheme, rest)) = url.split_once("://") else {
            return url.clone();
        };
        // The authority ends where the path, the query or the fragment starts.
        let (authority, path) = match rest.find(['/', '?', '#']) {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        let (host, named) = match authority.rsplit_once(':') {
            Some((host, digits)) if !host.ends_with('[') && digits.parse::<u16>().is_ok() => {
                (host, digits.parse::<u16>().ok())
            }
            _ => (authority, None),
        };
        let default = if scheme.eq_ignore_ascii_case("https") {
            443
        } else {
            80
        };
        if is_local_host(host) && named.unwrap_or(default) == self.port && port != self.port {
            return format!("{scheme}://{host}:{port}{path}");
        }
        url.clone()
    }
}

/// `localhost`, `*.localhost`, `127.0.0.1` or `[::1]`.
fn is_local_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// One entry, as far as it can be read; `problem` says what keeps it from running, in
/// `locale`.
fn configuration(entry: &Value, index: usize, locale: Locale) -> LaunchConfiguration {
    let mut config = LaunchConfiguration {
        port: DEFAULT_PORT,
        ..LaunchConfiguration::default()
    };
    let unnamed = || tr!(locale, "Configuration {number}", number = index + 1);
    let Value::Object(fields) = entry else {
        config.name = unnamed();
        config.problem = Some(tr!(locale, "It is not an object.").to_owned());
        return config;
    };
    let mut problems: Vec<String> = Vec::new();
    match fields.get("name") {
        Some(Value::String(name)) if !name.trim().is_empty() => config.name = name.clone(),
        _ => {
            config.name = unnamed();
            problems.push(tr!(locale, "It has no \"name\".").to_owned());
        }
    }
    let text = |key: &str, problems: &mut Vec<String>| match fields.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => {
            problems.push(tr!(locale, "\"{key}\" is not text.", key = key));
            None
        }
    };
    let list = |key: &str, problems: &mut Vec<String>| match fields.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        Some(_) => {
            problems.push(tr!(locale, "\"{key}\" is not a list of text.", key = key));
            Vec::new()
        }
    };
    config.runtime_executable =
        text("runtimeExecutable", &mut problems).filter(|executable| !executable.trim().is_empty());
    config.runtime_args = list("runtimeArgs", &mut problems);
    config.program = text("program", &mut problems).filter(|program| !program.trim().is_empty());
    config.args = list("args", &mut problems);
    config.cwd = text("cwd", &mut problems);
    config.url = text("url", &mut problems);
    match fields.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(env)) => {
            for (name, value) in env {
                match value {
                    Value::String(value) => {
                        config.env.insert(name.clone(), value.clone());
                    }
                    _ => problems.push(tr!(
                        locale,
                        "\"env\": \"{name}\" is not text.",
                        name = name.as_str()
                    )),
                }
            }
        }
        Some(_) => problems.push(tr!(locale, "\"env\" is not an object.").to_owned()),
    }
    match fields.get("port") {
        None | Some(Value::Null) => {}
        Some(value) => match value.as_u64().and_then(|port| u16::try_from(port).ok()) {
            Some(port) if port > 0 => config.port = port,
            _ => problems.push(tr!(locale, "\"port\" is not a port number.").to_owned()),
        },
    }
    match fields.get("autoPort") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(auto)) => config.auto_port = Some(*auto),
        Some(_) => problems.push(tr!(locale, "\"autoPort\" is not true or false.").to_owned()),
    }
    if let Some(url) = &config.url
        && let Some(problem) = url_problem(url, locale)
    {
        problems.push(problem);
    }
    if problems.is_empty()
        && config.runtime_executable.is_none()
        && config.program.is_none()
        && config.url.is_none()
    {
        problems.push(
            tr!(
                locale,
                "Nothing to run: set \"runtimeExecutable\" or \"program\", or \"url\" for a server that runs already."
            )
            .to_owned(),
        );
    }
    config.problem = (!problems.is_empty()).then(|| problems.join(" "));
    config
}

/// Why `url` cannot be opened, in `locale`: Claude's app takes `http` and `https` without
/// credentials.
fn url_problem(url: &str, locale: Locale) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    let Some(rest) = rest else {
        return Some(tr!(locale, "\"url\" is not an http or https address.").to_owned());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Some(tr!(locale, "\"url\" has no host.").to_owned());
    }
    if authority.contains('@') {
        return Some(tr!(locale, "\"url\" holds a user or a password.").to_owned());
    }
    None
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|&arg| arg.to_owned()).collect()
    }

    /// Every field Claude's app reads, with comments and a trailing comma.
    #[test]
    fn reads_claudes_fields() {
        let configs = read(
            r#"{
                // Claude's app wrote this.
                "version": "0.0.1",
                "configurations": [
                    {
                        "name": "my-app",
                        "runtimeExecutable": "npm",
                        "runtimeArgs": ["run", "dev"],
                        "port": 5173,
                        "cwd": "${workspaceFolder}/web",
                        "env": { "NODE_ENV": "development" },
                        "autoPort": false,
                    },
                    { "name": "api", "program": "server.js", "args": ["--quiet"] },
                    { "name": "running", "url": "https://app.localhost:3000" },
                ],
            }"#,
        )
        .expect("the file reads");
        let app = LaunchConfiguration {
            name: "my-app".into(),
            runtime_executable: Some("npm".into()),
            runtime_args: args(&["run", "dev"]),
            port: 5173,
            cwd: Some("${workspaceFolder}/web".into()),
            env: [("NODE_ENV".into(), "development".into())].into(),
            auto_port: Some(false),
            ..Default::default()
        };
        let api = LaunchConfiguration {
            name: "api".into(),
            program: Some("server.js".into()),
            args: args(&["--quiet"]),
            port: 3000,
            ..Default::default()
        };
        let running = LaunchConfiguration {
            name: "running".into(),
            port: 3000,
            url: Some("https://app.localhost:3000".into()),
            ..Default::default()
        };
        assert_eq!(configs, [app.clone(), api.clone(), running.clone()]);

        assert_eq!(app.command(), Some(("npm".into(), args(&["run", "dev"]))));
        let node = ("node".into(), args(&["server.js", "--quiet"]));
        assert_eq!(api.command(), Some(node));
        assert_eq!(running.command(), None, "it runs already");
        let folder = Path::new("project");
        assert_eq!(app.working_dir(folder), folder.join("web"));
        assert_eq!(api.working_dir(folder), folder);
    }

    /// The worktree's committed copy comes before the project's, also one that cannot be read.
    #[test]
    fn the_worktrees_copy_comes_first() {
        let dir = TempDir::new("launch");
        let project = dir.path().join("project");
        let worktree = project.join(".glint/worktrees/fix");
        assert_eq!(find(&worktree, &project), None);
        for folder in [&project, &worktree] {
            let name = folder.file_name().expect("a name").to_string_lossy();
            let path = folder.join(LAUNCH_JSON);
            let text = format!(r#"{{ "configurations": [{{ "name": "{name}", "url": "x" }}] }}"#);
            crate::edit::write_atomic(&path, &text).expect("write");
            let found = find(&worktree, &project)
                .expect("a file")
                .expect("it reads");
            assert_eq!((found.path, &*found.configurations[0].name), (path, &*name));
        }
        let path = worktree.join(LAUNCH_JSON);
        std::fs::write(&path, "{}").expect("write");
        let error = find(&worktree, &project)
            .expect("a file")
            .expect_err("no list");
        assert_eq!(error.path, path);
        assert_eq!(error.message, Error::NoConfigurations.to_string());
    }

    /// Said in the interface's language, as the menu and the notes show it. An entry that cannot
    /// run is still listed.
    #[test]
    fn a_file_or_an_entry_that_cannot_run_says_why() {
        for [text, why] in [
            [
                "{\n  \"configurations\": [\n    { \"name\": \"a\" \"port\": 1 }\n  ]\n}",
                "expected comma at line 3",
            ],
            [
                "{ \"version\": \"0.0.1\" }",
                "it has no \"configurations\" list",
            ],
            [
                "{ \"configurations\": {} }",
                "\"configurations\" is not a list",
            ],
        ] {
            let error = read(text).expect_err(text).to_string();
            assert_eq!(error, format!("Could not read .claude/launch.json: {why}"));
        }
        for [entry, why] in [
            [r#""npm""#, "Configuration 2: It is not an object."],
            [
                r#"{ "url": "http://a" }"#,
                "Configuration 2: It has no \"name\".",
            ],
            [
                r#"{ "name": "it", "port": 4000 }"#,
                "it: Nothing to run: set \"runtimeExecutable\" or \"program\", or \"url\" for a server that runs already.",
            ],
            [
                r#"{ "name": "first", "url": "http://a" }"#,
                "first: Another configuration is named \"first\".",
            ],
            [
                r#"{ "name": "it", "program": 1 }"#,
                "it: \"program\" is not text.",
            ],
            [
                r#"{ "name": "it", "program": "a", "args": "b" }"#,
                "it: \"args\" is not a list of text.",
            ],
            [
                r#"{ "name": "it", "program": "a", "env": [] }"#,
                "it: \"env\" is not an object.",
            ],
            [
                r#"{ "name": "it", "program": "a", "env": { "A": 1 } }"#,
                "it: \"env\": \"A\" is not text.",
            ],
            [
                r#"{ "name": "it", "program": "a", "port": 70000 }"#,
                "it: \"port\" is not a port number.",
            ],
            [
                r#"{ "name": "it", "program": "a", "port": 0 }"#,
                "it: \"port\" is not a port number.",
            ],
            [
                r#"{ "name": "it", "program": "a", "autoPort": 1 }"#,
                "it: \"autoPort\" is not true or false.",
            ],
            [
                r#"{ "name": "it", "url": "ftp://a" }"#,
                "it: \"url\" is not an http or https address.",
            ],
            [
                r#"{ "name": "it", "url": "http:///a" }"#,
                "it: \"url\" has no host.",
            ],
            [
                r#"{ "name": "it", "url": "https://me:pw@a" }"#,
                "it: \"url\" holds a user or a password.",
            ],
        ] {
            let first = r#"{ "name": "first", "url": "http://a" }"#;
            let text = format!(r#"{{ "configurations": [{first}, {entry}] }}"#);
            let configs = read(&text).expect("the file reads");
            let [good, bad] = &configs[..] else {
                panic!("{configs:?}");
            };
            assert_eq!(good.problem, None);
            let problem = bad.problem.as_deref().unwrap_or_default();
            assert_eq!(format!("{}: {problem}", bad.name), why);
            assert_eq!(bad.command(), None, "{entry}");
        }
        let russian = Locale::Ru;
        let error = read_in("{", russian).expect_err("no JSON").text(russian);
        assert!(
            error.starts_with("Не удалось прочитать .claude/launch.json: "),
            "{error}"
        );
        let entry = read_in(r#"{ "configurations": [{}] }"#, russian)
            .expect("the file reads")
            .remove(0);
        assert_eq!(entry.name, "Конфигурация 1");
        assert_eq!(entry.problem.as_deref(), Some("У нее нет \"name\"."));
    }

    /// The port that is taken moves where the entry names it, and in no other server's address.
    #[test]
    fn the_port_moves_in_the_arguments_and_the_url() {
        for (given, moved) in [
            (&["run", "--port", "3000"], &["run", "--port", "3001"]),
            (&["-p", "3000", "--host"], &["-p", "3001", "--host"]),
            (&["a", "--port=3000", "3000"], &["a", "--port=3001", "3000"]),
            (&["--port", "auto", "3000"], &["--port", "auto", "3000"]),
        ] {
            let moves = LaunchConfiguration::args_with_port(&args(given), 3001);
            assert_eq!(moves, args(moved));
        }
        for (url, port, moved) in [
            (None, 3000, "http://localhost:3001"),
            (
                Some("http://localhost:3000/a?b"),
                3000,
                "http://localhost:3001/a?b",
            ),
            (
                Some("http://localhost:3000?b=1"),
                3000,
                "http://localhost:3001?b=1",
            ),
            (
                Some("http://localhost:3000#/a"),
                3000,
                "http://localhost:3001#/a",
            ),
            (
                Some("http://APP.localhost:3000"),
                3000,
                "http://APP.localhost:3001",
            ),
            (Some("http://127.0.0.1:3000"), 3000, "http://127.0.0.1:3001"),
            (Some("http://[::1]:3000"), 3000, "http://[::1]:3001"),
            // The port a scheme has when none is written.
            (Some("https://localhost"), 443, "https://localhost:3001"),
            (Some("http://localhost/a"), 80, "http://localhost:3001/a"),
            (Some("http://localhost:4000"), 3000, "http://localhost:4000"),
            (
                Some("https://acme.dev:3000/a"),
                3000,
                "https://acme.dev:3000/a",
            ),
        ] {
            let config = LaunchConfiguration {
                url: url.map(str::to_owned),
                port,
                ..Default::default()
            };
            assert_eq!(config.url_for(3001), moved);
            if let Some(url) = url {
                assert_eq!(config.url_for(port), url);
            }
        }
    }
}
