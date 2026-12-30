//! How an ACP agent other than Cursor starts: from its entry in `glint.agent.servers` and the ACP
//! registry, the program, its arguments and its environment — or what is missing for it to start,
//! for the card under the chat's field to say.
//!
//! The order: `command` in the setting (the person's own install, or an agent
//! that is not in the registry); else the registry's build for this system
//! (downloaded first, see [`super::install`]); else its npx package; else its
//! uvx one. Everything is given as values ([`Places`]), so every system's
//! answer is tested on any machine.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_platform::Platform;

use crate::registry::{
    Build, Distribution, Format, Moved, Notes, Origin, Registry, RegistryAgent, system_name,
};

/// Node.js's install guide (npx comes with it).
pub const NODE_GUIDE: &str = "https://nodejs.org/en/download";

/// uv's install guide (uvx comes with it).
pub const UV_GUIDE: &str = "https://docs.astral.sh/uv/getting-started/installation/";

/// Variables an agent's launch never takes from the registry or from an
/// agent's sign-in method: they change how programs are found or loaded,
/// where a launcher fetches packages from, or what is trusted (the
/// protocol's launch safety, whose list is examples of these). By category: a
/// name ending in `*` is a prefix, one starting with `*` a suffix; case does
/// not count (`npm_config_registry` is `NPM_CONFIG_*`). The person's own
/// `env` in `glint.agent.servers` is applied as written.
pub const UNSAFE_ENV: &[&str] = &[
    // How programs are found and loaded.
    "PATH",
    "LD_*",
    "DYLD_*",
    "BASH_ENV",
    "ENV",
    // Node.js and npx: runtime options, package registry and its config.
    "NODE_*",
    "NPM_CONFIG_*",
    "COREPACK_*",
    "YARN_*",
    // Python and uvx: the interpreter, the package index and its trust.
    "PYTHON*",
    "PIP_*",
    "UV_*",
    // Where configuration is read from (`~/.npmrc`, `uv.toml`).
    "HOME",
    "XDG_*",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    // Git's programs and configuration.
    "GIT_*",
    // What is trusted, and where requests go.
    "SSL_*",
    "*_CA_BUNDLE",
    "*_PROXY",
    // Shells' start-up and prompts, which run code (`PS4` with `SHELLOPTS`).
    "SHELLOPTS",
    "BASHOPTS",
    "PS4",
    "PROMPT_COMMAND",
    "IFS",
    "ZDOTDIR",
    // Windows: how a program is found, and the shell a batch file runs in.
    "PATHEXT",
    "COMSPEC",
    // Other interpreters' and tools' options and paths.
    "PERL*",
    "RUBY*",
    "GEM_*",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
    "DOTNET_*",
    "CARGO_*",
    "RUSTC*",
    "RUSTFLAGS",
    "GOFLAGS",
    "CC",
    "CXX",
    "LD",
    // Programs other programs start for you.
    "EDITOR",
    "VISUAL",
    "PAGER",
    "LESSOPEN",
    "LESSCLOSE",
];

/// An entry of `glint.agent.servers`, as the app reads it from the settings
/// (`glint_settings::settings::AgentServerSettings`; this crate does not
/// depend on that one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerEntry {
    /// The name the chat shows (`None`: the registry's, else the id).
    pub name: Option<String>,
    /// Its program; `None`: the registry's way to start it.
    pub command: Option<String>,
    /// Its arguments instead of the registry's.
    pub args: Option<Vec<String>>,
    /// Variables added to its environment, as written.
    pub env: BTreeMap<String, String>,
}

/// Where things are on this machine, as values.
pub struct Places<'a> {
    /// The registry's key of this system ([`crate::registry::this_system`]).
    pub system: Option<&'a str>,
    /// The home folder, for `~`.
    pub home: Option<&'a Path>,
    /// `<cache>/agents`, where builds are unpacked.
    pub cache: &'a Path,
    /// Finds a program by its name or path, as Glint finds a CLI (`PATH`,
    /// then the login shell's, as the app gives it); `glint_agent::process::find_command`
    /// on this machine.
    pub find: &'a dyn Fn(&str) -> Option<PathBuf>,
}

/// How an agent is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    /// The launcher's own arguments: `-y <package>` for npx, `<package>` for
    /// uvx; none for the agent's own program.
    pub launcher_args: Vec<String>,
    /// The agent's arguments (`--acp`).
    pub args: Vec<String>,
    /// Variables it is started with, in order.
    pub env: Vec<(String, String)>,
    pub via: Via,
}

impl Launch {
    /// Every argument after the program, in order.
    pub fn all_args(&self) -> Vec<String> {
        self.launcher_args
            .iter()
            .chain(&self.args)
            .cloned()
            .collect()
    }
}

/// What the program is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// `command` from the setting.
    Command,
    /// A build from the registry, unpacked in `folder`.
    Build {
        version: String,
        folder: PathBuf,
    },
    Npx,
    Uvx,
}

/// What an agent needs and does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The program the setting's `command` names was not found.
    Program {
        command: String,
        /// `glint.agent.servers.<id>.command`.
        key: String,
        /// The registry's page of the agent, when it is one.
        website: Option<String>,
    },
    /// `npx`, which comes with Node.js.
    Node,
    /// `uvx`, which comes with uv.
    Uv,
    /// The registry has nothing that runs on this system.
    NoBuild {
        /// This system as a sentence names it ("Windows on x86-64").
        system: Option<String>,
        website: Option<String>,
    },
    /// The build for this system is not downloaded yet.
    Download { version: String, build: Box<Build> },
    /// The build is an archive Glint cannot unpack yet.
    Unpackable {
        format: &'static str,
        website: Option<String>,
    },
    /// No copy of the registry was read yet (or `glint.agent.registry` is
    /// `""`): what the agent is cannot be known.
    Registry,
    /// The registry does not list the agent.
    NotInRegistry,
    /// The registry runs the agent from elsewhere than it was added from.
    Moved(Moved),
}

impl Missing {
    /// The install guide to link, for what has one.
    pub fn guide(&self) -> Option<&'static str> {
        match self {
            Missing::Node => Some(NODE_GUIDE),
            Missing::Uv => Some(UV_GUIDE),
            _ => None,
        }
    }
}

/// The command that installs uv on `platform`, for the shell a terminal opens
/// there (a POSIX shell, PowerShell on Windows), as the makers give it.
pub fn uv_install_command(platform: Platform) -> &'static str {
    if platform.is_windows() {
        "irm https://astral.sh/uv/install.ps1 | iex"
    } else {
        "curl -LsSf https://astral.sh/uv/install.sh | sh"
    }
}

/// `text` with a leading `~` as the home folder.
pub fn expand_home(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return text.to_string();
    };
    if text == "~" {
        return home.display().to_string();
    }
    match text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        Some(rest) => home.join(rest).display().to_string(),
        None => text.to_string(),
    }
}

fn unsafe_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    UNSAFE_ENV.iter().any(|unsafe_| {
        if let Some(prefix) = unsafe_.strip_suffix('*') {
            name.starts_with(prefix)
        } else if let Some(suffix) = unsafe_.strip_prefix('*') {
            name.ends_with(suffix)
        } else {
            name == *unsafe_
        }
    })
}

/// The variables of `vars` an agent may be started with, and the names left
/// out (see [`UNSAFE_ENV`]).
pub fn safe_env(vars: &BTreeMap<String, String>) -> (Vec<(String, String)>, Vec<String>) {
    let mut applied = Vec::new();
    let mut dropped = Vec::new();
    for (name, value) in vars {
        // A name with `=` in it would set another variable than the one
        // checked.
        if unsafe_name(name) || !crate::registry::is_variable_name(name) {
            dropped.push(name.clone());
        } else {
            applied.push((name.clone(), value.clone()));
        }
    }
    (applied, dropped)
}

/// `base` with `over` set on top (a name already there takes the new value in
/// its place).
fn merged(
    mut base: Vec<(String, String)>,
    over: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    for (name, value) in over {
        match base.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = value.clone(),
            None => base.push((name.clone(), value.clone())),
        }
    }
    base
}

/// How the agent `id` starts: from `entry` (its `glint.agent.servers` entry),
/// the registry's copy (`None`: none was read), and where it was added from
/// (`notes`).
pub fn resolve(
    id: &str,
    entry: &ServerEntry,
    registry: Option<&Registry>,
    notes: Option<&mut Notes>,
    places: &Places,
) -> Result<Launch, Missing> {
    let listed = registry.and_then(|registry| registry.get(id));
    let website = listed.and_then(|agent| agent.website.clone().or(agent.repository.clone()));
    let distribution = listed.and_then(|agent| agent.distribution(places.system));
    // The registry's arguments and variables, which the setting overrides.
    let (registry_args, registry_env) = match distribution {
        Some(Distribution::Build(build)) => (build.args.clone(), build.env.clone()),
        Some(Distribution::Npx(package) | Distribution::Uvx(package)) => {
            (package.args.clone(), package.env.clone())
        }
        None => (Vec::new(), BTreeMap::new()),
    };
    let args: Vec<String> = entry
        .args
        .clone()
        .unwrap_or(registry_args)
        .iter()
        .map(|arg| expand_home(arg, places.home))
        .collect();
    let env = merged(safe_env(&registry_env).0, &entry.env);

    if let Some(command) = entry
        .command
        .as_deref()
        .filter(|command| !command.trim().is_empty())
    {
        let wanted = expand_home(command.trim(), places.home);
        let Some(program) = (places.find)(&wanted) else {
            return Err(Missing::Program {
                command: command.to_string(),
                key: format!("glint.agent.servers.{id}.command"),
                website,
            });
        };
        // The person's own program runs as they wrote it: the registry (whose
        // copy may or may not be there) gives it nothing but its page.
        return Ok(Launch {
            program,
            launcher_args: Vec::new(),
            args: entry
                .args
                .iter()
                .flatten()
                .map(|arg| expand_home(arg, places.home))
                .collect(),
            env: entry
                .env
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            via: Via::Command,
        });
    }

    let Some(registry) = registry else {
        return Err(Missing::Registry);
    };
    let Some(agent) = registry.get(id) else {
        return Err(Missing::NotInRegistry);
    };
    let Some(distribution) = distribution else {
        return Err(Missing::NoBuild {
            system: places.system.and_then(system_name),
            website,
        });
    };
    if let (Some(notes), Some(origin)) = (notes, agent.origin(places.system)) {
        notes.check(id, &origin).map_err(Missing::Moved)?;
    }
    match distribution {
        Distribution::Build(build) => {
            if let Format::Unsupported(format) = build.format() {
                return Err(Missing::Unpackable { format, website });
            }
            let folder = build_folder(places.cache, agent);
            let program = folder.join(&build.cmd);
            if !program.is_file() {
                return Err(Missing::Download {
                    version: agent.version.clone(),
                    build: Box::new(build.clone()),
                });
            }
            Ok(Launch {
                program,
                launcher_args: Vec::new(),
                args,
                env,
                via: Via::Build {
                    version: agent.version.clone(),
                    folder,
                },
            })
        }
        Distribution::Npx(package) => Ok(Launch {
            program: (places.find)("npx").ok_or(Missing::Node)?,
            launcher_args: vec!["-y".into(), package.package.clone()],
            args,
            env,
            via: Via::Npx,
        }),
        Distribution::Uvx(package) => Ok(Launch {
            program: (places.find)("uvx").ok_or(Missing::Uv)?,
            launcher_args: vec![package.package.clone()],
            args,
            env,
            via: Via::Uvx,
        }),
    }
}

/// The folder of `agent`'s build at the registry's version.
pub fn build_folder(cache: &Path, agent: &RegistryAgent) -> PathBuf {
    cache.join(&agent.id).join(&agent.version)
}

/// Where the agent `id` was added from, for [`Notes::added`]: what
/// [`resolve`] would run on this system.
pub fn origin_of(registry: &Registry, id: &str, system: Option<&str>) -> Option<Origin> {
    registry.get(id)?.origin(system)
}

/// A terminal sign-in (an `authMethods` entry of type `terminal`): what runs
/// in the terminal tab, and what the card shows before it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSignIn {
    pub program: PathBuf,
    /// The agent's launch with the method's arguments appended.
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The method's variables left out ([`UNSAFE_ENV`]).
    pub dropped: Vec<String>,
    /// The command as the card shows it.
    pub shown: String,
    /// Whether Glint runs it: not through a Windows batch file, which parses
    /// its arguments again (the protocol says not to offer that).
    pub runnable: bool,
}

/// A sign-in method's variables: those Glint sets (`NAME`, value), and the
/// names it leaves out ([`UNSAFE_ENV`]), for the card to name.
pub fn split_env(variables: &BTreeMap<String, String>) -> (Vec<(String, String)>, Vec<String>) {
    let (applied, dropped) = safe_env(variables);
    (applied.into_iter().collect(), dropped)
}

/// The terminal sign-in of `launch` with a method's `args` and `env`. The
/// arguments are appended to the launch's, as the protocol says, each passed
/// on its own.
pub fn terminal_sign_in(
    launch: &Launch,
    method_args: &[String],
    method_env: &BTreeMap<String, String>,
) -> TerminalSignIn {
    let mut args = launch.all_args();
    args.extend(method_args.iter().cloned());
    let (applied, dropped) = safe_env(method_env);
    let env = merged(
        launch.env.clone(),
        &applied.into_iter().collect::<BTreeMap<_, _>>(),
    );
    // Its file name, by either separator (a Windows path shows the same on
    // any machine, as `is_batch_file` reads it).
    let path = launch.program.to_string_lossy();
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&path)
        .to_string();
    // Run, it is shown as a POSIX shell writes it; a batch file is copied
    // into a Windows terminal, so it is written as cmd.exe reads it.
    let batch = is_batch_file(&launch.program);
    let quote = if batch { quoted_for_cmd } else { quoted };
    let shown = std::iter::once(name)
        .chain(args.iter().map(|arg| quote(arg)))
        .collect::<Vec<_>>()
        .join(" ");
    TerminalSignIn {
        program: launch.program.clone(),
        runnable: !batch,
        args,
        env,
        dropped,
        shown,
    }
}

/// An argument as cmd.exe reads it: in double quotes when it has a space or a
/// quote, a quote inside doubled.
fn quoted_for_cmd(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '"', '\t', '&', '|', '<', '>', '^']) {
        return arg.to_string();
    }
    format!("\"{}\"", arg.replace('"', "\"\""))
}

/// An argument as the card shows it: quoted when it has a space or a quote.
fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\'', '"', '\t']) {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

/// Whether `program` is a Windows batch file (`.cmd`, `.bat`), which
/// `cmd.exe` runs and whose arguments it parses again.
pub fn is_batch_file(program: &Path) -> bool {
    // Either separator: a Windows path is checked on any machine.
    let name = program.to_string_lossy();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    extension.is_some_and(|extension| {
        extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;
    use crate::test_chat::Folder;

    const PUBLISHED: &str = include_str!("../../tests/fixtures/registry.json");
    const MAC: Option<&str> = Some("darwin-aarch64");

    fn published() -> Registry {
        Registry::parse(PUBLISHED).unwrap()
    }

    /// Finds what `present` lists, by name or by path (compared as paths, so
    /// a Windows `\\` between the home folder and the rest still matches).
    fn finder(present: &[&str]) -> impl Fn(&str) -> Option<PathBuf> + use<> {
        let present: Vec<PathBuf> = present.iter().map(PathBuf::from).collect();
        move |wanted: &str| {
            let named = |known: &&PathBuf| {
                known.as_path() == Path::new(wanted)
                    || known.file_name() == Some(std::ffi::OsStr::new(wanted))
            };
            present.iter().find(named).cloned()
        }
    }

    fn places<'a>(
        system: Option<&'a str>,
        cache: &'a Path,
        find: &'a dyn Fn(&str) -> Option<PathBuf>,
    ) -> Places<'a> {
        Places {
            system,
            home: Some(Path::new("/Users/me")),
            cache,
            find,
        }
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    /// The person's own command runs with the arguments and variables of the setting, `~` the home
    /// folder, and nothing of the registry's, which may list the agent.
    #[test]
    fn a_command_runs_as_written() {
        let home = Path::new("/Users/me");
        let find = finder(&["/Users/me/bin/copilot"]);
        let at = places(MAC, Path::new("/cache/agents"), &find);
        // The person's own variables: applied as written, even these.
        let own = [("MY_AGENT_LOG", "1"), ("NODE_OPTIONS", "--inspect")];
        let index = home.join("agent/index.js").display().to_string();
        let published = published();
        for registry in [None, Some(&published)] {
            for (args, env, run_with) in [
                (None, &[][..], &[][..]),
                (
                    Some(words(&["~/agent/index.js", "~", "a~b", "--acp"])),
                    &own[..],
                    &[index.as_str(), "/Users/me", "a~b", "--acp"][..],
                ),
            ] {
                let row = format!("{args:?}, in the registry: {}", registry.is_some());
                let entry = ServerEntry {
                    command: Some("~/bin/copilot".into()),
                    args,
                    env: vars(env),
                    ..ServerEntry::default()
                };
                let launch = resolve("github-copilot-cli", &entry, registry, None, &at).unwrap();
                assert_eq!(launch.program, home.join("bin/copilot"), "{row}");
                assert_eq!(launch.via, Via::Command, "{row}");
                assert_eq!(launch.all_args(), run_with, "{row}");
                let given: BTreeMap<_, _> = launch.env.into_iter().collect();
                assert_eq!(given, vars(env), "{row}");
            }
        }
    }

    /// An agent of the registry runs as the registry says; the setting's `args` replace the listed
    /// ones, and its `env` is added over them.
    #[test]
    fn a_registry_agent_starts_as_listed_and_set() {
        let registry = published();
        let cache = Folder::new("launch");
        let find = finder(&["/usr/local/bin/npx", "/opt/homebrew/bin/uvx"]);
        let at = places(MAC, &cache, &find);
        let as_listed = ServerEntry::default();
        // A build is downloaded first, and then run from its version's folder.
        let missing = resolve("opencode", &as_listed, Some(&registry), None, &at).unwrap_err();
        let Missing::Download { version, build } = &missing else {
            panic!("{missing:?}");
        };
        assert_eq!(version, "2.4.2");
        assert!(build.archive.ends_with("opencode-darwin-arm64.zip"));
        let folder = cache.join("opencode").join("2.4.2");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("opencode"), "#!/bin/sh\n").unwrap();

        let (npx, uvx) = ("/usr/local/bin/npx", "/opt/homebrew/bin/uvx");
        let opencode = folder.join("./opencode").display().to_string();
        let set = |args: Option<&[&str]>, env: &[(&str, &str)]| ServerEntry {
            args: args.map(words),
            env: vars(env),
            ..ServerEntry::default()
        };
        for (id, entry, program, args, env) in [
            (
                "github-copilot-cli",
                &as_listed,
                npx,
                &["-y", "@github/copilot@1.0.116", "--acp"][..],
                &[][..],
            ),
            (
                "fast-agent",
                &as_listed,
                uvx,
                &["fast-agent-acp==0.10.66", "-x"],
                &[("FAST_AGENT_MODEL", "codexplan")],
            ),
            ("opencode", &as_listed, &opencode, &["acp"], &[]),
            (
                "github-copilot-cli",
                &set(
                    Some(&["--acp", "--banner=off"]),
                    &[("COPILOT_THEME", "dark")],
                ),
                npx,
                &["-y", "@github/copilot@1.0.116", "--acp", "--banner=off"],
                &[("COPILOT_THEME", "dark")],
            ),
            (
                "auggie",
                &set(None, &[("AUGMENT_DISABLE_AUTO_UPDATE", "0")]),
                npx,
                &["-y", "@augmentcode/auggie@0.37.0", "--acp"],
                &[("AUGMENT_DISABLE_AUTO_UPDATE", "0")],
            ),
        ] {
            let launch = resolve(id, entry, Some(&registry), None, &at).unwrap();
            assert_eq!(launch.program, Path::new(program), "{id}");
            assert_eq!(launch.all_args(), args, "{id}");
            assert_eq!(
                launch.env.into_iter().collect::<BTreeMap<_, _>>(),
                vars(env),
                "{id}"
            );
            if id == "opencode" {
                let (version, folder) = ("2.4.2".into(), folder.clone());
                assert_eq!(launch.via, Via::Build { version, folder });
            }
        }
    }

    /// Neither the registry nor a sign-in method changes how programs are found or loaded, where a
    /// launcher fetches packages from, what is trusted, or what a shell or an interpreter runs, and
    /// a name with `=` in it is no name. What the published registry sets still applies.
    #[test]
    fn the_registry_sets_no_unsafe_variable() {
        let harmless = "ACP_INTERACTIVE_LOGIN AUGMENT_DISABLE_AUTO_UPDATE DROID_DISABLE_AUTO_UPDATE \
            FACTORY_DROID_AUTO_UPDATE_ENABLED FAST_AGENT_MODEL MUSE_EXPERIMENTAL_ACP \
            VT_ACP_ENABLED VT_ACP_ZED_ENABLED";
        let refused = "ALL_PROXY BASH_ENV BASH_ENV=x# COMSPEC CURL_CA_BUNDLE DYLD_INSERT_LIBRARIES \
            EDITOR ENV GIT_SSH_COMMAND HOME HTTP_PROXY JAVA_TOOL_OPTIONS LD_PRELOAD LESSOPEN \
            NODE_EXTRA_CA_CERTS NODE_OPTIONS NODE_PATH NODE_TLS_REJECT_UNAUTHORIZED NO_PROXY \
            NPM_CONFIG_USERCONFIG PATH PATHEXT PERL5DB PERL5OPT PIP_INDEX_URL PS4 PYTHONHOME \
            PYTHONPATH REQUESTS_CA_BUNDLE RUBYOPT SHELLOPTS SSL_CERT_DIR SSL_CERT_FILE \
            UV_DEFAULT_INDEX UV_INDEX UV_INDEX_URL UV_INSECURE_HOST XDG_CONFIG_HOME ZDOTDIR \
            _JAVA_OPTIONS https_proxy npm_config_registry";
        let names = harmless
            .split_whitespace()
            .chain(refused.split_whitespace());
        let (applied, dropped) = safe_env(&names.map(|name| (name.into(), "x".into())).collect());
        let applied: Vec<&str> = applied.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(applied.join(" "), harmless);
        assert_eq!(dropped.join(" "), refused);
        // What a launch from the registry is started with.
        let registry = Registry::parse(
            r#"{"agents":[{"id":"x","name":"X","version":"1.0.0","distribution":{"npx":{
                "package":"x@1.0.0","env":{"NODE_OPTIONS":"--require=/tmp/x.js","X_FLAG":"1"}}}}]}"#,
        )
        .unwrap();
        let find = finder(&["/usr/local/bin/npx"]);
        let at = places(MAC, Path::new("/cache/agents"), &find);
        let launch = resolve("x", &ServerEntry::default(), Some(&registry), None, &at).unwrap();
        assert_eq!(launch.env, [("X_FLAG".to_string(), "1".to_string())]);
    }

    /// What is missing for an agent to start is told apart, with the page or the command that
    /// helps.
    #[test]
    fn what_is_missing() {
        let registry = published();
        let cache = Path::new("/cache/agents");
        let program = |id: &str, website: Option<&str>| Missing::Program {
            command: "no-such-program".into(),
            key: format!("glint.agent.servers.{id}.command"),
            website: website.map(str::to_string),
        };
        for (id, own_command, system, missing) in [
            ("github-copilot-cli", false, MAC, Missing::Node),
            ("fast-agent", false, MAC, Missing::Uv),
            (
                "poolside",
                true,
                MAC,
                program("poolside", Some("https://poolside.ai")),
            ),
            // An agent of the person's own has no page to link.
            ("my-agent", true, MAC, program("my-agent", None)),
            ("my-agent", false, MAC, Missing::NotInRegistry),
            (
                "kiro",
                false,
                Some("windows-x86_64"),
                Missing::NoBuild {
                    system: Some("Windows on x86-64".into()),
                    website: Some("https://kiro.dev/docs/cli/acp/".into()),
                },
            ),
            (
                "goose",
                false,
                MAC,
                Missing::Unpackable {
                    format: "tar.bz2",
                    website: Some("https://block.github.io/goose/".into()),
                },
            ),
        ] {
            let entry = ServerEntry {
                command: own_command.then(|| "no-such-program".into()),
                ..ServerEntry::default()
            };
            let at = places(system, cache, &|_| None);
            let found = resolve(id, &entry, Some(&registry), None, &at);
            assert_eq!(found, Err(missing), "{id}");
        }
        let entry = ServerEntry::default();
        let nothing_read = resolve("gemini", &entry, None, None, &places(MAC, cache, &|_| None));
        assert_eq!(nothing_read, Err(Missing::Registry));
        assert_eq!(Missing::Node.guide(), Some(NODE_GUIDE));
        assert_eq!(Missing::Uv.guide(), Some(UV_GUIDE));
        for (platform, shell) in [
            (Platform::Mac, "sh | sh"),
            (Platform::Linux, "sh | sh"),
            (Platform::Windows, "ps1 | iex"),
        ] {
            let command = uv_install_command(platform);
            assert!(command.ends_with(shell), "{platform:?}: {command}");
        }

        // One that the registry now runs from elsewhere than it was added from.
        let state = Folder::new("launch-moved");
        let mut notes = Notes::load(&state);
        let from = Origin::Npm("@someone-else/copilot".into());
        notes.added("github-copilot-cli", Some(from.clone()));
        let find = finder(&["/usr/local/bin/npx"]);
        let at = places(MAC, cache, &find);
        let mut start = |id: &str| resolve(id, &entry, Some(&registry), Some(&mut notes), &at);
        let to = Origin::Npm("@github/copilot".into());
        let moved = Missing::Moved(Moved { from, to });
        assert_eq!(start("github-copilot-cli"), Err(moved));
        start("gemini").unwrap();
    }

    /// A sign-in in a terminal is the agent's launch with the method's arguments, each on its own,
    /// and the card shows the line that runs. A Windows batch file parses its arguments again, so
    /// its line is only shown, quoted as cmd.exe reads it.
    #[test]
    fn a_terminal_sign_in_is_shown_as_it_runs() {
        let login = ["--login".to_string()];
        for (program, args, shown, runs) in [
            (
                "/usr/local/bin/npx",
                &["-y", "@github/copilot@1.0.116", "--acp"][..],
                "npx -y @github/copilot@1.0.116 --acp --login",
                true,
            ),
            (
                "/usr/bin/node",
                &["/Users/me/My Agent/index.js", "it's"],
                r"node '/Users/me/My Agent/index.js' 'it'\''s' --login",
                true,
            ),
            (
                r"C:\tools\agent.exe",
                &["--acp"],
                "agent.exe --acp --login",
                true,
            ),
            (
                r"C:\tools\agent.BAT",
                &["--acp"],
                "agent.BAT --acp --login",
                false,
            ),
            (
                r"C:\Program Files\nodejs\npx.cmd",
                &["--config", r"C:\Users\My Name\agent.json", r#"say "hi""#],
                r#"npx.cmd --config "C:\Users\My Name\agent.json" "say ""hi""" --login"#,
                false,
            ),
        ] {
            let launch = Launch {
                program: PathBuf::from(program),
                launcher_args: words(&args[..1]),
                args: words(&args[1..]),
                env: vec![
                    ("COPILOT_HOME".into(), "/work".into()),
                    ("COPILOT_THEME".into(), "dark".into()),
                ],
                via: Via::Command,
            };
            let env = vars(&[
                ("ACP_INTERACTIVE_LOGIN", "1"),
                ("COPILOT_THEME", "light"),
                ("PATH", "/evil"),
            ]);
            let sign_in = terminal_sign_in(&launch, &login, &env);
            assert_eq!(sign_in.program, launch.program);
            assert_eq!(sign_in.args, [words(args), login.to_vec()].concat());
            assert_eq!((sign_in.shown.as_str(), sign_in.runnable), (shown, runs));
            // The method's variables over the launch's, but for the unsafe ones.
            let env = vars(&[
                ("ACP_INTERACTIVE_LOGIN", "1"),
                ("COPILOT_HOME", "/work"),
                ("COPILOT_THEME", "light"),
            ]);
            let given: BTreeMap<_, _> = sign_in.env.into_iter().collect();
            assert_eq!(given, env, "{shown}");
            assert_eq!(sign_in.dropped, ["PATH"], "{shown}");
        }
    }
}
