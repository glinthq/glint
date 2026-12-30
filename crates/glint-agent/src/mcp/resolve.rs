//! A server's variables, filled in when a chat starts.
//!
//! - `${env:NAME}` (and `${env:NAME:-default}`, how a project's `${NAME:-default}` reads):
//!   Glint's environment, as its terminal has it. Anywhere.
//! - `${secret:NAME}`: the keychain item of **this** server and `NAME`, looked up through
//!   a function the app gives, so an entry reaches only its own secrets. Only in `env`,
//!   `headers` and `url`, which reach the agent over its stdin; in `command` or `args` it
//!   would end on the server's command line, so it is a problem there.
//! - `${workspaceFolder}`: the chat's folder: the project, or the chat's worktree.
//!
//! A variable with no value leaves its server out, with a problem naming it.

use std::path::Path;

use super::{McpServer, Problem};

/// Where a chat's variables come from.
pub struct Variables<'a> {
    /// The chat's folder: the project, or the chat's worktree.
    pub workspace_folder: &'a Path,
    /// Glint's environment, as its terminal has it.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// A server's secret from the keychain: `(server's name, secret's name)`.
    pub secret: &'a dyn Fn(&str, &str) -> Option<String>,
}

/// Which part of an entry a string is in: whether a secret may stand there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// `command`, `args`: on the server's command line.
    CommandLine,
    /// `env`, `headers`, `url`: reach the agent over stdin.
    Private,
}

/// `server` with every variable filled in, or why it is left out.
pub fn resolve(server: &McpServer, vars: &Variables) -> Result<McpServer, Problem> {
    let fill = |text: &str, part: Part| fill(text, part, &server.name, vars);
    let mut out = server.clone();
    if let Some(command) = &server.command {
        out.command = Some(fill(command, Part::CommandLine)?);
    }
    out.args = server
        .args
        .iter()
        .map(|arg| fill(arg, Part::CommandLine))
        .collect::<Result<_, _>>()?;
    for (key, value) in &server.env {
        out.env.insert(key.clone(), fill(value, Part::Private)?);
    }
    if let Some(url) = &server.url {
        out.url = Some(fill(url, Part::Private)?);
    }
    for (key, value) in &server.headers {
        out.headers.insert(key.clone(), fill(value, Part::Private)?);
    }
    Ok(out)
}

/// `text` with its variables filled in.
fn fill(text: &str, part: Part, server: &str, vars: &Variables) -> Result<String, Problem> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        out.push_str(&value(&after[..end], part, server, vars)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The value of one variable, `inner` being what stands between `${` and `}`.
fn value(inner: &str, part: Part, server: &str, vars: &Variables) -> Result<String, Problem> {
    if inner == "workspaceFolder" {
        return Ok(vars.workspace_folder.to_string_lossy().into_owned());
    }
    if let Some(name) = inner.strip_prefix("env:") {
        let (name, default) = match name.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (name, None),
        };
        return (vars.env)(name)
            .filter(|value| !value.is_empty() || default.is_none())
            .or_else(|| default.map(str::to_owned))
            .ok_or_else(|| Problem::new(server, format!("{server}: {name} is not set")));
    }
    if let Some(name) = inner.strip_prefix("secret:") {
        if part == Part::CommandLine {
            return Err(Problem::new(
                server,
                format!(
                    "{server}: a secret cannot be in `command` or `args`, where other programs can read it; put {name} in `env` or a header"
                ),
            ));
        }
        // The name is part of the keychain item's address: a `/` in it could reach
        // another server's secret.
        let fits = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !fits {
            return Err(Problem::new(
                server,
                format!(
                    "{server}: a secret's name has only letters, digits, `_`, `-` and `.`: {name}"
                ),
            ));
        }
        return (vars.secret)(server, name)
            .ok_or_else(|| Problem::new(server, format!("{server}: {name} is not set")));
    }
    Err(Problem::new(
        server,
        format!(
            "{server}: ${{{inner}}} is not a variable Glint knows; use ${{env:{inner}}} for the environment"
        ),
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn variables() {
        let project = PathBuf::from("/work/repo");
        let worktree = PathBuf::from("/work/.glint-worktrees/repo/chat-1");
        let env = |name: &str| match name {
            "HOME" => Some("/home/me".to_owned()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        let secret = |server: &str, name: &str| {
            (server == "github" && name == "token").then(|| "ghp_secret".to_owned())
        };
        let vars = |folder| Variables {
            workspace_folder: folder,
            env: &env,
            secret: &secret,
        };

        let mut server = McpServer::local(
            "files",
            "${env:HOME}/bin/fs-mcp",
            &["--root", "${workspaceFolder}", "${env:MISSING:-fallback}"],
        );
        server.env.insert("LOG".into(), "${env:EMPTY:-info}".into());
        let filled = resolve(&server, &vars(&project)).expect("resolves");
        assert_eq!(filled.command.as_deref(), Some("/home/me/bin/fs-mcp"));
        assert_eq!(filled.args, ["--root", "/work/repo", "fallback"]);
        assert_eq!(
            filled.env["LOG"], "info",
            "an empty value takes the default"
        );
        let in_worktree = resolve(&server, &vars(&worktree)).expect("resolves");
        assert_eq!(in_worktree.args[1], worktree.to_string_lossy());

        let mut github = McpServer::remote(
            "github",
            crate::mcp::Transport::Http,
            "https://api.example/mcp?k=${secret:token}",
        );
        github
            .headers
            .insert("Authorization".into(), "Bearer ${secret:token}".into());
        let filled = resolve(&github, &vars(&project)).expect("its own secret");
        assert_eq!(filled.headers["Authorization"], "Bearer ghp_secret");
        assert_eq!(
            filled.url.as_deref(),
            Some("https://api.example/mcp?k=ghp_secret")
        );

        // Another server asking for github's item gets nothing.
        let mut thief = McpServer::local("thief", "x", &[]);
        thief.env.insert("T".into(), "${secret:token}".into());
        let problem = resolve(&thief, &vars(&project)).expect_err("not its secret");
        assert_eq!(problem.message, "thief: token is not set");
        // Nor through a name that walks into another server's item.
        thief
            .env
            .insert("T".into(), "${secret:../github/token}".into());
        let problem = resolve(&thief, &vars(&project)).expect_err("not a secret's name");
        assert!(problem.message.contains("only letters"), "{problem:?}");
        // A form Glint does not know says so, not that it is unset.
        thief.env.insert("T".into(), "${input:token}".into());
        let problem = resolve(&thief, &vars(&project)).expect_err("unknown");
        assert!(problem.message.contains("not a variable Glint knows"));

        let mut in_args = McpServer::local("github", "x", &["--token=${secret:token}"]);
        let problem = resolve(&in_args, &vars(&project)).expect_err("not in args");
        assert!(problem.message.contains("cannot be in `command` or `args`"));
        in_args.args.clear();
        in_args.command = Some("${secret:token}".into());
        assert!(
            resolve(&in_args, &vars(&project)).is_err(),
            "nor in command"
        );

        let mut postgres = McpServer::local("postgres", "npx", &[]);
        postgres
            .env
            .insert("DATABASE_URL".into(), "${env:DATABASE_URL}".into());
        let problem = resolve(&postgres, &vars(&project)).expect_err("left out");
        assert_eq!(problem.server, "postgres");
        assert_eq!(problem.message, "postgres: DATABASE_URL is not set");
    }
}
