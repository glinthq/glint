//! What a Glint extension may do, in sentences Glint writes from its manifest. The author does not
//! write them, so they cannot differ from what happens.
//!
//! - each download: what, which version, its size when known, from where,
//!   how it is checked;
//! - each program it runs: as what (a language server, a formatter, a tool
//!   Glint's code drives), for which files, "in trusted folders, with your
//!   user's rights";
//! - code: that it runs in Glint's sandbox, and each thing it may do beyond it;
//! - each kind of contribution: "Color themes: Dracula, Dracula Soft".
//!
//! A sentence keeps what it says ([`Said`]) and is worded when it is shown, in the interface's
//! language: the language can change while the sentence is kept.
//!
//! Each sentence has an identity: what it is, without versions and sizes, and in no language. For a
//! download, its host and its package or repository (and a GitHub asset's name, its version taken
//! out); for a program, its path and what it runs as; for a contribution, its kind. The store
//! compares identities to tell when an update asks for more.

use glint_l10n::{Locale, tr};

use super::download::System;
use super::manifest::PanelAccess;
use super::manifest::{
    DownloadSource, FormatterContribution, FormatterProgram, Hook, Host, Manifest, McpProgram,
    McpRun, Program, Project,
};
use crate::tools::Tool;

/// One thing an extension may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sentence {
    /// What it is, without versions, sizes or a language: two sentences with
    /// the same identity ask for the same thing, and an accepted version
    /// records these.
    pub identity: String,
    /// What it says, before it is worded.
    pub said: Said,
}

/// What a permission sentence says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// "Downloads {file} {version} (9.3 MB) from {host}, {checksum} checked".
    Downloads {
        /// The package or the asset.
        file: String,
        /// Its version.
        version: String,
        /// Its size in bytes, when it is known.
        size: Option<u64>,
        /// Where it comes from.
        from: Registry,
    },
    /// "Has no build of {name} for this system ({system})".
    NoBuild {
        /// The package or the repository.
        name: String,
        /// The system, as a manifest names it.
        system: &'static str,
    },
    /// "Runs {what} as {role}, in trusted folders, with your user's rights".
    Runs {
        /// The program.
        what: What,
        /// What Glint runs it as.
        role: Role,
    },
    /// "Color themes: Dracula, Dracula Soft": their labels.
    ColorThemes(Vec<String>),
    /// "File icon themes: …": their labels.
    IconThemes(Vec<String>),
    /// Syntax highlighting, naming the languages a person can open.
    Grammars(Vec<String>),
    /// "Snippets for Rust and Go": the languages' names. `None`, when one is
    /// for every language: "Snippets".
    Snippets(Option<Vec<String>>),
    /// "Connects your agents to {host}": a remote MCP server.
    Connects {
        /// The server's host.
        host: String,
    },
    /// How a remote MCP server is signed in to: through Glint (OAuth), once for every agent, with a
    /// token kept in the keychain, or either.
    SignsIn {
        /// The agents sign in with OAuth.
        oauth: bool,
        /// What the vendor calls the token: "Linear API key".
        token: Option<String>,
    },
    /// "Runs {program} as an MCP server for your agents, with your user's rights".
    RunsMcp(McpWhat),
    /// "Runs code in Glint's sandbox".
    RunsCode,
    /// "May run {program}": a name in `permissions.programs`.
    MayRun(String),
    /// "May read the project's files": `permissions.files`.
    MayReadProject,
    /// An extension supplies a native panel.
    Panel {
        /// The tool's name in the default language.
        title: String,
        /// Its name in Russian, if the extension supplies one.
        ru: Option<String>,
    },
    /// Access granted to a panel, independently reviewed on updates.
    PanelAccess(PanelAccess),
    /// "Shows .excalidraw files in a view of its own": a pattern of `contributes.views`.
    ShowsFiles(String),
    /// The view may also change the text of files matching this pattern.
    EditsFiles(String),
}

/// The program a local MCP server runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpWhat {
    /// `npx -y <package>@<version>`.
    Npx(String),
    /// `uvx <package>==<version>`.
    Uvx(String),
    /// A program of the extension's downloads.
    Download {
        /// Its file name: `github-mcp-server`.
        program: String,
        /// Where it comes from.
        from: Registry,
    },
}

/// Where a download comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registry {
    /// registry.npmjs.org, whose SHA-512 is checked.
    Npm,
    /// github.com, a release's asset, whose SHA-256 is checked.
    GitHub,
}

impl Registry {
    fn host(self) -> &'static str {
        match self {
            Registry::Npm => "registry.npmjs.org",
            Registry::GitHub => "github.com",
        }
    }

    fn checksum(self) -> &'static str {
        match self {
            Registry::Npm => "SHA-512",
            Registry::GitHub => "SHA-256",
        }
    }
}

/// The program a "Runs" sentence names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// The download's program, said just before: "it", "it with Node.js".
    Download {
        /// Node.js runs it.
        with_node: bool,
    },
    /// A program or a formatter by its name: "shfmt", "Mine with Node.js".
    Named {
        /// The name.
        name: String,
        /// Node.js runs it.
        with_node: bool,
    },
    /// "{name} from PATH".
    FromPath(String),
    /// "{name} from the project or PATH".
    FromProjectOrPath(String),
    /// "the project's {path}".
    InProject(String),
    /// "the project's {path}, found from its {package} package,".
    Resolved {
        /// The file.
        path: String,
        /// The package it is found from.
        package: String,
    },
}

/// What Glint runs a program as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// The language server of these languages (their names).
    LanguageServer(Vec<String>),
    /// The formatter of these languages (their names).
    Formatter(Vec<String>),
    /// A tool Glint's code drives.
    Tool(Tool),
}

fn panel_title<'a>(title: &'a str, ru: Option<&'a str>, locale: Locale) -> &'a str {
    if locale == Locale::Ru {
        ru.unwrap_or(title)
    } else {
        title
    }
}

impl Sentence {
    /// The sentence in `locale`: "Downloads typescript-darwin-arm64 7.0.2
    /// (9.3 MB) from registry.npmjs.org, SHA-512 checked".
    pub fn text(&self, locale: Locale) -> String {
        match &self.said {
            Said::Downloads {
                file,
                version,
                size,
                from,
            } => tr!(
                locale,
                "Downloads {file} {version}{size} from {host}, {checksum} checked",
                file = file,
                version = version,
                size = in_brackets(*size, locale),
                host = from.host(),
                checksum = from.checksum()
            ),
            Said::NoBuild { name, system } => tr!(
                locale,
                "Has no build of {name} for this system ({system})",
                name = name,
                system = system
            ),
            Said::Runs { what, role } => tr!(
                locale,
                "Runs {what} as {role}, in trusted folders, with your user's rights",
                what = what.text(locale),
                role = role.text(locale)
            ),
            Said::ColorThemes(labels) => {
                tr!(locale, "Color themes: {names}", names = labels.join(", "))
            }
            Said::IconThemes(labels) => tr!(
                locale,
                "File icon themes: {names}",
                names = labels.join(", ")
            ),
            Said::Grammars(labels) => tr!(
                locale,
                "Syntax highlighting for {languages}",
                languages = and_list(labels, locale)
            ),
            Said::Snippets(Some(languages)) => tr!(
                locale,
                "Snippets for {languages}",
                languages = and_list(languages, locale)
            ),
            Said::Snippets(None) => tr!(locale, "Snippets", in "permission").to_string(),
            Said::Connects { host } => {
                tr!(locale, "Connects your agents to {host}", host = host)
            }
            Said::SignsIn {
                oauth: true,
                token: Some(label),
            } => tr!(
                locale,
                "Signs in through Glint (OAuth), once for every agent, or with a {token} kept in your keychain.",
                token = label
            ),
            Said::SignsIn {
                oauth: true,
                token: None,
            } => tr!(
                locale,
                "Signs in through Glint (OAuth), once for every agent."
            )
            .to_string(),
            Said::SignsIn {
                oauth: false,
                token,
            } => tr!(
                locale,
                "Signs in with a {token} kept in your keychain.",
                token = token.as_deref().unwrap_or_default()
            ),
            Said::RunsMcp(McpWhat::Npx(spec)) => tr!(
                locale,
                "Runs {program} as an MCP server for your agents, with your user's rights. npm fetches the package and its dependencies.",
                program = format!("npx -y {spec}")
            ),
            Said::RunsMcp(McpWhat::Uvx(spec)) => tr!(
                locale,
                "Runs {program} as an MCP server for your agents, with your user's rights. uv fetches the package and its dependencies.",
                program = format!("uvx {spec}")
            ),
            Said::RunsMcp(McpWhat::Download { program, from }) => tr!(
                locale,
                "Runs {program}, downloaded from {host} ({checksum} checked), as an MCP server for your agents, with your user's rights.",
                program = program,
                host = from.host(),
                checksum = from.checksum()
            ),
            Said::Panel { title, ru } => tr!(
                locale,
                "Adds the {name} panel",
                name = panel_title(title, ru.as_deref(), locale)
            ),
            Said::PanelAccess(PanelAccess::Chats) => tr!(
                locale,
                "Reads live chat titles, questions and activity in trusted projects"
            )
            .to_string(),
            Said::PanelAccess(PanelAccess::Tasks) => tr!(
                locale,
                "Reads tasks and pull request status in trusted projects"
            )
            .to_string(),
            Said::PanelAccess(PanelAccess::Reply) => {
                tr!(locale, "Lets you answer chat questions from the panel").to_string()
            }
            Said::PanelAccess(PanelAccess::Storage) => {
                tr!(locale, "Keeps panel data on this device").to_string()
            }
            Said::PanelAccess(PanelAccess::Notifications) => {
                tr!(locale, "Shows panel notifications").to_string()
            }
            Said::RunsCode => tr!(locale, "Runs code in Glint's sandbox").to_string(),
            Said::MayRun(program) => tr!(locale, "May run {program}", program = program),
            Said::MayReadProject => tr!(locale, "May read the project's files").to_string(),
            Said::ShowsFiles(pattern) => tr!(
                locale,
                "Shows {files} files in a view of its own",
                files = files_of(pattern)
            ),
            Said::EditsFiles(pattern) => tr!(
                locale,
                "Shows and changes {files} files in a view of its own",
                files = files_of(pattern)
            ),
        }
    }

    /// What an update "also wants to" do, in `locale`: "Download …", "Run …",
    /// "Give snippets for Markdown".
    pub fn wanted(&self, locale: Locale) -> String {
        match &self.said {
            Said::Downloads {
                file,
                version,
                size,
                from,
            } => tr!(
                locale,
                "Download {file} {version}{size} from {host}, {checksum} checked",
                file = file,
                version = version,
                size = in_brackets(*size, locale),
                host = from.host(),
                checksum = from.checksum()
            ),
            Said::NoBuild { name, system } => tr!(
                locale,
                "Have no build of {name} for this system ({system})",
                name = name,
                system = system
            ),
            Said::Runs { what, role } => tr!(
                locale,
                "Run {what} as {role}, in trusted folders, with your user's rights",
                what = what.text(locale),
                role = role.text(locale)
            ),
            Said::ColorThemes(labels) => tr!(
                locale,
                "Give color themes: {names}",
                names = labels.join(", ")
            ),
            Said::IconThemes(labels) => tr!(
                locale,
                "Give file icon themes: {names}",
                names = labels.join(", ")
            ),
            Said::Grammars(labels) => tr!(
                locale,
                "Highlight syntax for {languages}",
                languages = and_list(labels, locale)
            ),
            Said::Snippets(Some(languages)) => tr!(
                locale,
                "Give snippets for {languages}",
                languages = and_list(languages, locale)
            ),
            Said::Snippets(None) => tr!(locale, "Give snippets").to_string(),
            Said::Connects { host } => {
                tr!(locale, "Connect your agents to {host}", host = host)
            }
            Said::SignsIn {
                oauth: true,
                token: Some(label),
            } => tr!(
                locale,
                "Sign in through Glint (OAuth), once for every agent, or with a {token} kept in your keychain",
                token = label
            ),
            Said::SignsIn {
                oauth: true,
                token: None,
            } => tr!(
                locale,
                "Sign in through Glint (OAuth), once for every agent"
            )
            .to_string(),
            Said::SignsIn {
                oauth: false,
                token,
            } => tr!(
                locale,
                "Sign in with a {token} kept in your keychain",
                token = token.as_deref().unwrap_or_default()
            ),
            Said::RunsMcp(McpWhat::Npx(spec)) => tr!(
                locale,
                "Run {program} as an MCP server for your agents, with your user's rights",
                program = format!("npx -y {spec}")
            ),
            Said::RunsMcp(McpWhat::Uvx(spec)) => tr!(
                locale,
                "Run {program} as an MCP server for your agents, with your user's rights",
                program = format!("uvx {spec}")
            ),
            Said::RunsMcp(McpWhat::Download { program, from }) => tr!(
                locale,
                "Run {program}, downloaded from {host} ({checksum} checked), as an MCP server for your agents, with your user's rights",
                program = program,
                host = from.host(),
                checksum = from.checksum()
            ),
            Said::Panel { title, ru } => tr!(
                locale,
                "Add the {name} panel",
                name = panel_title(title, ru.as_deref(), locale)
            ),
            Said::PanelAccess(PanelAccess::Chats) => tr!(
                locale,
                "Read live chat titles, questions and activity in trusted projects"
            )
            .to_string(),
            Said::PanelAccess(PanelAccess::Tasks) => tr!(
                locale,
                "Read tasks and pull request status in trusted projects"
            )
            .to_string(),
            Said::PanelAccess(PanelAccess::Reply) => {
                tr!(locale, "Let you answer chat questions from the panel").to_string()
            }
            Said::PanelAccess(PanelAccess::Storage) => {
                tr!(locale, "Keep panel data on this device").to_string()
            }
            Said::PanelAccess(PanelAccess::Notifications) => {
                tr!(locale, "Show panel notifications").to_string()
            }
            Said::RunsCode => tr!(locale, "Run code in Glint's sandbox").to_string(),
            Said::MayRun(program) => tr!(locale, "Run {program}", program = program),
            Said::MayReadProject => tr!(locale, "Read the project's files").to_string(),
            Said::ShowsFiles(pattern) => tr!(
                locale,
                "Show {files} files in a view of its own",
                files = files_of(pattern)
            ),
            Said::EditsFiles(pattern) => tr!(
                locale,
                "Show and change {files} files in a view of its own",
                files = files_of(pattern)
            ),
        }
    }
}

/// The files of a view's `pattern` as people name them: `.excalidraw` for `*.excalidraw`, else the
/// pattern.
fn files_of(pattern: &str) -> &str {
    match pattern.strip_prefix('*') {
        Some(ending) if ending.starts_with('.') && !ending.contains(['*', '?']) => ending,
        _ => pattern,
    }
}

impl What {
    fn text(&self, locale: Locale) -> String {
        match self {
            What::Download { with_node: false } => tr!(locale, "it", in "permission").to_string(),
            What::Download { with_node: true } => tr!(locale, "it with Node.js").to_string(),
            What::Named {
                name,
                with_node: false,
            } => name.clone(),
            What::Named {
                name,
                with_node: true,
            } => tr!(locale, "{name} with Node.js", name = name),
            What::FromPath(name) => tr!(locale, "{name} from PATH", name = name),
            What::FromProjectOrPath(name) => {
                tr!(locale, "{name} from the project or PATH", name = name)
            }
            What::InProject(path) => tr!(locale, "the project's {path}", path = path),
            What::Resolved { path, package } => tr!(
                locale,
                "the project's {path}, found from its {package} package,",
                path = path,
                package = package
            ),
        }
    }
}

impl Role {
    fn text(&self, locale: Locale) -> String {
        match self {
            Role::LanguageServer(languages) => tr!(
                locale,
                "the language server of {languages} files",
                languages = and_list(languages, locale)
            ),
            Role::Formatter(languages) => tr!(
                locale,
                "the formatter of {languages} files",
                languages = and_list(languages, locale)
            ),
            Role::Tool(tool) => tool.role(locale).to_string(),
        }
    }
}

/// `bytes` for people: `9.3 MB`, `512 KB` (powers of ten, as download pages
/// write them).
pub fn size(bytes: u64) -> String {
    size_in(bytes, Locale::En)
}

/// [`size`] as `locale` writes it: «9,3 МБ».
fn size_in(bytes: u64, locale: Locale) -> String {
    if bytes >= 1_000_000 {
        let number = format!("{:.1}", bytes as f64 / 1_000_000.0);
        let number = match locale {
            Locale::En => number,
            Locale::Ru => number.replace('.', ","),
        };
        tr!(locale, "{number} MB", number = number)
    } else {
        tr!(locale, "{number} KB", number = bytes.div_ceil(1000).max(1))
    }
}

/// " (9.3 MB)", or nothing for a size not known.
fn in_brackets(bytes: Option<u64>, locale: Locale) -> String {
    bytes
        .map(|bytes| format!(" ({})", size_in(bytes, locale)))
        .unwrap_or_default()
}

/// `items` joined as a sentence of `locale` lists them: `A`, `A and B`,
/// `A, B and C`.
pub fn and_list(items: &[String], locale: Locale) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => tr!(
            locale,
            "{rest} and {last}",
            rest = rest.join(", "),
            last = last
        ),
    }
}

/// The languages of `ids` by name, each once.
fn languages(ids: &[String], host: &Host) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for id in ids {
        let name = host.language_name(id).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A local server's package without its version.
fn server_package(run: &McpRun) -> &str {
    match run {
        McpRun::Local { program, .. } => program.package(),
        McpRun::Remote { .. } => "",
    }
}

fn runs(what: What, role: Role) -> Said {
    Said::Runs { what, role }
}

fn server_of(languages_of: &[String], host: &Host) -> Role {
    Role::LanguageServer(languages(languages_of, host))
}

fn formatter_of(formatter: &FormatterContribution, host: &Host) -> Role {
    Role::Formatter(languages(&formatter.languages, host))
}

/// `program` without the download's version, so a new version of the same
/// download keeps the identity.
fn versionless(program: &str, version: &str) -> String {
    if version.is_empty() {
        program.to_string()
    } else {
        program.replace(version, "{version}")
    }
}

/// The highlighting a pack supplies, for its store listing and permissions.
pub fn highlighting(manifest: &Manifest) -> Option<Sentence> {
    (!manifest.grammars.is_empty()).then(|| Sentence {
        identity: "grammars".into(),
        said: Said::Grammars(
            manifest
                .grammar_languages()
                .map(|language| language.label.clone())
                .collect(),
        ),
    })
}

/// The sentences of `manifest` for `system`. `size_of` gives a download's size in bytes when it is
/// known (the store's index says it).
pub fn sentences(
    manifest: &Manifest,
    system: System,
    host: &Host,
    size_of: &dyn Fn(&str) -> Option<u64>,
) -> Vec<Sentence> {
    let mut out = Vec::new();
    for download in &manifest.downloads {
        let (said, identity, program) = match &download.source {
            DownloadSource::Npm {
                package,
                version,
                program,
                integrity,
            } => {
                let package = system.fill(package);
                let short = package.rsplit('/').next().unwrap_or(&package).to_string();
                let identity = format!("download registry.npmjs.org {package}");
                if integrity.contains_key(system.name()) {
                    (
                        Said::Downloads {
                            file: short,
                            version: version.clone(),
                            size: size_of(&download.name),
                            from: Registry::Npm,
                        },
                        identity,
                        Some(system.fill(program)),
                    )
                } else {
                    let said = Said::NoBuild {
                        name: short,
                        system: system.name(),
                    };
                    (said, identity, None)
                }
            }
            DownloadSource::GitHub {
                repository, assets, ..
            } => match assets.get(system.name()) {
                Some(asset) => {
                    let version = download.version();
                    let file = system.fill(&asset.file);
                    // The asset's name without its version: a new version of
                    // the same file is the same thing.
                    let named = if version.is_empty() {
                        file.clone()
                    } else {
                        file.replace(version, "{version}")
                    };
                    (
                        Said::Downloads {
                            file,
                            version: version.to_string(),
                            size: size_of(&download.name),
                            from: Registry::GitHub,
                        },
                        format!("download github.com {repository} {named}"),
                        Some(system.fill(&asset.program)),
                    )
                }
                None => (
                    Said::NoBuild {
                        name: repository.clone(),
                        system: system.name(),
                    },
                    format!("download github.com {repository}"),
                    None,
                ),
            },
        };
        out.push(Sentence { identity, said });
        let Some(program) = program else {
            continue;
        };
        let with_node = download.runs_with_node;
        // A `command` hook may name any of its extension's downloads.
        for server in &manifest.language_servers {
            if server.hooks.contains(&Hook::Command) {
                out.push(Sentence {
                    identity: format!("runs {}:{program} as a language server", download.name),
                    said: runs(
                        What::Download { with_node: false },
                        server_of(&server.languages, host),
                    ),
                });
            }
        }
        for server in &manifest.language_servers {
            if server
                .download
                .as_ref()
                .is_some_and(|from| from.from == download.name)
            {
                out.push(Sentence {
                    identity: format!("runs {}:{program} as a language server", download.name),
                    said: runs(
                        What::Download { with_node },
                        server_of(&server.languages, host),
                    ),
                });
            }
        }
        let program = versionless(&program, download.version());
        for tool in &manifest.tools {
            if tool.download == download.name {
                out.push(Sentence {
                    identity: format!(
                        "runs {}:{program} as the tool {}",
                        download.name,
                        tool.tool.id()
                    ),
                    said: runs(What::Download { with_node }, Role::Tool(tool.tool)),
                });
            }
        }
        for formatter in &manifest.formatters {
            if formatter.program == FormatterProgram::Download(download.name.clone()) {
                let what = What::Named {
                    name: formatter.name.clone(),
                    with_node,
                };
                out.push(Sentence {
                    identity: format!("runs {}:{program} as a formatter", download.name),
                    said: runs(what, formatter_of(formatter, host)),
                });
            }
        }
        for server in &manifest.mcp_servers {
            if matches!(&server.run, McpRun::Local { program: McpProgram::Download(name), .. } if *name == download.name)
            {
                let file = program.rsplit('/').next().unwrap_or(&program);
                let file = file.strip_suffix(".exe").unwrap_or(file);
                let from = match download.source {
                    DownloadSource::Npm { .. } => Registry::Npm,
                    DownloadSource::GitHub { .. } => Registry::GitHub,
                };
                out.push(Sentence {
                    identity: format!("runs {}:{program} as an MCP server", download.name),
                    said: Said::RunsMcp(McpWhat::Download {
                        program: file.replace("{version}", download.version()),
                        from,
                    }),
                });
            }
        }
    }
    for server in &manifest.language_servers {
        for program in &server.programs {
            let (what, identity) = match program {
                Program::Name { name, project, .. } => {
                    let what = match project {
                        Project::None => What::FromPath(name.clone()),
                        Project::Node | Project::Python => What::FromProjectOrPath(name.clone()),
                    };
                    (what, format!("runs {name} as a language server"))
                }
                Program::Path { path, .. } => (
                    What::InProject(path.clone()),
                    format!("runs project {path} as a language server"),
                ),
                Program::Resolve { resolve, from, .. } => (
                    What::Resolved {
                        path: system.fill(resolve),
                        package: from.clone(),
                    },
                    format!("runs project {resolve} as a language server"),
                ),
            };
            out.push(Sentence {
                identity,
                said: runs(what, server_of(&server.languages, host)),
            });
        }
    }
    for formatter in &manifest.formatters {
        let FormatterProgram::Name { name, project } = &formatter.program else {
            continue;
        };
        // The program that runs, whatever the formatter calls itself.
        let what = match project {
            Project::None => What::Named {
                name: name.clone(),
                with_node: false,
            },
            Project::Node | Project::Python => What::FromProjectOrPath(name.clone()),
        };
        out.push(Sentence {
            identity: format!("runs {name} as a formatter"),
            said: runs(what, formatter_of(formatter, host)),
        });
    }
    for server in &manifest.mcp_servers {
        match &server.run {
            McpRun::Remote { .. } => {
                let host = server.host().unwrap_or_default().to_string();
                out.push(Sentence {
                    identity: format!("mcp connects {host}"),
                    said: Said::Connects { host },
                });
                if let Some(sign_in) = &server.sign_in {
                    out.push(Sentence {
                        identity: format!("mcp {} signs in", server.name),
                        said: Said::SignsIn {
                            oauth: sign_in.oauth,
                            token: sign_in.token.as_ref().map(|token| token.label.clone()),
                        },
                    });
                }
            }
            McpRun::Local {
                program: McpProgram::Npx(spec),
                ..
            } => out.push(Sentence {
                identity: format!("mcp runs npx {}", server_package(&server.run)),
                said: Said::RunsMcp(McpWhat::Npx(spec.clone())),
            }),
            McpRun::Local {
                program: McpProgram::Uvx(spec),
                ..
            } => out.push(Sentence {
                identity: format!("mcp runs uvx {}", server_package(&server.run)),
                said: Said::RunsMcp(McpWhat::Uvx(spec.clone())),
            }),
            // Said with its download, above.
            McpRun::Local {
                program: McpProgram::Download(_),
                ..
            } => {}
        }
    }
    if manifest.code.is_some() {
        out.push(Sentence {
            identity: "runs code".into(),
            said: Said::RunsCode,
        });
        for program in &manifest.permissions.programs {
            out.push(Sentence {
                identity: format!("may run {program}"),
                said: Said::MayRun(program.clone()),
            });
        }
        if manifest.permissions.project_files {
            out.push(Sentence {
                identity: "may read the project".into(),
                said: Said::MayReadProject,
            });
        }
    }
    for panel in &manifest.panels {
        out.push(Sentence {
            identity: format!("panel {}", panel.id),
            said: Said::Panel {
                title: panel.title.clone(),
                ru: panel.ru.clone(),
            },
        });
        for &access in &panel.access {
            out.push(Sentence {
                identity: format!("panel {} {}", panel.id, access.name()),
                said: Said::PanelAccess(access),
            });
        }
    }
    // A file may have both a preview and an editor. Say what the extension
    // can do once, in the order the patterns first appeared.
    let editable: std::collections::BTreeSet<_> = manifest
        .views
        .iter()
        .filter(|view| manifest.editable_views.contains_key(&view.id))
        .flat_map(|view| &view.files)
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for pattern in manifest.views.iter().flat_map(|view| &view.files) {
        if !seen.insert(pattern) {
            continue;
        }
        out.push(if editable.contains(pattern) {
            Sentence {
                identity: format!("edits {pattern}"),
                said: Said::EditsFiles(pattern.clone()),
            }
        } else {
            Sentence {
                identity: format!("shows {pattern}"),
                said: Said::ShowsFiles(pattern.clone()),
            }
        });
    }
    if !manifest.themes.is_empty() {
        let labels = manifest.themes.iter().map(|t| t.label.clone()).collect();
        out.push(Sentence {
            identity: "color themes".into(),
            said: Said::ColorThemes(labels),
        });
    }
    if !manifest.icon_themes.is_empty() {
        let labels = manifest
            .icon_themes
            .iter()
            .map(|t| t.label.clone())
            .collect();
        out.push(Sentence {
            identity: "file icon themes".into(),
            said: Said::IconThemes(labels),
        });
    }
    if let Some(highlighting) = highlighting(manifest) {
        out.push(highlighting);
    }
    if !manifest.snippets.is_empty() {
        let every = manifest.snippets.iter().all(|s| s.language.is_some());
        let ids: Vec<String> = manifest
            .snippets
            .iter()
            .filter_map(|s| s.language.clone())
            .collect();
        out.push(Sentence {
            identity: "snippets".into(),
            said: Said::Snippets(every.then(|| languages(&ids, host))),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glint::test_host;
    use crate::tools::Arch;
    use glint_platform::Platform;
    use std::path::Path;

    const TYPESCRIPT: &str =
        include_str!("../../tests/fixtures/glint/typescript/glint-extension.json");
    const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SHA512: &str = "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==";

    fn read(text: &str) -> Manifest {
        Manifest::parse(Path::new("/ext"), text, &test_host()).expect("reads")
    }

    fn texts(sentences: &[Sentence]) -> Vec<String> {
        sentences.iter().map(|s| s.text(Locale::En)).collect()
    }

    /// What code may do, in both languages; an update that asks for one thing more waits for the
    /// person.
    #[test]
    fn code_sentences() {
        use crate::store::permissions::new_sentences;
        let system = System::new(Platform::Mac, Arch::Aarch64);
        let host = test_host();
        let manifest = |permissions: &str, hooks: &str, downloads: &str| {
            read(&format!(
                r#"{{ "id": "lua-tools", "name": "Lua Tools", "version": "1.0.0", "publisher": "glint",
                  "description": "Lua.", "license": "MIT",
                  "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                  "code": {{ "wasm": "extension.wasm", "api": "0.1" }}, "permissions": {{ {permissions} }},
                  "contributes": {{ "languageServers": [{{ "id": "lua", "name": "Lua", "languages": ["markdown"],
                    "hooks": [{hooks}] }}] }}, "downloads": {{ {downloads} }} }}"#
            ))
        };
        let said = |manifest: &Manifest| sentences(manifest, system, &host, &|_| None);
        let little = said(&manifest("", r#""workspaceConfiguration""#, ""));
        assert_eq!(texts(&little), ["Runs code in Glint's sandbox"]);
        let all = said(&manifest(
            r#""programs": ["lua-language-server"], "files": ["project"]"#,
            r#""command""#,
            "",
        ));
        assert_eq!(
            texts(&all),
            [
                "Runs code in Glint's sandbox",
                "May run lua-language-server",
                "May read the project's files",
            ]
        );
        let russian: Vec<String> = all.iter().map(|s| s.text(Locale::Ru)).collect();
        assert_eq!(
            russian,
            [
                "Выполняет код в песочнице Glint",
                "Может запускать lua-language-server",
                "Может читать файлы проекта",
            ]
        );
        let wanted: Vec<String> = all.iter().map(|s| s.wanted(Locale::En)).collect();
        assert_eq!(
            wanted,
            [
                "Run code in Glint's sandbox",
                "Run lua-language-server",
                "Read the project's files",
            ]
        );
        let accepted: Vec<String> = little.iter().map(|s| s.identity.clone()).collect();
        assert_eq!(new_sentences(&accepted, &all).len(), 2);
        assert_eq!(new_sentences(&accepted, &little).len(), 0);

        // A `command` hook may run what its extension downloads, and that is said.
        let download = format!(
            r#""ls": {{ "github": "someone/ls", "tag": "v1.0.0", "assets": {{ "macos-aarch64":
               {{ "file": "ls.tar.gz", "sha256": "{SHA256}", "program": "bin/ls" }} }} }}"#
        );
        let downloaded = said(&manifest("", r#""command""#, &download));
        assert_eq!(
            texts(&downloaded)[1],
            "Runs it as the language server of Markdown files, in trusted folders, with your user's rights"
        );
        let unhooked = said(&manifest("", r#""workspaceConfiguration""#, &download));
        assert_eq!(texts(&unhooked).len(), 2, "{:?}", texts(&unhooked));
    }

    #[test]
    fn editable_views_ask_for_permission_once_per_pattern() {
        use crate::store::permissions::new_sentences;
        let said = |editable: bool| {
            let manifest = read(&format!(
                r#"{{ "id": "board", "name": "Board", "version": "1.0.0", "publisher": "glint",
                  "description": "Drawings.", "license": "MIT",
                  "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                  "code": {{ "wasm": "extension.wasm", "api": "0.3" }},
                  "contributes": {{ "views": [
                    {{ "id": "board.preview", "title": "Preview", "files": ["*.board", "*.preview"] }},
                    {{ "id": "board.view", "title": "Board", "files": ["*.board"], "edits": {editable} }}
                  ] }} }}"#
            ));
            sentences(
                &manifest,
                System::new(Platform::Mac, Arch::Aarch64),
                &test_host(),
                &|_| None,
            )
        };
        let old: Vec<_> = said(false).into_iter().map(|s| s.identity).collect();
        let current = said(true);
        assert_eq!(current.len(), 3);
        let extra = new_sentences(&old, &current);
        assert_eq!(extra.len(), 1);
        assert_eq!(
            extra[0].text(Locale::En),
            "Shows and changes .board files in a view of its own"
        );
        assert_eq!(
            extra[0].text(Locale::Ru),
            "Показывает и изменяет файлы .board в своём виде"
        );
        assert_eq!(
            extra[0].wanted(Locale::En),
            "Show and change .board files in a view of its own"
        );
        assert_eq!(
            extra[0].wanted(Locale::Ru),
            "показывать и изменять файлы .board в своём виде"
        );
    }

    /// Every kind of file a view shows is said, in both languages, and an update that shows one
    /// more waits for the person.
    #[test]
    fn a_view_says_its_files() {
        use crate::store::permissions::new_sentences;
        let system = System::new(Platform::Mac, Arch::Aarch64);
        let host = test_host();
        let said = |views: &str| {
            let manifest = read(&format!(
                r#"{{ "id": "excalidraw", "name": "Excalidraw", "version": "1.0.0", "publisher": "glint",
                  "description": "Drawings.", "license": "MIT",
                  "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                  "code": {{ "wasm": "extension.wasm", "api": "0.2" }},
                  "contributes": {{ "views": [{views}] }} }}"#
            ));
            sentences(&manifest, system, &host, &|_| None)
        };
        let one = said(
            r#"{ "id": "excalidraw.drawing", "title": "Drawing", "files": ["*.excalidraw"] }"#,
        );
        assert_eq!(
            texts(&one),
            [
                "Runs code in Glint's sandbox",
                "Shows .excalidraw files in a view of its own",
            ]
        );
        let more = said(
            r#"{ "id": "excalidraw.drawing", "title": "Drawing", "files": ["*.excalidraw", "Board*"] },
               { "id": "excalidraw.dark", "title": "Dark", "files": ["*.excalidraw"] }"#,
        );
        assert_eq!(texts(&more).len(), 3, "{:?}", texts(&more));
        let accepted: Vec<String> = one.iter().map(|s| s.identity.clone()).collect();
        let new = new_sentences(&accepted, &more);
        assert_eq!(new.len(), 1);
        assert_eq!(
            new[0].wanted(Locale::En),
            "Show Board* files in a view of its own"
        );
        assert_eq!(
            one[1].text(Locale::Ru),
            "Показывает файлы .excalidraw в своём виде"
        );
        assert_eq!(new_sentences(&accepted, &one).len(), 0);
    }

    /// What a remote, an `npx`, a `uvx` and a download connector ask for, as it is shown and as an
    /// update says it also wants it. An identity names the host or the package and no version, so
    /// that only another host or package asks again.
    #[test]
    fn mcp_server_sentences() {
        let mac = System::new(Platform::Mac, Arch::Aarch64);
        let token = |label: &str| {
            format!(
                r#""token": {{ "header": "Authorization", "value": "Bearer {{token}}",
                     "label": "{label}", "create": "https://vendor.example/tokens" }}"#
            )
        };
        let remote = |name: &str, url: &str, sign_in: &str| {
            format!(
                r#"{{ "name": "{name}", "remote": {{ "url": "{url}" }}, "signIn": {{ {sign_in} }} }}"#
            )
        };
        let linear = format!(r#""oauth": true, {}"#, token("Linear API key"));
        for (server, expected) in [
            (
                remote("linear", "https://mcp.linear.app/mcp", &linear),
                &[
                    (
                        "mcp connects mcp.linear.app",
                        "Connects your agents to mcp.linear.app",
                        "Connect your agents to mcp.linear.app",
                    ),
                    (
                        "mcp linear signs in",
                        "Signs in through Glint (OAuth), once for every agent, or with a Linear \
                         API key kept in your keychain.",
                        "Sign in through Glint (OAuth), once for every agent, or with a Linear \
                         API key kept in your keychain",
                    ),
                ][..],
            ),
            (
                remote("sentry", "https://mcp.sentry.dev/mcp", r#""oauth": true"#),
                &[
                    (
                        "mcp connects mcp.sentry.dev",
                        "Connects your agents to mcp.sentry.dev",
                        "Connect your agents to mcp.sentry.dev",
                    ),
                    (
                        "mcp sentry signs in",
                        "Signs in through Glint (OAuth), once for every agent.",
                        "Sign in through Glint (OAuth), once for every agent",
                    ),
                ],
            ),
            (
                remote(
                    "github",
                    "https://api.githubcopilot.com/mcp/",
                    &token("GitHub token"),
                ),
                &[
                    (
                        "mcp connects api.githubcopilot.com",
                        "Connects your agents to api.githubcopilot.com",
                        "Connect your agents to api.githubcopilot.com",
                    ),
                    (
                        "mcp github signs in",
                        "Signs in with a GitHub token kept in your keychain.",
                        "Sign in with a GitHub token kept in your keychain",
                    ),
                ],
            ),
            (
                r#"{ "name": "playwright", "local": { "npx": "@playwright/mcp@0.0.70" } }"#.into(),
                &[(
                    "mcp runs npx @playwright/mcp",
                    "Runs npx -y @playwright/mcp@0.0.70 as an MCP server for your agents, with \
                     your user's rights. npm fetches the package and its dependencies.",
                    "Run npx -y @playwright/mcp@0.0.70 as an MCP server for your agents, with \
                     your user's rights",
                )],
            ),
            (
                r#"{ "name": "git", "local": { "uvx": "mcp-server-git==2025.1.14" } }"#.into(),
                &[(
                    "mcp runs uvx mcp-server-git",
                    "Runs uvx mcp-server-git==2025.1.14 as an MCP server for your agents, with \
                     your user's rights. uv fetches the package and its dependencies.",
                    "Run uvx mcp-server-git==2025.1.14 as an MCP server for your agents, with \
                     your user's rights",
                )],
            ),
            (
                r#"{ "name": "github", "local": { "from": "server", "args": ["stdio"] } }"#.into(),
                &[
                    (
                        "download github.com github/github-mcp-server mcp-{version}.tar.gz",
                        "Downloads mcp-0.20.0.tar.gz 0.20.0 from github.com, SHA-256 checked",
                        "Download mcp-0.20.0.tar.gz 0.20.0 from github.com, SHA-256 checked",
                    ),
                    (
                        "runs server:mcp-{version}/github-mcp-server as an MCP server",
                        "Runs github-mcp-server, downloaded from github.com (SHA-256 checked), as \
                         an MCP server for your agents, with your user's rights.",
                        "Run github-mcp-server, downloaded from github.com (SHA-256 checked), as \
                         an MCP server for your agents, with your user's rights",
                    ),
                ],
            ),
        ] {
            let downloads = if server.contains("\"from\"") {
                format!(
                    r#""server": {{ "github": "github/github-mcp-server", "tag": "v0.20.0",
                         "assets": {{ "macos-aarch64": {{ "file": "mcp-0.20.0.tar.gz",
                           "sha256": "{SHA256}", "program": "mcp-0.20.0/github-mcp-server" }} }} }}"#
                )
            } else {
                String::new()
            };
            let manifest = read(&format!(
                r#"{{ "id": "conn", "name": "Conn", "version": "1.0.0", "publisher": "glint",
                  "description": "A connector.", "license": "MIT",
                  "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                  "contributes": {{ "mcpServers": [{server}] }}, "downloads": {{ {downloads} }} }}"#
            ));
            let said: Vec<(String, String, String)> =
                sentences(&manifest, mac, &test_host(), &|_| None)
                    .iter()
                    .map(|s| (s.identity.clone(), s.text(Locale::En), s.wanted(Locale::En)))
                    .collect();
            let said: Vec<(&str, &str, &str)> = said
                .iter()
                .map(|(identity, shown, wanted)| (&**identity, &**shown, &**wanted))
                .collect();
            assert_eq!(said, expected, "{server}");
        }
    }

    /// Asserts that `said` is `rows`: an identity, and the sentence in English and in Russian
    /// as `word` words it. A program's sentence ends with `…` here for the words they all end
    /// with.
    #[track_caller]
    fn assert_said(said: &[Sentence], word: fn(&Sentence, Locale) -> String, rows: &[[&str; 3]]) {
        let whole = |text: &str, end: &str| text.replace('…', end);
        for (sentence, [identity, english, russian]) in said.iter().zip(rows) {
            assert_eq!(sentence.identity, *identity);
            assert_eq!(
                word(sentence, Locale::En),
                whole(english, ", in trusted folders, with your user's rights")
            );
            assert_eq!(
                word(sentence, Locale::Ru),
                whole(
                    russian,
                    " в доверенных папках с правами вашего пользователя"
                )
            );
        }
        assert_eq!(said.len(), rows.len(), "{:?}", texts(said));
    }

    #[test]
    fn grammar_permissions_name_the_languages_but_not_embedded_scopes() {
        let manifest = read(
            r#"{ "id":"ada", "name":"Ada", "version":"1.0.0", "publisher":"me",
            "description":"Grammar.", "license":"MIT", "repository":"https://example.com/ada",
            "glint":">=0.5.0", "contributes":{"grammars":[
            {"language":"ada","label":"Ada","scopeName":"source.ada","path":"ada.json","extensions":[".ada"]},
            {"scopeName":"source.inner","path":"inner.json"}]}}"#,
        );
        let said = sentences(
            &manifest,
            System::new(Platform::Mac, Arch::Aarch64),
            &test_host(),
            &|_| None,
        );
        assert_said(
            &said,
            Sentence::text,
            &[[
                "grammars",
                "Syntax highlighting for Ada",
                "Подсветка синтаксиса для Ada",
            ]],
        );
        assert_said(
            &said,
            Sentence::wanted,
            &[[
                "grammars",
                "Highlight syntax for Ada",
                "подсвечивать синтаксис для Ada",
            ]],
        );
    }

    /// Each download, each program and each contribution has its sentence in both languages, for
    /// the system asked about. An identity has no version, size or language, so a new version of
    /// the same thing asks for nothing new.
    #[test]
    fn each_thing_is_said_in_both_languages() {
        let mac = System::new(Platform::Mac, Arch::Aarch64);
        let linux = System::new(Platform::Linux, Arch::X86_64);
        let host = test_host();

        let sized = |name: &str| (name == "tsc").then_some(9_270_373);
        assert_said(
            &sentences(&read(TYPESCRIPT), mac, &host, &sized),
            Sentence::text,
            &[
                [
                    "download registry.npmjs.org @typescript/typescript-darwin-arm64",
                    "Downloads typescript-darwin-arm64 7.0.2 (9.3 MB) from registry.npmjs.org, \
                     SHA-512 checked",
                    "Скачивает typescript-darwin-arm64 7.0.2 (9,3 МБ) с registry.npmjs.org и \
                     проверяет по SHA-512",
                ],
                [
                    "runs tsc:lib/tsc as a language server",
                    "Runs it as the language server of TypeScript, TypeScript JSX, JavaScript and \
                     JavaScript JSX files…",
                    "Запускает его как языковой сервер для файлов TypeScript, TypeScript JSX, \
                     JavaScript и JavaScript JSX…",
                ],
                [
                    "runs project @typescript/typescript-{npm-os}-{npm-cpu}/lib/tsc as a \
                     language server",
                    "Runs the project's @typescript/typescript-darwin-arm64/lib/tsc, found from \
                     its typescript package, as the language server of TypeScript, TypeScript JSX, \
                     JavaScript and JavaScript JSX files…",
                    "Запускает @typescript/typescript-darwin-arm64/lib/tsc проекта, найденный \
                     через пакет typescript, как языковой сервер для файлов TypeScript, \
                     TypeScript JSX, JavaScript и JavaScript JSX…",
                ],
            ],
        );

        let github = |repository: &str, tag: &str, file: &str, program: &str| {
            format!(
                r#""github": "{repository}", "tag": "{tag}", "assets": {{ "linux-x86_64":
                     {{ "file": "{file}", "sha256": "{SHA256}", "program": "{program}" }} }}"#
            )
        };
        let biome = github("biomejs/biome", "2.6.9", "biome-linux", "biome");
        let server = github("someone/other", "v2.1.0", "other-2.1.0.gz", "server.js");
        let ruff = github("astral-sh/ruff", "0.17.6", "ruff.tar.gz", "ruff/ruff");
        let shfmt = github("mvdan/sh", "v3.1.0", "shfmt_v3.1.0", "shfmt_v3.1.0");
        let other = read(&format!(
            r#"{{
              "id": "other", "name": "Other", "version": "1.0.0", "publisher": "me",
              "description": "Other things.", "license": "MIT",
              "repository": "https://example.com/other", "glint": ">=0.5.0",
              "contributes": {{
                "languageServers": [{{
                  "id": "other-ls", "name": "Other", "languages": ["rust", "go"],
                  "programs": [
                    {{ "name": "other-ls", "project": "none" }},
                    {{ "name": "other-ls-node", "project": "node" }},
                    {{ "path": "bin/other-ls" }}
                  ],
                  "download": {{ "from": "other-ls" }}
                }}],
                "tools": [{{ "id": "ruff", "download": "ruff" }},
                          {{ "id": "prettier", "download": "prettier" }},
                          {{ "id": "biome", "download": "biome" }}],
                "formatters": [
                  {{ "id": "shfmt", "name": "shfmt", "languages": ["shellscript"],
                     "program": {{ "download": "shfmt" }} }},
                  {{ "id": "tidy", "name": "Tidy", "languages": ["markdown"],
                     "program": {{ "download": "prettier" }} }},
                  {{ "id": "mine", "name": "Mine", "languages": ["markdown", "shellscript"],
                     "program": {{ "name": "mine-fmt" }} }},
                  {{ "id": "theirs", "name": "Theirs", "languages": ["markdown"],
                     "program": {{ "name": "their-fmt", "project": "node" }} }}
                ],
                "themes": [{{ "label": "Dracula", "uiTheme": "vs-dark", "path": "a.json" }},
                           {{ "label": "Dracula Soft", "uiTheme": "vs-dark", "path": "b.json" }}],
                "iconThemes": [{{ "id": "icons", "label": "Other Icons", "path": "i.json" }}],
                "snippets": [{{ "language": "rust", "path": "r.json" }},
                             {{ "language": "go", "path": "g.json" }}]
              }},
              "downloads": {{
                "biome": {{ {biome} }},
                "other-ls": {{ {server}, "runsWith": "node" }},
                "prettier": {{ "npm": "prettier", "version": "3.10.1",
                  "program": "bin/prettier.cjs", "runsWith": "node",
                  "integrity": {{ "linux-x86_64": "{SHA512}" }} }},
                "ruff": {{ {ruff} }},
                "shfmt": {{ {shfmt} }}
              }}
            }}"#
        ));
        let on_linux = sentences(&other, linux, &host, &|_| Some(512_000));
        assert_said(
            &on_linux,
            Sentence::text,
            &[
                [
                    "download github.com biomejs/biome biome-linux",
                    "Downloads biome-linux 2.6.9 (512 KB) from github.com, SHA-256 checked",
                    "Скачивает biome-linux 2.6.9 (512 КБ) с github.com и проверяет по SHA-256",
                ],
                [
                    "runs biome:biome as the tool biome",
                    "Runs it as the formatter and linter of JavaScript, TypeScript, JSON and CSS \
                     files…",
                    "Запускает его как средство форматирования и линтер файлов JavaScript, \
                     TypeScript, JSON и CSS…",
                ],
                [
                    "download github.com someone/other other-{version}.gz",
                    "Downloads other-2.1.0.gz 2.1.0 (512 KB) from github.com, SHA-256 checked",
                    "Скачивает other-2.1.0.gz 2.1.0 (512 КБ) с github.com и проверяет по SHA-256",
                ],
                [
                    "runs other-ls:server.js as a language server",
                    "Runs it with Node.js as the language server of Rust and Go files…",
                    "Запускает его через Node.js как языковой сервер для файлов Rust и Go…",
                ],
                [
                    "download registry.npmjs.org prettier",
                    "Downloads prettier 3.10.1 (512 KB) from registry.npmjs.org, SHA-512 checked",
                    "Скачивает prettier 3.10.1 (512 КБ) с registry.npmjs.org и проверяет по \
                     SHA-512",
                ],
                [
                    "runs prettier:bin/prettier.cjs as the tool prettier",
                    "Runs it with Node.js as the formatter of JavaScript, TypeScript, CSS, JSON, \
                     Markdown and other files…",
                    "Запускает его через Node.js как средство форматирования файлов JavaScript, \
                     TypeScript, CSS, JSON, Markdown и других…",
                ],
                [
                    "runs prettier:bin/prettier.cjs as a formatter",
                    "Runs Tidy with Node.js as the formatter of Markdown files…",
                    "Запускает Tidy через Node.js как средство форматирования файлов Markdown…",
                ],
                [
                    "download github.com astral-sh/ruff ruff.tar.gz",
                    "Downloads ruff.tar.gz 0.17.6 (512 KB) from github.com, SHA-256 checked",
                    "Скачивает ruff.tar.gz 0.17.6 (512 КБ) с github.com и проверяет по SHA-256",
                ],
                [
                    "runs ruff:ruff/ruff as the tool ruff",
                    "Runs it as the formatter and linter of Python files…",
                    "Запускает его как средство форматирования и линтер файлов Python…",
                ],
                [
                    "download github.com mvdan/sh shfmt_v{version}",
                    "Downloads shfmt_v3.1.0 3.1.0 (512 KB) from github.com, SHA-256 checked",
                    "Скачивает shfmt_v3.1.0 3.1.0 (512 КБ) с github.com и проверяет по SHA-256",
                ],
                [
                    "runs shfmt:shfmt_v{version} as a formatter",
                    "Runs shfmt as the formatter of Shell Script files…",
                    "Запускает shfmt как средство форматирования файлов Shell Script…",
                ],
                [
                    "runs other-ls as a language server",
                    "Runs other-ls from PATH as the language server of Rust and Go files…",
                    "Запускает other-ls из PATH как языковой сервер для файлов Rust и Go…",
                ],
                [
                    "runs other-ls-node as a language server",
                    "Runs other-ls-node from the project or PATH as the language server of Rust \
                     and Go files…",
                    "Запускает other-ls-node из проекта или PATH как языковой сервер для файлов \
                     Rust и Go…",
                ],
                [
                    "runs project bin/other-ls as a language server",
                    "Runs the project's bin/other-ls as the language server of Rust and Go files…",
                    "Запускает bin/other-ls из проекта как языковой сервер для файлов Rust и Go…",
                ],
                [
                    "runs mine-fmt as a formatter",
                    "Runs mine-fmt as the formatter of Markdown and Shell Script files…",
                    "Запускает mine-fmt как средство форматирования файлов Markdown и Shell \
                     Script…",
                ],
                [
                    "runs their-fmt as a formatter",
                    "Runs their-fmt from the project or PATH as the formatter of Markdown files…",
                    "Запускает their-fmt из проекта или PATH как средство форматирования файлов \
                     Markdown…",
                ],
                [
                    "color themes",
                    "Color themes: Dracula, Dracula Soft",
                    "Цветовые темы: Dracula, Dracula Soft",
                ],
                [
                    "file icon themes",
                    "File icon themes: Other Icons",
                    "Темы значков файлов: Other Icons",
                ],
                [
                    "snippets",
                    "Snippets for Rust and Go",
                    "Фрагменты кода для Rust и Go",
                ],
            ],
        );
        // One of each kind, as "also wants to" says it.
        let kinds: Vec<Sentence> = [0, 3, 16, 17, 18].map(|ix| on_linux[ix].clone()).into();
        assert_said(
            &kinds,
            Sentence::wanted,
            &[
                [
                    "download github.com biomejs/biome biome-linux",
                    "Download biome-linux 2.6.9 (512 KB) from github.com, SHA-256 checked",
                    "скачивать biome-linux 2.6.9 (512 КБ) с github.com и проверять по SHA-256",
                ],
                [
                    "runs other-ls:server.js as a language server",
                    "Run it with Node.js as the language server of Rust and Go files…",
                    "запускать его через Node.js как языковой сервер для файлов Rust и Go…",
                ],
                [
                    "color themes",
                    "Give color themes: Dracula, Dracula Soft",
                    "добавить цветовые темы: Dracula, Dracula Soft",
                ],
                [
                    "file icon themes",
                    "Give file icon themes: Other Icons",
                    "добавить темы значков файлов: Other Icons",
                ],
                [
                    "snippets",
                    "Give snippets for Rust and Go",
                    "добавить фрагменты кода для Rust и Go",
                ],
            ],
        );

        // A system with no build is told so, and nothing of those downloads runs there.
        let on_mac = sentences(&other, mac, &host, &|_| None);
        assert_eq!(
            texts(&on_mac)[..6],
            [
                "Has no build of biomejs/biome for this system (macos-aarch64)",
                "Has no build of someone/other for this system (macos-aarch64)",
                "Has no build of prettier for this system (macos-aarch64)",
                "Has no build of astral-sh/ruff for this system (macos-aarch64)",
                "Has no build of mvdan/sh for this system (macos-aarch64)",
                "Runs other-ls from PATH as the language server of Rust and Go files, in trusted \
                 folders, with your user's rights",
            ]
        );
        let identity = "download github.com biomejs/biome";
        assert_said(
            &on_mac[..1],
            Sentence::text,
            &[[
                identity,
                "Has no build of biomejs/biome for this system (macos-aarch64)",
                "Нет сборки biomejs/biome для этой системы (macos-aarch64)",
            ]],
        );
        assert_said(
            &on_mac[..1],
            Sentence::wanted,
            &[[
                identity,
                "Have no build of biomejs/biome for this system (macos-aarch64)",
                "остаться без сборки biomejs/biome для этой системы (macos-aarch64)",
            ]],
        );

        // Snippets for every language name none.
        let every = read(
            r#"{ "id": "every", "name": "Every", "version": "1.0.0", "publisher": "me",
              "description": "Snippets.", "license": "MIT",
              "repository": "https://example.com/every", "glint": ">=0.5.0",
              "contributes": { "snippets": [{ "language": "rust", "path": "r.json" },
                                            { "path": "all.code-snippets" }] } }"#,
        );
        let every = sentences(&every, mac, &host, &|_| None);
        assert_said(
            &every,
            Sentence::text,
            &[["snippets", "Snippets", "Фрагменты кода"]],
        );
        assert_said(
            &every,
            Sentence::wanted,
            &[["snippets", "Give snippets", "добавить фрагменты кода"]],
        );

        assert_eq!(size(9_776_626), "9.8 MB");
        assert_eq!(size(1), "1 KB");
    }
}
