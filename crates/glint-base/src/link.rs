//! Glint's side of a link to another Glint, apart from what is drawn.
//!
//! - **This computer as a host.** While `glint.host.enabled` is on, one [`glint_link::Host`]
//!   per process listens on `glint.host.port` and runs programs for the Glints paired with
//!   it ([`sync_host`]). With "Keep running after Glint is closed" (`glint.host.background`)
//!   the system starts `glint --host` at sign-in ([`headless_main`]), and closing Glint
//!   starts it at once; the window's Glint stops that one with a secret only this account
//!   can read, to host in its place.
//! - **Another computer as a machine.** Connect by Code pairs with a host found on the local
//!   network or Tailscale ([`find_hosts`], [`connect_by_code`]) and adds a `glint.machines` entry
//!   of `kind: "link"`. Such a machine is a [`Machine`] whose carrier is Glint itself as its link
//!   helper ([`machine`]): the code for machines over SSH carries it unchanged.
//!
//! Every function here that talks to another machine or the disk is blocking.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use glint_link::find::Found;
use glint_link::{Host, HostConfig, Identity, Me};
use glint_platform::Platform;
use glint_platform::remote::{Carrier, Machine, Shell};
use glint_settings::settings::{MachineKind, MachineSettings};
use glint_tools::errors::saying;

/// The folder of Glint's link in its data folder: its key, the Glints paired with this
/// host, where each host was last reached, and the host's secret.
pub fn state_dir(data: &Path) -> PathBuf {
    data.join("link")
}

/// The program that carries a link machine's commands: Glint itself, which answers
/// `--link-exec` ([`glint_link::cli`]). `GLINT_LINK_HELPER` names another (tests, whose
/// own program is a test runner).
pub fn helper() -> PathBuf {
    if let Some(helper) = std::env::var_os("GLINT_LINK_HELPER").filter(|path| !path.is_empty()) {
        return PathBuf::from(helper);
    }
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("glint"))
}

/// The shell a link machine's commands are taken for: none reads them over a link, but the code for
/// machines over SSH picks programs by it (`hostname` on Windows, `true` elsewhere).
pub fn shell_of(platform: Platform) -> Shell {
    match platform {
        Platform::Windows => Shell::PowerShell,
        Platform::Mac | Platform::Linux => Shell::Posix,
    }
}

/// The link machine `settings` names, on `platform`.
pub fn machine(settings: &MachineSettings, data: &Path, platform: Platform) -> Machine {
    Machine {
        ssh: helper(),
        target: settings.key.trim().to_string(),
        platform,
        shell: shell_of(platform),
        carrier: Carrier::Link {
            state: state_dir(data),
            addresses: settings.addresses.clone(),
        },
    }
}

/// This computer's name as people know it ("Anna's MacBook Pro", "HOME-PC").
pub fn computer_name() -> String {
    use glint_platform::process::Spawn as _;
    let asked = match Platform::native() {
        Platform::Mac => glint_platform::command("scutil")
            .args(["--get", "ComputerName"])
            .output_alone()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string()),
        Platform::Windows => std::env::var("COMPUTERNAME").ok(),
        Platform::Linux => std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|name| name.trim().to_string()),
    };
    asked
        .filter(|name| !name.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "Glint".to_string())
}

/// This Glint as it introduces itself to a host.
pub fn me(data: &Path) -> std::io::Result<Me> {
    let identity = Identity::load_or_create(&state_dir(data))?;
    Ok(Me::new(Arc::new(identity), computer_name()))
}

/// The hosts found now on the local network and among the Tailscale peers on `port`.
pub fn find_hosts(port: u16) -> Vec<Found> {
    glint_link::find::hosts(port, glint_link::find::tailscale_program().as_deref())
}

/// Those of `hosts` that show a code now. Each is asked at its addresses until one answers;
/// blocking.
pub fn showing_a_code(hosts: Vec<Found>) -> Vec<Found> {
    let asked: Vec<_> = hosts
        .into_iter()
        .map(|host| {
            std::thread::spawn(move || {
                // The first answer settles it, a "no" too: a computer may have addresses that
                // are not reached from here, and each of those takes the whole wait.
                let shows = host.addresses.iter().find_map(|address| {
                    glint_link::pairing::shows_code(*address, glint_link::VERSION)
                });
                (shows == Some(true)).then_some(host)
            })
        })
        .collect();
    asked
        .into_iter()
        .filter_map(|asked| asked.join().ok().flatten())
        .collect()
}

/// A machine Connect by Code added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connected {
    /// Its entry, as `glint.machines` takes it.
    pub settings: MachineSettings,
    /// Its system.
    pub platform: Platform,
}

/// An id for a machine named `name` that `taken` does not have: lower-case letters,
/// digits and `-` ("Home PC" → `home-pc`, then `home-pc-2`).
pub fn id_for(name: &str, taken: &[String]) -> String {
    let mut id = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = id.trim_end_matches('-').to_string();
    let id = if id.is_empty() || id == glint_settings::settings::LOCAL_MACHINE {
        "pc".to_string()
    } else {
        id
    };
    let mut candidate = id.clone();
    let mut n = 2;
    while taken.contains(&candidate) {
        candidate = format!("{id}-{n}");
        n += 1;
    }
    candidate
}

/// Pairs with one of `hosts` using `code`: each host is tried in turn at each of its
/// addresses until one takes the code. The new machine, its id not one of `taken`; the
/// error that says most when none took it (a wrong code before a host that did not answer).
pub fn connect_by_code(
    data: &Path,
    code: &str,
    hosts: &[Found],
    taken: &[String],
) -> Result<Connected, glint_link::Error> {
    let me = me(data).map_err(|error| {
        glint_link::Error::Failed(format!("Glint's link key could not be read: {error}"))
    })?;
    let mut worst: Option<glint_link::Error> = None;
    let rank = |error: &glint_link::Error| match error {
        glint_link::Error::WrongCode(_) => 3,
        glint_link::Error::NoCode => 2,
        glint_link::Error::Failed(_) | glint_link::Error::Refused(_) => 1,
        _ => 0,
    };
    for host in hosts {
        for address in &host.addresses {
            match me.pair(*address, code) {
                Ok(info) => return Ok(connected(data, &info, *address, taken)),
                Err(error) => {
                    if worst
                        .as_ref()
                        .is_none_or(|worst| rank(&error) > rank(worst))
                    {
                        worst = Some(error);
                    }
                }
            }
        }
    }
    Err(worst.unwrap_or_else(|| {
        glint_link::Error::Unreachable(
            "No computer with Glint was found on this network or on Tailscale.".into(),
        )
    }))
}

/// The machine a pairing gave, its system remembered for the code for machines over SSH.
fn connected(
    data: &Path,
    info: &glint_link::pairing::PairInfo,
    address: SocketAddr,
    taken: &[String],
) -> Connected {
    let platform = glint_link::host::platform_of(&info.platform).unwrap_or(Platform::Linux);
    let name = if info.name.trim().is_empty() {
        "PC".to_string()
    } else {
        info.name.trim().to_string()
    };
    let settings = MachineSettings {
        id: id_for(&name, taken),
        name,
        folder: info.folder.clone(),
        max_agents: 4,
        kind: MachineKind::Link,
        key: info.key.to_hex(),
        addresses: vec![address.to_string()],
        ..MachineSettings::default()
    };
    crate::known_machines::remember(
        data,
        &settings.id,
        &settings.key,
        platform,
        shell_of(platform),
    );
    Connected { settings, platform }
}

/// `settings` as an entry of `glint.machines`.
pub fn entry(settings: &MachineSettings) -> serde_json::Value {
    serde_json::json!({
        "id": settings.id,
        "name": settings.name,
        "kind": "link",
        "key": settings.key,
        "addresses": settings.addresses,
        "folder": settings.folder,
        "maxAgents": settings.max_agents,
    })
}

/// `glint.machines` (`current`) with `entry` added, in place of the same machine's: one with
/// its key, its `ssh` target or its id. A machine that was there keeps its id, which is how
/// the tasks placed there name it; one that the settings refuse has no such tasks.
pub fn with_entry(
    current: Option<&serde_json::Value>,
    mut entry: serde_json::Value,
) -> serde_json::Value {
    let mut entries = match current {
        Some(serde_json::Value::Array(entries)) => entries.clone(),
        _ => Vec::new(),
    };
    let same = |known: &serde_json::Value| {
        ["key", "ssh", "id"].iter().any(|field| {
            let theirs = known.get(field).and_then(serde_json::Value::as_str);
            theirs.is_some() && theirs == entry.get(field).and_then(serde_json::Value::as_str)
        })
    };
    match entries.iter().position(same) {
        Some(at) => {
            let known = serde_json::Value::Array(vec![entries[at].take()]);
            if glint_settings::settings::machine_problems(&known).is_empty()
                && let Some(entry) = entry.as_object_mut()
            {
                entry.insert("id".into(), known[0]["id"].clone());
            }
            entries[at] = entry;
        }
        None => entries.push(entry),
    }
    serde_json::Value::Array(entries)
}

/// `glint.machines` (`current`) with `field` of the machine `id` set to `value`.
pub fn with_field(
    current: Option<&serde_json::Value>,
    id: &str,
    field: &str,
    value: serde_json::Value,
) -> serde_json::Value {
    let mut entries = current.cloned().unwrap_or_else(|| serde_json::json!([]));
    let machine = entries
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|known| known.get("id").and_then(serde_json::Value::as_str) == Some(id));
    if let Some(machine) = machine.and_then(serde_json::Value::as_object_mut) {
        machine.insert(field.to_owned(), value);
    }
    entries
}

/// `glint.machines` (`current`) without the machine `id`.
pub fn without_entry(current: Option<&serde_json::Value>, id: &str) -> serde_json::Value {
    let mut entries = match current {
        Some(serde_json::Value::Array(entries)) => entries.clone(),
        _ => Vec::new(),
    };
    entries.retain(|known| known.get("id").and_then(serde_json::Value::as_str) != Some(id));
    serde_json::Value::Array(entries)
}

/// How this computer hosts, from the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hosting {
    /// The port.
    pub port: u16,
    /// Where projects go, `~` written out.
    pub folder: PathBuf,
    /// Keep running after Glint is closed.
    pub background: bool,
    /// `glint.agent.claudePath` here: Claude Code is found as the agent panel finds it.
    pub claude_path: String,
    /// `glint.agent.codexPath` here.
    pub codex_path: String,
    /// `glint.host.onlyWhenIdle`.
    pub only_when_idle: bool,
    /// `glint.host.sessionLog`, `~` written out.
    pub session_log: PathBuf,
}

impl Hosting {
    /// What `settings` ask for; `None` when hosting is off.
    pub fn from_settings(settings: &glint_settings::settings::GlintSettings) -> Option<Hosting> {
        settings.host_enabled.then(|| Hosting {
            port: settings.host_port,
            folder: expand(&settings.host_folder),
            background: settings.host_background,
            claude_path: settings.agent_claude_path.clone().unwrap_or_default(),
            codex_path: settings.agent_codex_path.clone().unwrap_or_default(),
            only_when_idle: settings.host_only_when_idle,
            session_log: expand(&settings.host_session_log),
        })
    }
}

/// `folder` with a leading `~` as this account's home folder.
pub fn expand(folder: &str) -> PathBuf {
    let folder = folder.trim();
    let folder = if folder.is_empty() {
        glint_settings::settings::HOST_FOLDER
    } else {
        folder
    };
    let home = std::env::var_os(
        if glint_platform::Platform::native() == glint_platform::Platform::Windows {
            "USERPROFILE"
        } else {
            "HOME"
        },
    )
    .map(PathBuf::from)
    .unwrap_or_default();
    if folder == "~" {
        return home;
    }
    match folder
        .strip_prefix("~/")
        .or_else(|| folder.strip_prefix("~\\"))
    {
        Some(rest) => home.join(rest),
        None => PathBuf::from(folder),
    }
}

/// The host of this process, and what it was started for.
static HOST: Mutex<Option<(Arc<Host>, Hosting)>> = Mutex::new(None);

/// The host of this process, while this computer hosts.
pub fn host() -> Option<Arc<Host>> {
    HOST.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|(host, _)| Arc::clone(host))
}

/// The secret that stops a host left running after Glint was closed: made once, kept in
/// the link's folder, readable only by this account.
pub fn stop_token(data: &Path) -> std::io::Result<String> {
    let file = state_dir(data).join("host.token");
    if let Ok(token) = std::fs::read_to_string(&file)
        && token.trim().len() >= 32
    {
        return Ok(token.trim().to_string());
    }
    // The key's random bytes make a good secret: a new key's public half is never used.
    let token = Identity::generate()?.public().to_hex();
    std::fs::create_dir_all(state_dir(data))?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    use std::io::Write as _;
    options.open(&file)?.write_all(token.as_bytes())?;
    Ok(token)
}

/// Starts a host for `hosting`, stopping one this account left running in the
/// background on the same port first. `alone`: only this computer reaches it, and it is not
/// announced.
fn start(data: &Path, hosting: &Hosting, alone: bool) -> std::io::Result<Host> {
    std::fs::create_dir_all(&hosting.folder)?;
    let token = stop_token(data)?;
    let mut config = HostConfig::new(
        state_dir(data),
        computer_name(),
        hosting.folder.display().to_string(),
    );
    config.port = hosting.port;
    if alone {
        config.bind = std::net::Ipv4Addr::LOCALHOST.into();
        config.announce = false;
    }
    config.stop_token = Some(token.clone());
    config.only_when_idle = hosting.only_when_idle;
    config.session_log = hosting.session_log.clone();
    // An agent CLI there finds what a terminal finds, and the Glint on the other end finds
    // Claude Code and Codex by name where the agent panel here finds them, `PATH` or not.
    let agents = (hosting.claude_path.clone(), hosting.codex_path.clone());
    let path = move |login: &std::ffi::OsStr| {
        let found = agents_here(&agents.0, &agents.1);
        let found: Vec<PathBuf> = found.into_iter().filter_map(|(_, found)| found).collect();
        host_path(login, &found)
    };
    config.path = Some(path(&glint_lint::login_path()));
    // The other Glint installs what is missing here, and asks for it a moment later.
    config.path_again = Some(Arc::new(move || path(&path_now())));
    let mut asked = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match Host::start(config.clone()) {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                if !asked {
                    asked = true;
                    glint_link::host::ask_to_stop(hosting.port, &token);
                }
                if std::time::Instant::now() >= deadline {
                    return Err(error);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// One sync at a time: a second waits for the first, never for the host's own lock.
static SYNCING: Mutex<()> = Mutex::new(());

/// Starts, restarts or stops this process's host as `wanted` says (`None`: off), and
/// writes or removes the sign-in item of "Keep running after Glint is closed". Blocking;
/// [`host`] stays quick meanwhile, as the host's lock is held only to look and to swap.
pub fn sync_host(wanted: Option<Hosting>, data: &Path) -> anyhow::Result<()> {
    let _one = SYNCING.lock().unwrap_or_else(PoisonError::into_inner);
    let item = glint_platform::login_item::this_machine(&helper(), &["--host"]);
    let background = wanted.as_ref().is_some_and(|hosting| hosting.background);
    let written = if background {
        glint_platform::login_item::install(&item)
    } else {
        glint_platform::login_item::remove(&item)
    };
    if let Err(error) = written {
        log::warn!("link: the sign-in item: {error}");
    }
    swap_host(wanted, data, false)
}

/// [`sync_host`] for a test: only this computer reaches the host, and the sign-in item, which is
/// this account's, is not touched.
pub fn sync_host_alone(wanted: Option<Hosting>, data: &Path) -> anyhow::Result<()> {
    let _one = SYNCING.lock().unwrap_or_else(PoisonError::into_inner);
    swap_host(wanted, data, true)
}

/// Starts, restarts or stops the host as `wanted` says; [`SYNCING`] is held.
fn swap_host(wanted: Option<Hosting>, data: &Path, alone: bool) -> anyhow::Result<()> {
    let old = {
        let mut current = HOST.lock().unwrap_or_else(PoisonError::into_inner);
        match (&mut *current, &wanted) {
            (Some((host, running)), Some(wanted))
                if running.port == wanted.port
                    && running.folder == wanted.folder
                    && running.session_log == wanted.session_log =>
            {
                running.background = wanted.background;
                running.only_when_idle = wanted.only_when_idle;
                host.set_only_when_idle(wanted.only_when_idle);
                return Ok(());
            }
            _ => current.take(),
        }
    };
    if let Some((host, _)) = old {
        host.stop();
    }
    let Some(wanted) = wanted else {
        return Ok(());
    };
    let host = start(data, &wanted, alone).map_err(|error| {
        saying(error, |e| {
            format!("Glint could not listen on port {}: {e}", wanted.port)
        })
    })?;
    *HOST.lock().unwrap_or_else(PoisonError::into_inner) = Some((Arc::new(host), wanted));
    Ok(())
}

/// Glint is closing: its host stops, and when it is to keep running, `glint --host` takes
/// over in the background.
pub fn hand_over_at_quit() {
    let current = HOST.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some((host, hosting)) = current else {
        return;
    };
    host.stop();
    if hosting.background {
        use glint_platform::process::Spawn as _;
        let started = glint_platform::command(helper())
            .arg("--host")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn_alone();
        if let Err(error) = started {
            log::warn!("link: could not keep hosting in the background: {error}");
        }
    }
}

/// `glint --host`: hosts with no window until a window's Glint asks it to stop, or hosting
/// is off. `None` for another run of Glint.
pub fn headless_main(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some("--host") {
        return None;
    }
    let Some(data) = crate::persistence::data_dir() else {
        return Some(1);
    };
    let text = glint_settings::paths::ConfigPaths::user()
        .and_then(|paths| std::fs::read_to_string(paths.settings()).ok())
        .unwrap_or_default();
    let mut store = glint_settings::settings::SettingsStore::new();
    store.set_text(glint_settings::settings::LayerKind::User, &text);
    let Some(hosting) = Hosting::from_settings(&store.settings().glint) else {
        return Some(0);
    };
    let host = match start(&data, &hosting, false) {
        Ok(host) => host,
        Err(error) => {
            log::warn!("link: the background host did not start: {error}");
            return Some(1);
        }
    };
    let events = host.subscribe();
    while let Ok(event) = events.recv() {
        if event == glint_link::HostEvent::Stopped {
            break;
        }
    }
    Some(0)
}

/// Claude Code and Codex here, found as the agent panel finds them: the path settings
/// (`glint.agent.claudePath`, `glint.agent.codexPath`), `PATH`, the places their installers
/// use (`~/.local/bin`, npm's folder in `%APPDATA%`, …) and the login shell's `PATH`.
/// It may ask the login shell, so not on the UI thread.
fn agents_here(claude_path: &str, codex_path: &str) -> [(&'static str, Option<PathBuf>); 2] {
    use glint_agent::process::{find_codex, find_program};
    [
        ("Claude Code", find_program(claude_path)),
        ("Codex", find_codex(codex_path)),
    ]
}

/// The `PATH` the host runs programs with: `login` (the login shell's), then the folder of
/// each of `programs` that `login` lacks. Claude Code's own installer puts it in
/// `~/.local/bin`, which on Windows is on no `PATH` until the person adds it; the other
/// Glint starts it there by name, so its folder has to be on the host's `PATH`.
pub fn host_path(login: &std::ffi::OsStr, programs: &[PathBuf]) -> std::ffi::OsString {
    let folders = programs.iter().filter_map(|program| program.parent());
    with_folders(login, folders.map(Path::to_path_buf))
}

/// `path` with those of `folders` it lacks at its end.
fn with_folders(
    path: &std::ffi::OsStr,
    folders: impl Iterator<Item = PathBuf>,
) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    for folder in folders {
        if !folder.as_os_str().is_empty() && !dirs.contains(&folder) {
            dirs.push(folder);
        }
    }
    std::env::join_paths(&dirs).unwrap_or_else(|_| path.to_os_string())
}

/// The `PATH` a terminal opened now has. On Windows an installer writes its folder to the registry,
/// and a program that runs already keeps the `PATH` of its own start. Blocking.
fn path_now() -> std::ffi::OsString {
    use glint_platform::process::Spawn as _;
    let login = glint_lint::login_path();
    if !Platform::native().is_windows() {
        return login;
    }
    let ask = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
               [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + \
               [Environment]::GetEnvironmentVariable('Path', 'User')";
    let written = glint_platform::command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ask])
        .stdin(std::process::Stdio::null())
        .output_alone();
    let folders = match written {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        Ok(_) | Err(_) => return login,
    };
    with_folders(&login, std::env::split_paths(&folders))
}

/// What is missing here for agents, by name: git, Claude Code, Codex. Git is looked up on
/// the login shell's `PATH`, as Glint's git commands find it; Claude Code and Codex as the
/// agent panel finds them (`claude_path` and `codex_path` are their path settings).
pub fn missing_here(claude_path: &str, codex_path: &str) -> Vec<&'static str> {
    let path = glint_lint::login_path();
    let pathext = std::env::var("PATHEXT").ok();
    let git = glint_platform::process::search(
        "git",
        std::env::split_paths(&path),
        Platform::native(),
        pathext.as_deref(),
        glint_platform::is_executable,
    );
    let mut missing = Vec::new();
    if git.is_none() {
        missing.push("git");
    }
    missing.extend(
        agents_here(claude_path, codex_path)
            .into_iter()
            .filter(|(_, found)| found.is_none())
            .map(|(name, _)| name),
    );
    missing
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Claude Code in `~/.local/bin`, which is not on `PATH`, gets its folder on the host's
    /// `PATH`, so a task sent from the other Glint finds `claude` by name; a folder already
    /// there is not added twice.
    #[test]
    fn the_host_path_has_the_agents_folders() {
        let login = std::env::join_paths(["/usr/bin", "/bin"]).expect("joins");
        let claude = PathBuf::from("/home/me/.local/bin/claude");
        let codex = PathBuf::from("/usr/bin/codex");
        let path = host_path(&login, &[claude, codex]);
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(
            dirs,
            [
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/home/me/.local/bin")
            ]
        );
        assert_eq!(host_path(&login, &[]), login);
    }

    #[test]
    fn ids_from_names() {
        assert_eq!(id_for("Home PC", &[]), "home-pc");
        assert_eq!(id_for("Home PC", &["home-pc".into()]), "home-pc-2");
        assert_eq!(id_for("Anna's MacBook Pro", &[]), "anna-s-macbook-pro");
        assert_eq!(id_for("local", &[]), "pc");
        assert_eq!(id_for("Дом", &[]), "pc");
    }

    /// A machine paired or added again is written in place of its own entry, under the id by
    /// which the tasks placed there name it; Forget takes out one machine.
    #[test]
    fn an_added_machine_replaces_its_own_entry_and_keeps_its_id() {
        fn paired(id: &str, name: &str, key: &str) -> serde_json::Value {
            json!({ "id": id, "kind": "link", "name": name, "key": key.repeat(32) })
        }
        fn by_ssh(id: &str, name: &str, ssh: &str) -> serde_json::Value {
            json!({ "id": id, "name": name, "ssh": ssh })
        }
        let (pc, home) = (by_ssh("pc", "PC", "anna@pc"), paired("home", "", "a1"));
        // Written by hand: the settings refuse its id, so no task is placed there.
        let refused = paired("Attic", "", "c3");
        let machines = json!([pc, home, refused]);
        for (what, added, written) in [
            (
                "paired again, which gives it the next free id",
                paired("home-2", "Home", "a1"),
                json!([pc, paired("home", "Home", "a1"), refused]),
            ),
            (
                "the same ssh target again",
                by_ssh("anna-pc", "Anna's PC", "anna@pc"),
                json!([by_ssh("pc", "Anna's PC", "anna@pc"), home, refused]),
            ),
            (
                "another machine under a taken id",
                paired("home", "Home", "b2"),
                json!([pc, paired("home", "Home", "b2"), refused]),
            ),
            (
                "paired again, and its id was refused",
                paired("attic", "Attic", "c3"),
                json!([pc, home, paired("attic", "Attic", "c3")]),
            ),
            (
                "a new machine, without a key like the first one",
                by_ssh("laptop", "Laptop", "laptop"),
                json!([pc, home, refused, by_ssh("laptop", "Laptop", "laptop")]),
            ),
        ] {
            assert_eq!(with_entry(Some(&machines), added), written, "{what}");
        }
        assert_eq!(with_entry(None, pc.clone()), json!([pc]), "the first one");
        assert_eq!(without_entry(Some(&machines), "pc"), json!([home, refused]));
        assert_eq!(
            with_field(Some(&machines), "pc", "name", json!("Office")),
            json!([by_ssh("pc", "Office", "anna@pc"), home, refused])
        );
    }
}
