//! Terminal profiles: the shells a new terminal can run, as VS Code's
//! `terminal.integrated.profiles.*` — the ones found on this machine (zsh, bash,
//! fish, PowerShell, …) and the ones the settings add — and which of them a new
//! terminal starts with.
//!
//! The settings are read under this machine's keys (`…profiles.osx`, `.linux` or
//! `.windows`): a shell is a program of the machine, whatever conventions the
//! interface follows.
//!
//! The profiles are offered in the Tools popup ("Terminal: zsh", "Terminal:
//! bash", …; "Default Terminal: …" sets the default) and by the commands
//! `workbench.action.terminal.newWithProfile` and
//! `workbench.action.terminal.selectDefaultShell`.

use std::path::{Path, PathBuf};

use glint_settings::Settings;
use glint_terminal::ShellCommand;
use glint_theme::Platform;

/// A shell a terminal can run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalProfile {
    /// The name it is offered under: `zsh`, `bash`, `PowerShell`.
    pub name: String,
    /// The program: a path, or a name looked up in `PATH`.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
}

impl TerminalProfile {
    /// The command a terminal runs for it.
    pub fn command(&self) -> ShellCommand {
        ShellCommand::new(self.program.clone(), self.args.clone())
    }
}

/// Shells that are worth a place at the top, in this order; the rest follow by
/// name.
#[cfg_attr(not(unix), allow(dead_code))]
const KNOWN: &[&str] = &["zsh", "bash", "fish", "pwsh", "nu", "sh"];

/// Where shells are installed besides the ones `/etc/shells` lists.
#[cfg(unix)]
fn shell_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".local/bin"));
    }
    dirs
}

/// A profile for the shell at `path`: named by its file, started as a login
/// shell so it reads the person's own setup.
#[cfg_attr(not(unix), allow(dead_code))]
fn shell_profile(path: &Path) -> Option<TerminalProfile> {
    let file = path.file_name()?.to_str()?;
    let name = match file {
        "pwsh" => "PowerShell".to_string(),
        other => other.to_string(),
    };
    Some(TerminalProfile {
        name,
        program: path.display().to_string(),
        args: vec!["-l".to_string()],
    })
}

/// The shells on this machine: what `/etc/shells` lists and the well-known
/// ones installed beside them (fish, PowerShell, Nushell), each kind once.
/// The login shell comes first, then [`KNOWN`] in its order, then the rest.
#[cfg(unix)]
pub fn detected() -> Vec<TerminalProfile> {
    let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let mut paths: Vec<PathBuf> = listed
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('/'))
        .map(PathBuf::from)
        .collect();
    for dir in shell_dirs() {
        for shell in ["fish", "pwsh", "nu", "zsh", "bash"] {
            paths.push(dir.join(shell));
        }
    }
    let login = std::env::var("SHELL")
        .ok()
        .filter(|shell| Path::new(shell).is_file());
    ordered(
        paths.into_iter().filter(|path| path.is_file()).collect(),
        login.as_deref(),
    )
}

/// The settings key that names the default profile on `platform`
/// (`terminal.integrated.defaultProfile.osx`, `.linux`, `.windows`).
pub fn default_profile_key(platform: Platform) -> String {
    format!(
        "terminal.integrated.defaultProfile.{}",
        platform.settings_suffix()
    )
}

/// The shells on this machine: PowerShell (the one a plain terminal starts with:
/// PowerShell 7 when it is installed, else the one Windows comes with), the
/// Command Prompt, Git Bash, Cygwin, MSYS2 and each WSL distribution — what
/// VS Code finds (see [`windows_shells`]).
#[cfg(windows)]
pub fn detected() -> Vec<TerminalProfile> {
    use glint_platform::process::Spawn as _;
    // WSL's distributions are asked of the registry once a run: a new one
    // shows after a restart.
    static WSL: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let wsl = WSL.get_or_init(|| {
        let output = glint_platform::command("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss",
                "/s",
                "/v",
                "DistributionName",
            ])
            .output_alone();
        match output {
            Ok(output) => wsl_distros(&String::from_utf8_lossy(&output.stdout)),
            Err(error) => {
                log::debug!("WSL distributions: {error}");
                Vec::new()
            }
        }
    });
    windows_shells(&WindowsMachine {
        env: &|name| std::env::var_os(name),
        is_file: &|path| path.is_file(),
        on_path: &|name| glint_platform::find_executable(name),
        wsl,
    })
}

/// What looking for shells on Windows reads: environment variables, whether a
/// file is there, what `PATH` finds, and WSL's distributions.
#[cfg_attr(not(windows), allow(dead_code))]
struct WindowsMachine<'a> {
    env: &'a dyn Fn(&str) -> Option<std::ffi::OsString>,
    is_file: &'a dyn Fn(&Path) -> bool,
    on_path: &'a dyn Fn(&str) -> Option<PathBuf>,
    wsl: &'a [String],
}

/// The shells of a Windows machine, as VS Code finds them, in its order:
/// PowerShell 7 (from `PATH`, else where its installer, the Store, `dotnet
/// tool` or Scoop put it) and its preview, Windows PowerShell, the Command
/// Prompt, Git Bash, Cygwin, MSYS2 (its UCRT64 shell, in the terminal and the
/// folder it opens in) and each WSL distribution but Docker Desktop's own.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_shells(machine: &WindowsMachine) -> Vec<TerminalProfile> {
    let dir = |var: &str| {
        (machine.env)(var)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    };
    let below = |root: &Path, parts: &[&str]| {
        parts
            .iter()
            .fold(root.to_path_buf(), |path, part| path.join(part))
    };
    let first_file = |paths: Vec<PathBuf>| paths.into_iter().find(|path| (machine.is_file)(path));
    let profile = |name: &str, program: String, args: &[&str]| TerminalProfile {
        name: name.to_string(),
        program,
        args: args.iter().map(|arg| arg.to_string()).collect(),
    };
    let program_files: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles"]
        .into_iter()
        .filter_map(&dir)
        .collect();
    // A drive's root: `C:` alone names its current folder, `C:\` the root.
    let drive = dir("SystemDrive")
        .map(|drive| PathBuf::from(format!("{}\\", drive.display())))
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    let system32 = dir("SystemRoot")
        .or_else(|| dir("windir"))
        .unwrap_or_else(|| below(&drive, &["Windows"]))
        .join("System32");
    let mut profiles = Vec::new();

    // PowerShell 7: the one `PATH` finds, by name as before; else its own.
    let pwsh = if (machine.on_path)("pwsh.exe").is_some() {
        Some("pwsh.exe".to_string())
    } else {
        let mut places: Vec<PathBuf> = program_files
            .iter()
            .map(|root| below(root, &["PowerShell", "7", "pwsh.exe"]))
            .collect();
        if let Some(local) = dir("LOCALAPPDATA") {
            places.push(below(&local, &["Microsoft", "WindowsApps", "pwsh.exe"]));
        }
        if let Some(home) = dir("USERPROFILE") {
            places.push(below(&home, &[".dotnet", "tools", "pwsh.exe"]));
            places.push(below(
                &home,
                &["scoop", "apps", "pwsh", "current", "pwsh.exe"],
            ));
        }
        first_file(places).map(|path| path.display().to_string())
    };
    if let Some(pwsh) = pwsh {
        profiles.push(profile("PowerShell", pwsh, &[]));
    }
    let preview = first_file(
        program_files
            .iter()
            .map(|root| below(root, &["PowerShell", "7-preview", "pwsh.exe"]))
            .collect(),
    );
    if let Some(preview) = preview {
        profiles.push(profile(
            "PowerShell Preview",
            preview.display().to_string(),
            &[],
        ));
    }
    let windows_powershell = if (machine.on_path)("powershell.exe").is_some() {
        Some("powershell.exe".to_string())
    } else {
        first_file(vec![below(
            &system32,
            &["WindowsPowerShell", "v1.0", "powershell.exe"],
        )])
        .map(|path| path.display().to_string())
    };
    if let Some(program) = windows_powershell {
        profiles.push(profile("Windows PowerShell", program, &[]));
    }
    profiles.push(profile("Command Prompt", "cmd.exe".into(), &[]));

    // Git for Windows, wherever it was installed.
    let git = (machine.on_path)("git");
    if let Some(bash) = first_file(git_bash_candidates(machine.env, git.as_deref())) {
        profiles.push(profile(
            "Git Bash",
            bash.display().to_string(),
            &["--login", "-i"],
        ));
    }
    let cygwin = first_file(vec![
        below(&drive, &["cygwin64", "bin", "bash.exe"]),
        below(&drive, &["cygwin", "bin", "bash.exe"]),
    ]);
    if let Some(bash) = cygwin {
        profiles.push(profile(
            "Cygwin",
            bash.display().to_string(),
            &["--login", "-i"],
        ));
    }
    // MSYS2's own launcher keeps the folder (`-here`) and this terminal
    // (`-defterm -no-start`, no window of its own); a `.cmd` runs in cmd.
    if let Some(launcher) = first_file(vec![below(&drive, &["msys64", "msys2_shell.cmd"])]) {
        let launcher = launcher.display().to_string();
        profiles.push(profile(
            "MSYS2",
            "cmd.exe".into(),
            &["/c", &launcher, "-defterm", "-here", "-no-start", "-ucrt64"],
        ));
    }
    let wsl = system32.join("wsl.exe").display().to_string();
    for distro in machine.wsl {
        profiles.push(profile(
            &format!("{distro} (WSL)"),
            wsl.clone(),
            &["-d", distro],
        ));
    }
    profiles
}

/// The distributions `reg query …\Lxss /s /v DistributionName` lists, but
/// Docker Desktop's own (VS Code leaves them out too).
#[cfg_attr(not(windows), allow(dead_code))]
fn wsl_distros(reg_output: &str) -> Vec<String> {
    reg_output
        .lines()
        .filter_map(|line| {
            let (name, value) = line.trim().split_once("REG_SZ")?;
            (name.trim() == "DistributionName").then(|| value.trim().to_string())
        })
        .filter(|distro| !distro.is_empty() && !distro.starts_with("docker-desktop"))
        .collect()
}

/// Where Git for Windows keeps its Bash, most likely first, as VS Code looks:
/// beside the `git` that `PATH` finds (`<git>\cmd\git.exe` → `<git>\bin\bash.exe`),
/// then the folders its installer and Scoop use. `env` reads an environment
/// variable. Not the `bash.exe` of `PATH`: on Windows that is usually WSL's.
#[cfg_attr(not(windows), allow(dead_code))]
fn git_bash_candidates(
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
    git_on_path: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    // `cmd\git.exe`, `bin\git.exe` or `mingw64\bin\git.exe` below the root.
    if let Some(git) = git_on_path {
        roots.extend(git.ancestors().skip(2).take(2).map(Path::to_path_buf));
    }
    for (var, below) in [
        ("ProgramW6432", "Git"),
        ("ProgramFiles", "Git"),
        ("ProgramFiles(x86)", "Git"),
        ("LOCALAPPDATA", "Programs/Git"),
        ("USERPROFILE", "scoop/apps/git/current"),
        ("USERPROFILE", "scoop/apps/git-with-openssh/current"),
        ("ProgramData", "scoop/apps/git/current"),
    ] {
        if let Some(dir) = env(var).filter(|dir| !dir.is_empty()) {
            roots.push(
                below
                    .split('/')
                    .fold(PathBuf::from(dir), |path, part| path.join(part)),
            );
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in roots {
        for bash in [
            root.join("bin").join("bash.exe"),
            root.join("usr").join("bin").join("bash.exe"),
        ] {
            if !candidates.contains(&bash) {
                candidates.push(bash);
            }
        }
    }
    candidates
}

/// Profiles for the shells at `paths`, each kind (file name) once — the first
/// path wins — with `login` (the login shell's path) first, then [`KNOWN`],
/// then the rest by name.
#[cfg_attr(not(unix), allow(dead_code))]
fn ordered(paths: Vec<PathBuf>, login: Option<&str>) -> Vec<TerminalProfile> {
    let mut profiles: Vec<TerminalProfile> = Vec::new();
    let login_file = login.and_then(|path| Path::new(path).file_name()?.to_str());
    // The login shell's own path is the one to run for its kind.
    let paths = login.map(PathBuf::from).into_iter().chain(paths);
    for path in paths {
        let Some(profile) = shell_profile(&path) else {
            continue;
        };
        let file = path.file_name().and_then(|name| name.to_str());
        let seen = profiles.iter().any(|other| {
            Path::new(&other.program)
                .file_name()
                .and_then(|name| name.to_str())
                == file
        });
        if !seen {
            profiles.push(profile);
        }
    }
    let rank = |profile: &TerminalProfile| {
        let file = Path::new(&profile.program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let place = if Some(file.as_str()) == login_file {
            0
        } else {
            KNOWN
                .iter()
                .position(|known| *known == file)
                .map_or(KNOWN.len() + 1, |at| at + 1)
        };
        (place, file)
    };
    profiles.sort_by_key(rank);
    profiles
}

/// Whether `program` can be run: a path that is there, or a name in `PATH` (on
/// Windows with the extensions it runs: `pwsh` is `pwsh.exe`).
fn runs(program: &str) -> bool {
    glint_platform::process::runs(program)
}

/// The profiles a new terminal is offered: the shells found on the machine,
/// with this machine's `terminal.integrated.profiles.*` over them — a named
/// profile replaces a found one or adds to the list, `null` hides one.
pub fn profiles(settings: &Settings) -> Vec<TerminalProfile> {
    merged(detected(), settings, Platform::native(), runs)
}

fn merged(
    mut profiles: Vec<TerminalProfile>,
    settings: &Settings,
    platform: Platform,
    runs: impl Fn(&str) -> bool,
) -> Vec<TerminalProfile> {
    for (name, configured) in settings.terminal.profiles(platform) {
        let at = profiles.iter().position(|profile| &profile.name == name);
        let Some(configured) = configured else {
            // Hidden.
            if let Some(at) = at {
                profiles.remove(at);
            }
            continue;
        };
        let Some(program) = configured
            .path
            .candidates()
            .into_iter()
            .map(str::trim)
            .find(|program| !program.is_empty() && runs(program))
        else {
            continue;
        };
        let profile = TerminalProfile {
            name: name.clone(),
            program: program.to_string(),
            args: configured.args.clone(),
        };
        match at {
            Some(at) => profiles[at] = profile,
            None => profiles.push(profile),
        }
    }
    profiles
}

/// The profile a new terminal starts with, if the settings name one: this
/// machine's `terminal.integrated.defaultProfile.*` among `profiles`. `None`: the
/// login shell (or `glint.terminal.shell`).
pub fn default_profile<'a>(
    settings: &Settings,
    profiles: &'a [TerminalProfile],
) -> Option<&'a TerminalProfile> {
    default_profile_on(settings, profiles, Platform::native())
}

fn default_profile_on<'a>(
    settings: &Settings,
    profiles: &'a [TerminalProfile],
    platform: Platform,
) -> Option<&'a TerminalProfile> {
    let name = settings.terminal.default_profile(platform)?;
    profiles.iter().find(|profile| profile.name == name)
}

/// The shell a plain terminal runs when the settings name none: `None` on macOS
/// and Linux, where it is the login shell (`$SHELL`); on Windows the first of the
/// found ones (PowerShell 7, else Windows PowerShell, else the Command Prompt).
pub fn fallback_shell() -> Option<ShellCommand> {
    if !cfg!(windows) {
        return None;
    }
    detected().first().map(TerminalProfile::command)
}

/// The name of the profile a new terminal starts with, for a mark in the
/// list: the settings' default, else the profile of the shell a plain
/// terminal runs (`glint.terminal.shell`, else `$SHELL`; on Windows the first
/// shell found).
pub fn default_name(settings: &Settings, profiles: &[TerminalProfile]) -> Option<String> {
    default_name_on(settings, profiles, Platform::native())
}

fn default_name_on(
    settings: &Settings,
    profiles: &[TerminalProfile],
    platform: Platform,
) -> Option<String> {
    if let Some(profile) = default_profile_on(settings, profiles, platform) {
        return Some(profile.name.clone());
    }
    let configured = settings
        .glint
        .terminal_shell
        .clone()
        .filter(|shell| !shell.trim().is_empty());
    let shell = match configured {
        Some(shell) => shell,
        // No `$SHELL` on Windows: a plain terminal runs the first shell found.
        None if platform.is_windows() => fallback_shell()?.program,
        None => std::env::var("SHELL").ok()?,
    };
    let file = Path::new(&shell).file_name()?.to_str()?.to_string();
    profiles
        .iter()
        .find(|profile| {
            profile.program == shell
                || Path::new(&profile.program)
                    .file_name()
                    .and_then(|name| name.to_str())
                    == Some(file.as_str())
        })
        .map(|profile| profile.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_bash_is_looked_for_beside_git_then_where_installers_put_it() {
        let root = PathBuf::from("D:").join("Tools").join("Git");
        let git = root.join("cmd").join("git.exe");
        let program_files = PathBuf::from("C:").join("Program Files");
        let home = PathBuf::from("C:").join("Users").join("me");
        let env = |name: &str| match name {
            "ProgramW6432" | "ProgramFiles" => Some(program_files.clone().into_os_string()),
            "USERPROFILE" => Some(home.clone().into_os_string()),
            "ProgramFiles(x86)" => Some(std::ffi::OsString::new()),
            _ => None,
        };
        let found = git_bash_candidates(env, Some(&git));
        let bash = |root: &Path| root.join("bin").join("bash.exe");
        // The `git` of `PATH` first: its root's Bash.
        assert_eq!(found[0], bash(&root));
        assert!(found.contains(&root.join("usr").join("bin").join("bash.exe")));
        // Then the installer's folder, once although two variables name it.
        let installed = bash(&program_files.join("Git"));
        assert_eq!(found.iter().filter(|path| **path == installed).count(), 1);
        assert!(found.contains(&bash(
            &home.join("scoop").join("apps").join("git").join("current")
        )));
        // An empty variable names no folder.
        assert!(!found.iter().any(|path| path.starts_with("Git")));
        // `mingw64\bin\git.exe` leads to the same root.
        let deep = root.join("mingw64").join("bin").join("git.exe");
        assert!(git_bash_candidates(|_| None, Some(&deep)).contains(&bash(&root)));
        // Without git on `PATH` or any variable there is nothing to look at.
        assert!(git_bash_candidates(|_| None, None).is_empty());
    }
    /// A Windows machine with everything VS Code finds: PowerShell 7 out of
    /// `PATH` (where its installer put it) and its preview, Windows PowerShell,
    /// Git for Windows, Cygwin, MSYS2 and two WSL distributions.
    #[test]
    fn a_windows_machine_offers_what_vs_code_finds() {
        use std::ffi::OsString;
        let drive = PathBuf::from("C:\\");
        let program_files = drive.join("Program Files");
        let system_root = drive.join("Windows");
        let env = |name: &str| -> Option<OsString> {
            match name {
                "SystemDrive" => Some("C:".into()),
                "SystemRoot" => Some(system_root.clone().into_os_string()),
                "ProgramW6432" | "ProgramFiles" => Some(program_files.clone().into_os_string()),
                _ => None,
            }
        };
        let installed = [
            program_files.join("PowerShell").join("7").join("pwsh.exe"),
            program_files
                .join("PowerShell")
                .join("7-preview")
                .join("pwsh.exe"),
            program_files.join("Git").join("bin").join("bash.exe"),
            drive.join("cygwin64").join("bin").join("bash.exe"),
            drive.join("msys64").join("msys2_shell.cmd"),
        ];
        let is_file = |path: &Path| installed.iter().any(|file| file == path);
        let on_path = |name: &str| (name == "powershell.exe").then(|| PathBuf::from(name));
        let wsl = vec!["Ubuntu-24.04".to_string(), "Debian".to_string()];
        let shells = windows_shells(&WindowsMachine {
            env: &env,
            is_file: &is_file,
            on_path: &on_path,
            wsl: &wsl,
        });
        let names: Vec<&str> = shells.iter().map(|shell| shell.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "PowerShell",
                "PowerShell Preview",
                "Windows PowerShell",
                "Command Prompt",
                "Git Bash",
                "Cygwin",
                "MSYS2",
                "Ubuntu-24.04 (WSL)",
                "Debian (WSL)"
            ]
        );
        let by = |name: &str| shells.iter().find(|shell| shell.name == name).unwrap();
        assert_eq!(by("PowerShell").program, installed[0].display().to_string());
        assert_eq!(
            by("Windows PowerShell").program,
            "powershell.exe",
            "by name"
        );
        assert_eq!(by("Cygwin").args, ["--login", "-i"]);
        let msys = by("MSYS2");
        assert_eq!(msys.program, "cmd.exe");
        assert_eq!(msys.args[1], installed[4].display().to_string());
        assert!(msys.args.contains(&"-here".to_string()));
        let ubuntu = by("Ubuntu-24.04 (WSL)");
        assert_eq!(
            ubuntu.program,
            system_root
                .join("System32")
                .join("wsl.exe")
                .display()
                .to_string()
        );
        assert_eq!(ubuntu.args, ["-d", "Ubuntu-24.04"]);

        // A bare machine: Windows PowerShell where Windows keeps it, and cmd.
        let bare = windows_shells(&WindowsMachine {
            env: &env,
            is_file: &|path: &Path| {
                path == system_root
                    .join("System32")
                    .join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe")
            },
            on_path: &|_| None,
            wsl: &[],
        });
        let names: Vec<&str> = bare.iter().map(|shell| shell.name.as_str()).collect();
        assert_eq!(names, ["Windows PowerShell", "Command Prompt"]);
    }

    #[test]
    fn wsl_distributions_come_from_the_registry_but_docker_desktops() {
        let output = "\r\n\
            HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{1}\r\n    \
            DistributionName    REG_SZ    Ubuntu\r\n\r\n\
            HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{2}\r\n    \
            DistributionName    REG_SZ    docker-desktop\r\n\r\n\
            HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{3}\r\n    \
            DistributionName    REG_SZ    Arch Linux\r\n\r\n\
            End of search: 3 match(es) found.\r\n";
        assert_eq!(wsl_distros(output), ["Ubuntu", "Arch Linux"]);
        assert!(
            wsl_distros(
                "ERROR: The system was unable to find the specified registry key or value."
            )
            .is_empty()
        );
    }

    use glint_settings::{LayerKind, SettingsStore};

    fn settings(text: &str) -> Settings {
        let mut store = SettingsStore::new();
        store.set_text(LayerKind::User, text);
        store.settings().clone()
    }

    fn found(paths: &[&str], login: Option<&str>) -> Vec<(String, String)> {
        ordered(paths.iter().map(PathBuf::from).collect(), login)
            .into_iter()
            .map(|profile| (profile.name, profile.program))
            .collect()
    }

    #[test]
    fn shells_are_named_and_ordered() {
        let list = found(
            &[
                "/bin/bash",
                "/bin/csh",
                "/bin/sh",
                "/bin/zsh",
                "/opt/homebrew/bin/fish",
                "/opt/homebrew/bin/bash",
                "/usr/local/bin/pwsh",
            ],
            Some("/opt/homebrew/bin/fish"),
        );
        let names: Vec<&str> = list.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["fish", "zsh", "bash", "PowerShell", "sh", "csh"],
            "the login shell, the well-known ones, the rest"
        );
        // Each kind once: the first bash found; the login shell by its own path.
        assert_eq!(list[2].1, "/bin/bash");
        assert_eq!(list[0].1, "/opt/homebrew/bin/fish");
        let profile = shell_profile(Path::new("/bin/zsh")).expect("zsh");
        assert_eq!(profile.args, ["-l"], "a login shell");
        assert_eq!(profile.command().program, "/bin/zsh");
    }

    #[test]
    fn the_real_machine_has_a_shell() {
        let shells = detected();
        assert!(!shells.is_empty(), "at least one shell is found");
        assert!(shells.iter().all(|shell| !shell.name.is_empty()));
    }

    #[test]
    fn settings_add_replace_and_hide_profiles() {
        let base = vec![
            TerminalProfile {
                name: "zsh".into(),
                program: "/bin/zsh".into(),
                args: vec!["-l".into()],
            },
            TerminalProfile {
                name: "csh".into(),
                program: "/bin/csh".into(),
                args: vec!["-l".into()],
            },
        ];
        let s = settings(
            r#"{
                "terminal.integrated.profiles.osx": {
                    "csh": null,
                    "zsh": { "path": "/opt/zsh", "args": [] },
                    "tmux": { "path": ["/missing/tmux", "tmux"], "args": ["new", "-A"] },
                    "gone": { "path": "/missing/shell" }
                },
                "terminal.integrated.defaultProfile.osx": "tmux"
            }"#,
        );
        let exists = |program: &str| matches!(program, "/opt/zsh" | "tmux");
        let list = merged(base, &s, Platform::Mac, exists);
        let shown: Vec<(&str, &str, Vec<&str>)> = list
            .iter()
            .map(|p| {
                (
                    p.name.as_str(),
                    p.program.as_str(),
                    p.args.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("zsh", "/opt/zsh", vec![]),
                ("tmux", "tmux", vec!["new", "-A"]),
            ],
            "csh is hidden, zsh replaced, tmux added by the first path that runs, \
             a profile whose program is missing is left out"
        );
        assert_eq!(
            default_profile_on(&s, &list, Platform::Mac).map(|p| p.name.as_str()),
            Some("tmux")
        );
        assert_eq!(
            default_name_on(&s, &list, Platform::Mac).as_deref(),
            Some("tmux")
        );
        // What "Default Terminal" writes is the key the same system reads.
        assert_eq!(
            default_profile_key(Platform::Mac),
            "terminal.integrated.defaultProfile.osx"
        );
        assert_eq!(
            default_profile_key(Platform::Linux),
            "terminal.integrated.defaultProfile.linux"
        );
        assert_eq!(
            default_profile_key(Platform::Windows),
            "terminal.integrated.defaultProfile.windows"
        );
        // The keys of another system are not this one's.
        assert_eq!(default_profile_on(&s, &list, Platform::Linux), None);
        assert_eq!(merged(Vec::new(), &s, Platform::Windows, exists), []);
        // A default that names nothing falls back to the plain terminal's shell.
        let s = settings(
            r#"{ "terminal.integrated.defaultProfile.osx": "nope",
                 "glint.terminal.shell": "/opt/zsh" }"#,
        );
        assert_eq!(default_profile_on(&s, &list, Platform::Mac), None);
        assert_eq!(
            default_name_on(&s, &list, Platform::Mac).as_deref(),
            Some("zsh")
        );
    }
}
