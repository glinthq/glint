//! MCP servers from other apps.
//!
//! Reads, and only reads, Claude Code's `~/.claude.json` (user servers, and one
//! project's local ones), Claude Desktop's `claude_desktop_config.json`, Cursor's
//! `~/.cursor/mcp.json`, Codex's `~/.codex/config.toml` and VS Code's user `mcp.json`, at
//! each system's paths. Paste JSON's shapes are read here too: `{"mcpServers": {…}}`,
//! VS Code's `{"servers": {…}}`, or one entry.
//!
//! Which values are secret, and moving the ticked ones into the keychain, is
//! [`secret_values`] and [`keep_secrets`]: the keychain itself is the app's, handed in
//! as a function.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_platform::Platform;
use serde_json::{Map, Value};

use crate::Diagnostic;
use crate::jsonc::parse_jsonc;
use crate::settings::{McpServerSettings, McpTransport};

/// Why no servers could be read from a text.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It is not JSON: what and where.
    #[error("{}", .0.message)]
    Json(#[source] Diagnostic),
    /// It is not TOML.
    #[error("{}", .0.message())]
    Toml(#[source] toml::de::Error),
    /// Pasted JSON that is not an object.
    #[error("Paste a JSON object: {{\"mcpServers\": {{…}}}} or one server")]
    NotAnObject,
    /// Pasted JSON with no server in it.
    #[error("No MCP server found in the pasted text")]
    NoServer,
}

/// An app whose MCP servers Import reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum McpSource {
    /// Claude Code: `~/.claude.json`.
    ClaudeCode,
    /// The Claude desktop app: `claude_desktop_config.json`.
    ClaudeDesktop,
    /// Cursor: `~/.cursor/mcp.json`, the file its CLI loads too.
    Cursor,
    /// OpenAI Codex: `~/.codex/config.toml`.
    Codex,
    /// VS Code: the user `mcp.json`.
    VsCode,
}

impl McpSource {
    /// Every source, in the order Import lists them.
    pub const ALL: [McpSource; 5] = [
        McpSource::ClaudeCode,
        McpSource::ClaudeDesktop,
        McpSource::Cursor,
        McpSource::Codex,
        McpSource::VsCode,
    ];

    /// The app's name, as Import shows it.
    pub fn name(self) -> &'static str {
        match self {
            McpSource::ClaudeCode => "Claude Code",
            McpSource::ClaudeDesktop => "Claude Desktop",
            McpSource::Cursor => "Cursor",
            McpSource::Codex => "Codex",
            McpSource::VsCode => "VS Code",
        }
    }

    /// What an imported entry's `from` says: `import:<id>`.
    pub fn id(self) -> &'static str {
        match self {
            McpSource::ClaudeCode => "claude-code",
            McpSource::ClaudeDesktop => "claude-desktop",
            McpSource::Cursor => "cursor",
            McpSource::Codex => "codex",
            McpSource::VsCode => "vscode",
        }
    }

    /// The source's file under `home`, as `platform` keeps it.
    pub fn path(self, home: &Path, platform: Platform) -> PathBuf {
        let app_config = match platform {
            Platform::Mac => home.join("Library").join("Application Support"),
            Platform::Linux => home.join(".config"),
            Platform::Windows => home.join("AppData").join("Roaming"),
        };
        match self {
            McpSource::ClaudeCode => home.join(".claude.json"),
            McpSource::ClaudeDesktop => {
                app_config.join("Claude").join("claude_desktop_config.json")
            }
            McpSource::Cursor => home.join(".cursor").join("mcp.json"),
            McpSource::Codex => home.join(".codex").join("config.toml"),
            McpSource::VsCode => app_config.join("Code").join("User").join("mcp.json"),
        }
    }

    /// The servers in the text of this source's file, by name. `project`: the folder
    /// whose Claude Code local servers are read too (`projects[<folder>].mcpServers`).
    pub fn read(
        self,
        text: &str,
        project: Option<&Path>,
    ) -> Result<Vec<(String, McpServerSettings)>, Error> {
        match self {
            McpSource::Codex => read_codex(text),
            McpSource::VsCode => {
                let value = parse_jsonc(text).map_err(Error::Json)?;
                Ok(entries(value.get("servers")))
            }
            McpSource::ClaudeCode => {
                let value = parse_jsonc(text).map_err(Error::Json)?;
                let mut found = entries(value.get("mcpServers"));
                if let Some(project) = project {
                    let local = value
                        .get("projects")
                        .and_then(|projects| projects.get(project.to_string_lossy().as_ref()))
                        .and_then(|project| project.get("mcpServers"));
                    for (name, entry) in entries(local) {
                        // A local server takes the place of the user one of its name, as in
                        // Claude Code.
                        found.retain(|(other, _)| *other != name);
                        found.push((name, entry));
                    }
                }
                Ok(found)
            }
            McpSource::ClaudeDesktop | McpSource::Cursor => {
                let value = parse_jsonc(text).map_err(Error::Json)?;
                Ok(entries(value.get("mcpServers")))
            }
        }
    }
}

/// One server Import offers.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundServer {
    /// Where it was found.
    pub source: McpSource,
    /// Its name there.
    pub name: String,
    /// The entry, with `from` set to the source.
    pub entry: McpServerSettings,
    /// Glint already has a server of this name: "Replaces yours", not ticked.
    pub replaces_yours: bool,
}

impl FoundServer {
    /// Whether Import ticks it at first.
    pub fn ticked(&self) -> bool {
        !self.replaces_yours
    }
}

/// Every server the sources under `home` hold, each once (a name two sources have is
/// offered from the first), marked where `yours` already has the name. Files that are
/// missing or cannot be read are skipped; none is written.
pub fn find_servers(
    home: &Path,
    platform: Platform,
    project: Option<&Path>,
    yours: &BTreeMap<String, McpServerSettings>,
) -> Vec<FoundServer> {
    let mut found: Vec<FoundServer> = Vec::new();
    for source in McpSource::ALL {
        let Ok(text) = std::fs::read_to_string(source.path(home, platform)) else {
            continue;
        };
        let servers = match source.read(&text, project) {
            Ok(servers) => servers,
            Err(error) => {
                log::warn!("mcp import: {} could not be read: {error}", source.name());
                continue;
            }
        };
        for (name, mut entry) in servers {
            if found.iter().any(|other| other.name == name) {
                continue;
            }
            entry.from = Some(format!("import:{}", source.id()));
            found.push(FoundServer {
                source,
                replaces_yours: yours.contains_key(&name),
                name,
                entry,
            });
        }
    }
    found
}

/// What Paste JSON found in `text`: `{"mcpServers": {…}}` (Claude Code, Claude Desktop,
/// Cursor), VS Code's `{"servers": {…}}`, a bare `{"name": {…}}` map, or one entry (named
/// `server`, for the person to rename).
pub fn paste(text: &str) -> Result<Vec<(String, McpServerSettings)>, Error> {
    let value = parse_jsonc(text.trim()).map_err(Error::Json)?;
    let Value::Object(object) = &value else {
        return Err(Error::NotAnObject);
    };
    let found = if let Some(servers) = object.get("mcpServers") {
        entries(Some(servers))
    } else if let Some(servers) = object.get("servers") {
        entries(Some(servers))
    } else if McpServerSettings::from_value(&value).is_ok() {
        McpServerSettings::from_value(&value)
            .map(|entry| vec![("server".to_owned(), entry)])
            .unwrap_or_default()
    } else {
        entries(Some(&value))
    };
    if found.is_empty() {
        return Err(Error::NoServer);
    }
    Ok(found)
}

/// The usable entries of a `{name: entry}` object, in its order; others are skipped.
fn entries(value: Option<&Value>) -> Vec<(String, McpServerSettings)> {
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(name, value)| {
            McpServerSettings::from_value(value)
                .ok()
                .map(|entry| (name.clone(), entry))
        })
        .collect()
}

/// Codex's `[mcp_servers.<name>]` tables: `command`, `args`, `env` for a local server;
/// `url` with `http_headers` (and `bearer_token_env_var`, read as an `Authorization`
/// header from that variable) for a remote one; `enabled`, `disabled_tools`.
fn read_codex(text: &str) -> Result<Vec<(String, McpServerSettings)>, Error> {
    let table: toml::Table = text.parse().map_err(Error::Toml)?;
    let Some(toml::Value::Table(servers)) = table.get("mcp_servers") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (name, server) in servers {
        let Some(server) = server.as_table() else {
            continue;
        };
        let text = |key: &str| {
            server
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        };
        let strings = |key: &str| -> Vec<String> {
            server
                .get(key)
                .and_then(toml::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|i| i.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let map = |key: &str| -> BTreeMap<String, String> {
            server
                .get(key)
                .and_then(toml::Value::as_table)
                .map(|t| {
                    t.iter()
                        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut entry = McpServerSettings {
            command: text("command"),
            args: strings("args"),
            env: map("env"),
            url: text("url"),
            headers: map("http_headers"),
            enabled: server
                .get("enabled")
                .and_then(toml::Value::as_bool)
                .unwrap_or(true),
            disabled_tools: strings("disabled_tools"),
            ..McpServerSettings::default()
        };
        if let Some(variable) = text("bearer_token_env_var") {
            entry.headers.insert(
                "Authorization".to_owned(),
                format!("Bearer ${{env:{variable}}}"),
            );
        }
        if entry.url.is_some() {
            entry.transport = Some(McpTransport::Http);
        }
        if entry.problem().is_none() {
            out.push((name.clone(), entry));
        }
    }
    Ok(out)
}

/// Where in an entry a value that may be secret stands.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SecretPlace {
    /// A variable of `env`.
    Env(String),
    /// A header's value.
    Header(String),
    /// The password of the `url` (`user:pass@`).
    UrlPassword,
    /// A query parameter of the `url`.
    UrlQuery(String),
    /// An argument, by index: the value of `--<name>=<value>`, or the one after `--<name>`.
    Arg(usize),
}

/// A value Add Server and Import show with a "Keep in the keychain" tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretValue {
    /// Where it stands.
    pub place: SecretPlace,
    /// Whether the tick starts ticked: every value the rules call secret.
    pub ticked: bool,
    /// Whether it can go to the keychain. An argument cannot: it is on the server's
    /// command line either way ("Visible to other programs on this computer").
    pub movable: bool,
}

/// The words that make a name secret.
const SECRET_WORDS: [&str; 7] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASS",
    "AUTH",
    "CREDENTIAL",
];

/// Whether a variable, parameter or flag named `name` holds a secret.
pub fn is_secret_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    SECRET_WORDS.iter().any(|word| upper.contains(word))
}

/// Whether `value` is only a variable (`${…}`), not a value to keep.
fn is_reference(value: &str) -> bool {
    let value = value.trim();
    value.is_empty()
        || (value.starts_with("${") && value.ends_with('}') && value.matches("${").count() == 1)
}

/// The values of `entry` the rules call secret, each ticked: every header's value; an
/// environment variable with a secret name; a URL's password and its query parameters with
/// such a name; and the value of an argument `--<name>=<value>` or `--<name> <value>`
/// with such a name, marked as not movable. Values that are already a variable are left
/// out.
pub fn secret_values(entry: &McpServerSettings) -> Vec<SecretValue> {
    let mut out = Vec::new();
    let mut push = |place, movable| {
        out.push(SecretValue {
            place,
            ticked: true,
            movable,
        })
    };
    for (name, value) in &entry.headers {
        if !is_reference(bearer_free(value)) {
            push(SecretPlace::Header(name.clone()), true);
        }
    }
    for (name, value) in &entry.env {
        if is_secret_name(name) && !is_reference(value) {
            push(SecretPlace::Env(name.clone()), true);
        }
    }
    if let Some(url) = &entry.url {
        if url_password(url).is_some_and(|p| !is_reference(p)) {
            push(SecretPlace::UrlPassword, true);
        }
        for (name, value) in url_query(url) {
            if is_secret_name(name) && !is_reference(value) {
                push(SecretPlace::UrlQuery(name.to_owned()), true);
            }
        }
    }
    let mut args = entry.args.iter().enumerate().peekable();
    while let Some((index, arg)) = args.next() {
        let Some(flag) = arg.strip_prefix("--") else {
            continue;
        };
        match flag.split_once('=') {
            Some((name, value)) if is_secret_name(name) && !is_reference(value) => {
                push(SecretPlace::Arg(index), false);
            }
            None if is_secret_name(flag) => {
                if let Some((next, value)) = args.peek()
                    && !value.starts_with("--")
                    && !is_reference(value)
                {
                    push(SecretPlace::Arg(*next), false);
                    args.next();
                }
            }
            _ => {}
        }
    }
    out
}

/// A header value without its `Bearer ` prefix.
fn bearer_free(value: &str) -> &str {
    value.strip_prefix("Bearer ").unwrap_or(value)
}

/// The secret's name in the keychain for `place` (letters, digits, `_`, `-`, `.`).
pub fn secret_name(place: &SecretPlace) -> String {
    let raw = match place {
        SecretPlace::Env(name) | SecretPlace::UrlQuery(name) => name.clone(),
        SecretPlace::Header(name) if name.eq_ignore_ascii_case("authorization") => {
            "token".to_owned()
        }
        SecretPlace::Header(name) => name.clone(),
        SecretPlace::UrlPassword => "password".to_owned(),
        SecretPlace::Arg(index) => format!("arg{index}"),
    };
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `entry` with the values at `ticked` moved into the keychain through `keep(secret name,
/// value)`, each replaced by `${secret:<name>}` (a header's `Bearer ` prefix stays in the
/// file). Arguments cannot move and stay as typed; so does every value not ticked. A
/// failed `keep` stops and is returned, leaving the settings unwritten.
pub fn keep_secrets<E>(
    entry: &McpServerSettings,
    ticked: &[SecretPlace],
    mut keep: impl FnMut(&str, &str) -> Result<(), E>,
) -> Result<McpServerSettings, E> {
    let mut out = entry.clone();
    for place in ticked {
        let name = secret_name(place);
        let reference = format!("${{secret:{name}}}");
        match place {
            SecretPlace::Env(key) => {
                if let Some(value) = out.env.get_mut(key) {
                    keep(&name, value)?;
                    *value = reference;
                }
            }
            SecretPlace::Header(key) => {
                if let Some(value) = out.headers.get_mut(key) {
                    match value.strip_prefix("Bearer ") {
                        Some(token) => {
                            keep(&name, token)?;
                            *value = format!("Bearer {reference}");
                        }
                        None => {
                            keep(&name, value)?;
                            *value = reference;
                        }
                    }
                }
            }
            SecretPlace::UrlPassword => {
                if let Some(url) = out.url.clone()
                    && let Some(password) = url_password(&url)
                {
                    keep(&name, password)?;
                    out.url =
                        Some(url.replacen(&format!(":{password}@"), &format!(":{reference}@"), 1));
                }
            }
            SecretPlace::UrlQuery(key) => {
                if let Some(url) = out.url.clone()
                    && let Some((_, value)) = url_query(&url).into_iter().find(|(k, _)| k == key)
                {
                    keep(&name, value)?;
                    out.url = Some(url.replacen(
                        &format!("{key}={value}"),
                        &format!("{key}={reference}"),
                        1,
                    ));
                }
            }
            SecretPlace::Arg(_) => {}
        }
    }
    Ok(out)
}

/// The password of `url` (`scheme://user:pass@host…`), if it has one.
fn url_password(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    userinfo.split_once(':').map(|(_, password)| password)
}

/// The query parameters of `url`, as written.
fn url_query(url: &str) -> Vec<(&str, &str)> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split('#').next().unwrap_or("");
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .collect()
}

/// The entries as `glint.mcp.servers` writes them.
pub fn to_settings_value(entry: &McpServerSettings) -> Value {
    serde_json::to_value(entry).unwrap_or_else(|_| Value::Object(Map::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn fixtures(home: &TempDir, platform: Platform, project: &Path) {
        let claude_code = serde_json::json!({
            "mcpServers": { "linear": { "type": "http", "url": "https://mcp.linear.app/mcp" } },
            "projects": { project.to_string_lossy(): { "mcpServers": {
                "mydb": { "type": "stdio", "command": "/usr/local/bin/db-mcp", "args": [] }
            } } }
        });
        let write = |source: McpSource, text: &str| {
            let path = source.path(home.path(), platform);
            let relative = path.strip_prefix(home.path()).expect("under home");
            home.write(&relative.to_string_lossy(), text);
        };
        write(McpSource::ClaudeCode, &claude_code.to_string());
        write(
            McpSource::ClaudeDesktop,
            r#"{ "mcpServers": { "filesystem": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"] },
                                 "linear": { "command": "other" } } }"#,
        );
        write(
            McpSource::Cursor,
            r#"{ // Cursor's own.
                 "mcpServers": { "github": { "url": "https://api.githubcopilot.com/mcp/", "headers": { "Authorization": "Bearer ghp_x" } } } }"#,
        );
        write(
            McpSource::Codex,
            "model = \"o3\"\n\n[mcp_servers.context7]\ncommand = \"npx\"\nargs = [\"-y\", \"@upstash/context7-mcp\"]\nenv = { API_KEY = \"k\" }\n\n[mcp_servers.figma]\nurl = \"https://mcp.figma.com/mcp\"\nbearer_token_env_var = \"FIGMA_TOKEN\"\nenabled = false\n",
        );
        write(
            McpSource::VsCode,
            r#"{ "servers": { "playwright": { "type": "stdio", "command": "npx", "args": ["@playwright/mcp@latest"] } }, "inputs": [] }"#,
        );
    }

    /// Every source's shape at every system's paths, each server once, names Glint has marked, the
    /// sources never written; Paste JSON's shapes.
    #[test]
    fn reads_every_source() {
        for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
            let home = TempDir::new("mcp-import");
            let project = home.path().join("repo");
            fixtures(&home, platform, &project);
            let before: Vec<_> = McpSource::ALL
                .iter()
                .map(|s| std::fs::read(s.path(home.path(), platform)).expect("fixture"))
                .collect();
            let mut yours = BTreeMap::new();
            yours.insert("github".to_owned(), McpServerSettings::default());
            let found = find_servers(home.path(), platform, Some(&project), &yours);
            let listed: Vec<_> = found.iter().map(|f| (f.source, f.name.as_str())).collect();
            assert_eq!(
                listed,
                [
                    (McpSource::ClaudeCode, "linear"),
                    (McpSource::ClaudeCode, "mydb"),
                    (McpSource::ClaudeDesktop, "filesystem"),
                    (McpSource::Cursor, "github"),
                    (McpSource::Codex, "context7"),
                    (McpSource::Codex, "figma"),
                    (McpSource::VsCode, "playwright"),
                ],
                "{platform:?}: each once, the first source's"
            );
            let by_name = |name: &str| found.iter().find(|f| f.name == name).expect(name);
            assert!(by_name("github").replaces_yours);
            assert!(!by_name("github").ticked());
            assert!(by_name("linear").ticked());
            assert_eq!(by_name("linear").entry.transport(), McpTransport::Http);
            assert_eq!(
                by_name("mydb").entry.from.as_deref(),
                Some("import:claude-code")
            );
            assert_eq!(by_name("context7").entry.env["API_KEY"], "k");
            let figma = &by_name("figma").entry;
            assert!(!figma.enabled);
            assert_eq!(figma.headers["Authorization"], "Bearer ${env:FIGMA_TOKEN}");
            assert_eq!(
                by_name("playwright").entry.from.as_deref(),
                Some("import:vscode")
            );
            let after: Vec<_> = McpSource::ALL
                .iter()
                .map(|s| std::fs::read(s.path(home.path(), platform)).expect("fixture"))
                .collect();
            assert_eq!(before, after, "the sources are not changed");
        }

        let wrapped =
            paste(r#"{"mcpServers": {"a": {"command": "x"}, "b": {"url": "https://b"}}}"#)
                .expect("mcpServers");
        assert_eq!(
            wrapped.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        let vscode =
            paste(r#"{"servers": {"c": {"type": "sse", "url": "https://c"}}}"#).expect("servers");
        assert_eq!(vscode[0].1.transport(), McpTransport::Sse);
        let one = paste(r#"{"command": "npx", "args": ["-y", "pkg"]}"#).expect("one entry");
        assert_eq!(one[0].0, "server");
        let bare = paste(r#"{"d": {"command": "y"}}"#).expect("a bare map");
        assert_eq!(bare[0].0, "d");
        paste("[]").unwrap_err();
        paste(r#"{"nothing": 1}"#).unwrap_err();
        // What is wrong is a kind, and a syntax error keeps its place.
        assert!(matches!(paste("[]"), Err(Error::NotAnObject)));
        assert!(matches!(paste(r#"{"nothing": 1}"#), Err(Error::NoServer)));
        let Err(Error::Json(problem)) = paste("{\n  \"a\" 1}") else {
            panic!("not JSON");
        };
        assert_eq!(problem.position.line, 2);
    }

    /// The secret rules, and where a ticked and an unticked value end up.
    #[test]
    fn what_is_secret() {
        let entry = McpServerSettings {
            command: Some("npx".into()),
            args: vec![
                "--api-key=abc".into(),
                "--token".into(),
                "t0k".into(),
                "--port".into(),
                "8080".into(),
                "--auth=${env:X}".into(),
            ],
            env: [
                ("OPENAI_API_KEY", "sk-1"),
                ("GITHUB_TOKEN", "ghp"),
                ("CLIENT_SECRET", "s"),
                ("DB_PASSWORD", "p"),
                ("PGPASS", "pp"),
                ("AUTH_HEADER", "a"),
                ("CREDENTIALS_FILE", "c"),
                ("LOG_LEVEL", "debug"),
                ("REF_TOKEN", "${env:T}"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
            ..McpServerSettings::default()
        };
        let places: Vec<_> = secret_values(&entry)
            .into_iter()
            .map(|s| (s.place, s.movable, s.ticked))
            .collect();
        let env = |n: &str| (SecretPlace::Env(n.to_owned()), true, true);
        assert_eq!(
            places,
            [
                env("AUTH_HEADER"),
                env("CLIENT_SECRET"),
                env("CREDENTIALS_FILE"),
                env("DB_PASSWORD"),
                env("GITHUB_TOKEN"),
                env("OPENAI_API_KEY"),
                env("PGPASS"),
                (SecretPlace::Arg(0), false, true),
                (SecretPlace::Arg(2), false, true),
            ]
        );

        let remote = McpServerSettings {
            url: Some("https://user:hunter2@mcp.example/mcp?api_key=k1&mode=fast".into()),
            headers: [("Authorization", "Bearer ghp_x"), ("X-Team", "core")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            ..McpServerSettings::default()
        };
        let places: Vec<_> = secret_values(&remote)
            .into_iter()
            .map(|s| s.place)
            .collect();
        assert_eq!(
            places,
            [
                SecretPlace::Header("Authorization".into()),
                SecretPlace::Header("X-Team".into()),
                SecretPlace::UrlPassword,
                SecretPlace::UrlQuery("api_key".into()),
            ]
        );

        // Ticked: into the keychain, the file holds the placeholder. Unticked: as typed.
        let mut keychain = BTreeMap::new();
        let kept = keep_secrets(
            &remote,
            &[
                SecretPlace::Header("Authorization".into()),
                SecretPlace::UrlPassword,
                SecretPlace::UrlQuery("api_key".into()),
            ],
            |name, value| {
                keychain.insert(name.to_owned(), value.to_owned());
                Ok::<(), ()>(())
            },
        )
        .expect("kept");
        assert_eq!(kept.headers["Authorization"], "Bearer ${secret:token}");
        assert_eq!(kept.headers["X-Team"], "core", "not ticked: as typed");
        assert_eq!(
            kept.url.as_deref(),
            Some(
                "https://user:${secret:password}@mcp.example/mcp?api_key=${secret:api_key}&mode=fast"
            )
        );
        assert_eq!(keychain["token"], "ghp_x");
        assert_eq!(keychain["password"], "hunter2");
        assert_eq!(keychain["api_key"], "k1");
        let written = to_settings_value(&kept).to_string();
        for value in ["ghp_x", "hunter2", "k1"] {
            assert!(!written.contains(value), "{written}");
        }

        let mut keychain = BTreeMap::new();
        let kept = keep_secrets(
            &entry,
            &[SecretPlace::Env("GITHUB_TOKEN".into()), SecretPlace::Arg(0)],
            |name, value| {
                keychain.insert(name.to_owned(), value.to_owned());
                Ok::<(), ()>(())
            },
        )
        .expect("kept");
        assert_eq!(kept.env["GITHUB_TOKEN"], "${secret:GITHUB_TOKEN}");
        assert_eq!(kept.env["OPENAI_API_KEY"], "sk-1");
        assert_eq!(kept.args[0], "--api-key=abc", "an argument cannot move");
        assert_eq!(keychain.len(), 1);

        let failed = keep_secrets(
            &entry,
            &[SecretPlace::Env("GITHUB_TOKEN".into())],
            |_, _| Err("locked"),
        );
        assert_eq!(failed, Err("locked"));
    }
}
