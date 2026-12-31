//! Running a program on another machine over SSH or over Glint's own link to a paired Glint there.
//!
//! A [`Machine`] says how commands reach it ([`Carrier`]). Over SSH, the local `ssh` runs
//! each command there through the shell `sshd` starts. Over a link, the local program is
//! Glint itself as its link helper (`glint --link-exec …`, see `glint_link::cli`), which
//! asks the Glint there to run the program with its arguments as they are, and to read and
//! write files directly: it exits as `ssh` does (the program's code, 255 for a machine it
//! could not reach), so everything that starts `ssh` and reads its streams carries a link
//! unchanged. [`Machine::carry_args`] gives the arguments of either.
//!
//! Glint reaches another machine with the system's `ssh` and nothing else there: no service
//! of its own, only SSH, git and the agent CLIs. A command for that machine is a
//! [`Command`]: a program, its arguments, the folder it runs in and the variables it gets,
//! which [`Command::line`] writes as one line for the shell `sshd` runs it with there, quoted
//! for that shell ([`Shell`]): POSIX `sh`, Windows `cmd.exe` (OpenSSH's default on Windows) or
//! PowerShell. [`Command::to_ssh`] is the local `ssh` that carries it, which is started
//! through [`crate::process::Spawn`] like any other program.
//!
//! `ssh` always runs with `-T` (no terminal: the agent's stream is plain lines) and
//! `BatchMode=yes`: a machine that wants a password or a new host key fails at once with
//! `ssh`'s reason, never waits for an answer nobody sees.
//!
//! ```
//! use glint_platform::remote::{Command, Shell};
//! let line = Command::new("git")
//!     .args(["clone", "https://github.com/glinthq/glint"])
//!     .current_dir("glint work")
//!     .line(Shell::Posix);
//! assert_eq!(line, "cd 'glint work' && exec git clone https://github.com/glinthq/glint");
//! ```

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;

use crate::Platform;
use crate::process::Spawn as _;

/// How long `ssh` tries to reach a machine before it gives up, in seconds: a machine that is
/// asleep or away says so in this time, not after the system's own minutes.
pub const CONNECT_TIMEOUT_SECS: u32 = 10;

/// The shell `sshd` runs a command with on the other machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shell {
    /// `sh` and its kin: macOS, Linux, and Windows with Git Bash as OpenSSH's shell.
    Posix,
    /// `cmd.exe`: OpenSSH's default shell on Windows.
    Cmd,
    /// PowerShell set as OpenSSH's shell on Windows.
    PowerShell,
}

impl Shell {
    /// Its stable name, as settings and the machine's state keep it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Shell::Posix => "posix",
            Shell::Cmd => "cmd",
            Shell::PowerShell => "powershell",
        }
    }

    /// The shell [`Shell::as_str`] names.
    pub fn parse(name: &str) -> Option<Shell> {
        match name {
            "posix" => Some(Shell::Posix),
            "cmd" => Some(Shell::Cmd),
            "powershell" => Some(Shell::PowerShell),
            _ => None,
        }
    }
}

/// How commands reach another machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Carrier {
    /// The system's `ssh`: [`Machine::ssh`] is `ssh`, [`Machine::target`] its target.
    #[default]
    Ssh,
    /// Glint's own link to the Glint there: [`Machine::ssh`] is the local Glint as its link helper,
    /// [`Machine::target`] the host's key (64 hex digits).
    Link {
        /// The link's folder here: this Glint's key, and where each host was last reached.
        state: PathBuf,
        /// Addresses to try first (`100.64.0.7:47107`), from pairing.
        addresses: Vec<String>,
    },
}

/// The first argument of the link helper (`glint_link::cli::FLAG`).
pub const LINK_FLAG: &str = "--link-exec";

/// The exit code of the link helper for a machine with another Glint version.
pub const LINK_VERSIONS_DIFFER: i32 = 254;

/// The exit code of the link helper for a file or folder that is not there.
const LINK_MISSING: i32 = 3;

/// Set in the link helper's own environment, it makes a session's helper say on its stdout, in lines
/// between the program's, where the session is: [`LinkNote`]. The helper then also waits for a
/// machine that is away from the start, and when its own stdin ends (the Glint that started it is
/// gone) it lets go of the session instead of ending the program's input.
pub const LINK_NOTES: &str = "GLINT_LINK_NOTES";

/// Set in the link helper's own environment, it makes the helper only take a session up, never start
/// one, from this many bytes of its output on ([`LinkNote::At`]).
pub const LINK_RESUME_AT: &str = "GLINT_LINK_RESUME_AT";

/// Set in the link helper's own environment beside [`LINK_NOTES`], it makes the helper end the session
/// there once Glint is gone, closed or crashed: the agent in it is one no later Glint can take up.
pub const LINK_ENDS: &str = "GLINT_LINK_ENDS";

/// What a session's link helper says about the link, asked to by [`LINK_NOTES`]: a line of its own on
/// stdout, which starts with a byte no agent's line of JSON has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkNote {
    /// The session was started there, or taken up again: what follows is its output.
    On,
    /// The machine does not answer. The helper goes on asking, and says [`LinkNote::On`] once it
    /// does.
    Away,
    /// All lines so far together with what the program wrote to stderr are this many bytes of its
    /// output: from here a helper can take the session up again ([`LINK_RESUME_AT`]).
    At(u64),
    /// The machine has this many bytes of what was written to the session, from its start on. It is
    /// said after every [`LinkNote::On`], and as more is taken.
    Took(u64),
    /// The machine answers and has no such session: it was restarted, or the session was ended. The
    /// helper ends after this.
    Gone,
}

impl LinkNote {
    /// What every note starts with.
    const MARK: &str = "\u{1e}glint-link ";

    /// The note a line of the helper's stdout is, if it is one.
    pub fn parse(line: &str) -> Option<LinkNote> {
        let note = line.strip_prefix(LinkNote::MARK)?.trim_end();
        match note {
            "on" => Some(LinkNote::On),
            "away" => Some(LinkNote::Away),
            "gone" => Some(LinkNote::Gone),
            _ => {
                let (what, bytes) = note.split_once(' ')?;
                let bytes = bytes.parse().ok()?;
                match what {
                    "at" => Some(LinkNote::At(bytes)),
                    "took" => Some(LinkNote::Took(bytes)),
                    _ => None,
                }
            }
        }
    }
}

impl std::fmt::Display for LinkNote {
    /// The line that says it, without its end.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mark = LinkNote::MARK;
        match self {
            LinkNote::On => write!(f, "{mark}on"),
            LinkNote::Away => write!(f, "{mark}away"),
            LinkNote::At(at) => write!(f, "{mark}at {at}"),
            LinkNote::Took(bytes) => write!(f, "{mark}took {bytes}"),
            LinkNote::Gone => write!(f, "{mark}gone"),
        }
    }
}

/// Another machine: how commands reach it and what runs there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Machine {
    /// The local program that carries commands there: `ssh`, or Glint itself as its link
    /// helper ([`Carrier::Link`]).
    pub ssh: PathBuf,
    /// Where the carrier goes: the target as `ssh` takes it (`pc`, `anna@100.64.0.7`, an
    /// alias from `~/.ssh/config`), or the host's key for a link.
    pub target: String,
    /// Its system: the separators of its paths.
    pub platform: Platform,
    /// The shell its commands are quoted for (over a link no shell reads a command; the
    /// shell only picks the script runner of [`Machine::read_file`] and its kin, which a
    /// link does not use).
    pub shell: Shell,
    /// How commands reach it.
    pub carrier: Carrier,
}

impl Machine {
    /// `parts` joined onto `base` with this machine's separators ([`join`]).
    pub fn join(&self, base: &str, parts: &[&str]) -> String {
        join(self.platform, base, parts)
    }

    /// The arguments of the local carrier ([`Machine::ssh`]) that run `command` there: `ssh`'s
    /// ([`ssh_args`]), or the link helper's.
    pub fn carry_args(&self, command: &Command) -> Vec<OsString> {
        self.carry_args_in(command, None)
    }

    /// [`Machine::carry_args`] for a program that, over a link, runs in the session `id` there and
    /// goes on when the link breaks: the helper takes it up again, and so does a helper started
    /// later with the same id. `max` is the most sessions this machine may keep running there (0:
    /// no limit). Over SSH the session is not kept.
    pub fn carry_session_args(&self, command: &Command, id: &str, max: u32) -> Vec<OsString> {
        self.carry_args_in(command, Some((id, max)))
    }

    fn carry_args_in(&self, command: &Command, session: Option<(&str, u32)>) -> Vec<OsString> {
        match &self.carrier {
            Carrier::Ssh => ssh_args(&self.target, &command.line(self.shell)),
            Carrier::Link { .. } => {
                let mut args = self.link_args("run");
                if let Some((id, max)) = session {
                    args.push("--session".into());
                    args.push(id.into());
                    args.push("--max".into());
                    args.push(max.to_string().into());
                }
                if let Some(cwd) = &command.cwd {
                    args.push("--cwd".into());
                    args.push(cwd.into());
                }
                for (name, value) in &command.env {
                    args.push("--env".into());
                    args.push(format!("{name}={value}").into());
                }
                args.push("--".into());
                args.push(command.program.clone().into());
                args.extend(command.args.iter().map(OsString::from));
                args
            }
        }
    }

    /// The local carrier that runs `command` there, with no console window on Windows.
    /// Start it through [`crate::process::Spawn`].
    pub fn carry(&self, command: &Command) -> std::process::Command {
        let mut carrier = crate::command(&self.ssh);
        carrier.args(self.carry_args(command));
        carrier
    }

    /// The link helper's arguments up to the request `op`.
    fn link_args(&self, op: &str) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![LINK_FLAG.into()];
        if let Carrier::Link { state, addresses } = &self.carrier {
            args.push("--state".into());
            args.push(state.as_os_str().to_owned());
            args.push("--to".into());
            args.push(self.target.clone().into());
            for address in addresses {
                args.push("--at".into());
                args.push(address.into());
            }
        }
        args.push(op.into());
        args
    }

    /// Runs the link helper's request `op` on `path`, with `input` on its stdin.
    fn link(&self, op: &str, path: Option<&str>, input: Option<&[u8]>) -> Result<Output, Error> {
        let mut helper = crate::command(&self.ssh);
        helper.args(self.link_args(op));
        if let Some(path) = path {
            helper.arg(path);
        }
        run_carrier(self, helper, input)
    }

    /// Runs `command` there and waits for it (see [`run`]).
    pub fn run(&self, command: &Command) -> Result<Output, Error> {
        run(self, command, None)
    }

    /// Runs `command` there with `input` as its stdin, and waits for it (see [`run`]).
    pub fn run_with_input(&self, command: &Command, input: &[u8]) -> Result<Output, Error> {
        run(self, command, Some(input))
    }

    /// A command that runs `script` with this machine's own script runner: `sh` on a POSIX
    /// machine, with `args` as `$1`, `$2`…; Windows PowerShell on Windows, whatever the shell
    /// `sshd` runs there, with `args` quoted into the script where it says `{1}`, `{2}`…
    fn script(&self, posix: &str, powershell: &str, args: &[&str]) -> Command {
        match self.shell {
            Shell::Posix => Command::new("sh")
                .arg("-c")
                .arg(posix)
                .arg("sh")
                .args(args.iter().copied()),
            Shell::Cmd | Shell::PowerShell => {
                let mut script = powershell.to_string();
                for (at, arg) in args.iter().enumerate() {
                    script =
                        script.replace(&format!("{{{}}}", at + 1), &quote(Shell::PowerShell, arg));
                }
                Command::new("powershell")
                    .args(["-NoProfile", "-NonInteractive", "-Command"])
                    .arg(script)
            }
        }
    }

    /// The bytes of the file `path` there, `None` when there is no such file. Read as they
    /// are: through base64 on Windows, whose shells would change them. Blocking.
    pub fn read_file(&self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            return match self.link("read", Some(path), None) {
                Ok(output) => Ok(Some(output.stdout)),
                Err(Error::Failed {
                    code: Some(LINK_MISSING),
                    ..
                }) => Ok(None),
                Err(error) => Err(error),
            };
        }
        let command = self.script(
            r#"if [ -f "$1" ]; then exec cat -- "$1"; else exit 3; fi"#,
            "if (Test-Path -LiteralPath {1} -PathType Leaf) { [Convert]::ToBase64String([IO.File]::ReadAllBytes({1})) } else { exit 3 }",
            &[path],
        );
        match self.run(&command) {
            Ok(output) => match self.shell {
                Shell::Posix => Ok(Some(output.stdout)),
                Shell::Cmd | Shell::PowerShell => base64_decode(&output.stdout)
                    .map(Some)
                    .ok_or_else(|| Error::Failed {
                        code: None,
                        stderr: format!("{path} came back unreadable."),
                    }),
            },
            Err(Error::Failed { code: Some(3), .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Writes `bytes` into the file `path` there, its folders made first. Blocking.
    pub fn write_file(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            return self.link("write", Some(path), Some(bytes)).map(|_| ());
        }
        let command = self.script(
            r#"mkdir -p -- "$(dirname -- "$1")" && exec cat > "$1""#,
            "$d = Split-Path -Parent {1}; if ($d) { New-Item -ItemType Directory -Force -Path $d | Out-Null }; [IO.File]::WriteAllBytes({1}, [Convert]::FromBase64String([Console]::In.ReadToEnd()))",
            &[path],
        );
        let input = match self.shell {
            Shell::Posix => bytes.to_vec(),
            Shell::Cmd | Shell::PowerShell => base64_encode(bytes).into_bytes(),
        };
        self.run_with_input(&command, &input).map(|_| ())
    }

    /// The files under the folder `path` there, relative to it with `/` between folders,
    /// sorted; empty when there is no such folder. Blocking.
    pub fn list_files(&self, path: &str) -> Result<Vec<String>, Error> {
        let output = if matches!(self.carrier, Carrier::Link { .. }) {
            self.link("list", Some(path), None)?
        } else {
            let command = self.script(
                r#"[ -d "$1" ] || exit 0; cd -- "$1" && find . -type f | sed 's|^\./||'"#,
                "if (Test-Path -LiteralPath {1} -PathType Container) { $r = (Resolve-Path -LiteralPath {1}).Path.TrimEnd('\\') + '\\'; Get-ChildItem -LiteralPath {1} -Recurse -File | ForEach-Object { $_.FullName.Substring($r.Length).Replace('\\', '/') } }",
                &[path],
            );
            self.run(&command)?
        };
        let mut files: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        files.sort();
        Ok(files)
    }

    /// Over a link: the files under the folder `path` there with their sizes and times, or the file
    /// `path` alone, one JSON object a line (`glint_link::wire::FileInfo`). Over SSH there is no
    /// Glint to say it: an error. Blocking.
    pub fn stat_text(&self, path: &str) -> Result<String, Error> {
        if !matches!(self.carrier, Carrier::Link { .. }) {
            return Err(Error::Failed {
                code: None,
                stderr: "There is no Glint on that machine.".into(),
            });
        }
        let output = self.link("stat", Some(path), None)?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Removes the folder `path` there with what is in it; a missing one is no error.
    /// Blocking.
    pub fn remove_dir(&self, path: &str) -> Result<(), Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            return self.link("rmdir", Some(path), None).map(|_| ());
        }
        let command = self.script(
            r#"exec rm -rf -- "$1""#,
            "if (Test-Path -LiteralPath {1}) { Remove-Item -LiteralPath {1} -Recurse -Force }",
            &[path],
        );
        self.run(&command).map(|_| ())
    }

    /// Makes the folder `path` there with the folders above it; one already there is no
    /// error. Blocking.
    pub fn make_dir(&self, path: &str) -> Result<(), Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            return self.link("mkdir", Some(path), None).map(|_| ());
        }
        let command = self.script(
            r#"exec mkdir -p -- "$1""#,
            "New-Item -ItemType Directory -Force -Path {1} | Out-Null",
            &[path],
        );
        self.run(&command).map(|_| ())
    }

    /// The home folder there: where `ssh` starts a command, and what a relative path there
    /// is relative to. Blocking.
    pub fn home(&self) -> Result<String, Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            let output = self.link("home", None, None)?;
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
        let command = self.script("pwd", "(Get-Location).Path", &[]);
        let output = self.run(&command)?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Over a link: this machine's sessions there, as the helper prints them (a JSON list); over
    /// SSH, which keeps none, an empty list. Blocking.
    pub fn sessions_text(&self) -> Result<String, Error> {
        if !matches!(self.carrier, Carrier::Link { .. }) {
            return Ok("[]".into());
        }
        let output = self.link("sessions", None, None)?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Over a link: ends the session `id` there if it runs and removes its log. Nothing over
    /// SSH. Blocking.
    pub fn end_session(&self, id: &str) -> Result<(), Error> {
        if !matches!(self.carrier, Carrier::Link { .. }) {
            return Ok(());
        }
        self.link("endsession", Some(id), None).map(|_| ())
    }

    /// Over a link: one reading of how busy the machine is, as the helper prints it (JSON);
    /// `None` over SSH, which does not say. Blocking.
    pub fn load_text(&self) -> Result<Option<String>, Error> {
        if !matches!(self.carrier, Carrier::Link { .. }) {
            return Ok(None);
        }
        let output = self.link("load", None, None)?;
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ))
    }

    /// `path` there as a full path: one that is relative is taken from the home folder.
    /// Blocking when it asks for the home folder.
    pub fn absolute(&self, path: &str) -> Result<String, Error> {
        if is_absolute(self.platform, path) {
            return Ok(join(self.platform, path, &[]));
        }
        let home = self.home()?;
        let inner = path.trim_start_matches("~/").trim_start_matches('~');
        Ok(join(self.platform, &home, &[inner]))
    }

    /// Whether the folder `path` there exists. Blocking.
    pub fn is_dir(&self, path: &str) -> Result<bool, Error> {
        if matches!(self.carrier, Carrier::Link { .. }) {
            return match self.link("isdir", Some(path), None) {
                Ok(_) => Ok(true),
                Err(Error::Failed {
                    code: Some(LINK_MISSING),
                    ..
                }) => Ok(false),
                Err(error) => Err(error),
            };
        }
        let command = self.script(
            r#"[ -d "$1" ] || exit 3"#,
            "if (-not (Test-Path -LiteralPath {1} -PathType Container)) { exit 3 }",
            &[path],
        );
        match self.run(&command) {
            Ok(_) => Ok(true),
            Err(Error::Failed { code: Some(3), .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in standard base64, with padding.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (at, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if at <= chunk.len() {
                out.push(char::from(BASE64[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of standard base64 `text`; white space is skipped. `None` for text that is not
/// base64.
pub fn base64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut n: u32 = 0;
    let mut bits = 0;
    for &c in text {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        n = (n << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((n >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// `parts` joined onto `base` with `platform`'s separator; a `/` or `\` already in `base` or a
/// part becomes that separator, so `D:/glint-work` and `glint` give `D:\glint-work\glint` on
/// Windows. A base that starts with `~/` is taken from the home folder, where `ssh` starts a
/// command: `~/work` is `work`.
pub fn join(platform: Platform, base: &str, parts: &[&str]) -> String {
    let separator = platform.path_separator();
    let base = base
        .strip_prefix("~/")
        .or_else(|| base.strip_prefix("~\\"))
        .unwrap_or(if base == "~" { "" } else { base });
    let mut out: String = base.replace(['/', '\\'], &separator.to_string());
    for part in parts.iter().filter(|part| !part.is_empty()) {
        if !out.is_empty() && !out.ends_with(separator) {
            out.push(separator);
        }
        out.push_str(&part.replace(['/', '\\'], &separator.to_string()));
    }
    if out.is_empty() {
        out.push('.');
    }
    out
}

/// Whether `path` is a full path on `platform`: `/…` anywhere, and `C:\…`, `C:/…` or
/// `\\server\…` on Windows.
pub fn is_absolute(platform: Platform, path: &str) -> bool {
    if path.starts_with('/') {
        return true;
    }
    if !platform.is_windows() {
        return false;
    }
    let bytes = path.as_bytes();
    path.starts_with("\\\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

/// A program to run on another machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: Vec<(String, String)>,
}

impl Command {
    /// A command that runs `program` (a name on that machine's `PATH`, or its path there).
    pub fn new(program: impl Into<String>) -> Command {
        Command {
            program: program.into(),
            ..Command::default()
        }
    }

    /// Adds an argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Command {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    pub fn args<I, S>(mut self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// The folder it runs in, as that machine writes it (from [`join`]).
    pub fn current_dir(mut self, folder: impl Into<String>) -> Command {
        self.cwd = Some(folder.into());
        self
    }

    /// A variable it is started with.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Command {
        self.env.push((name.into(), value.into()));
        self
    }

    /// The program.
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The arguments.
    pub fn arguments(&self) -> &[String] {
        &self.args
    }

    /// The line `shell` runs: into the folder, the variables set, then the program with its
    /// arguments, each quoted so that it reaches the program as it is.
    pub fn line(&self, shell: Shell) -> String {
        let mut steps: Vec<String> = Vec::new();
        match shell {
            Shell::Posix => {
                if let Some(cwd) = &self.cwd {
                    steps.push(format!("cd {}", quote(shell, cwd)));
                }
                // `exec` replaces the shell, so that the program is what `ssh` ends; `env`
                // gives it the variables (an assignment before `exec` may not reach it).
                let mut run = String::from("exec");
                if !self.env.is_empty() {
                    run.push_str(" env");
                }
                for (name, value) in &self.env {
                    run.push_str(&format!(" {name}={}", quote(shell, value)));
                }
                run.push(' ');
                run.push_str(&quote(shell, &self.program));
                for arg in &self.args {
                    run.push(' ');
                    run.push_str(&quote(shell, arg));
                }
                steps.push(run);
            }
            Shell::Cmd => {
                if let Some(cwd) = &self.cwd {
                    steps.push(format!("cd /d {}", quote(shell, cwd)));
                }
                for (name, value) in &self.env {
                    // Always quoted: `set X=v && …` would keep the space before `&&` in the
                    // value. `set` reads its quotes itself, so the value is not split as a
                    // program's argument would be (no doubled backslashes).
                    steps.push(format!(
                        "set ^\"{}^\"",
                        cmd_escape(&format!("{name}={value}"))
                    ));
                }
                let mut run = quote(shell, &self.program);
                for arg in &self.args {
                    run.push(' ');
                    run.push_str(&quote(shell, arg));
                }
                steps.push(run);
            }
            Shell::PowerShell => {
                if let Some(cwd) = &self.cwd {
                    steps.push(format!("Set-Location -LiteralPath {}", quote(shell, cwd)));
                }
                for (name, value) in &self.env {
                    steps.push(format!("$env:{name} = {}", quote(shell, value)));
                }
                let mut run = format!("& {}", quote(shell, &self.program));
                for arg in &self.args {
                    run.push(' ');
                    run.push_str(&quote(shell, arg));
                }
                steps.push(run);
            }
        }
        // PowerShell 5 has no `&&`; `;` after a failed `Set-Location` would run the program
        // in the wrong folder, so a failure there stops the line.
        match shell {
            Shell::PowerShell => {
                let mut line = String::from("$ErrorActionPreference = 'Stop'; ");
                line.push_str(&steps.join("; "));
                line
            }
            Shell::Posix | Shell::Cmd => steps.join(" && "),
        }
    }

    /// The local `ssh` that runs this command on `machine`: `ssh -T -o BatchMode=yes …
    /// <target> <line>`, with no console window on Windows. Start it through
    /// [`crate::process::Spawn`].
    pub fn to_ssh(&self, machine: &Machine) -> std::process::Command {
        let mut command = crate::command(&machine.ssh);
        command.args(ssh_args(&machine.target, &self.line(machine.shell)));
        command
    }
}

/// The arguments of `ssh` that run `line` on `target`: no terminal, never a prompt, a short
/// wait for a machine that is away, and an end of the connection when the machine stops
/// answering.
pub fn ssh_args(target: &str, line: &str) -> Vec<OsString> {
    [
        "-T".to_string(),
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"),
        "-o".into(),
        "ServerAliveInterval=15".into(),
        "-o".into(),
        "ServerAliveCountMax=4".into(),
        // A target that starts with `-` is never taken for an option.
        "--".into(),
        target.into(),
        line.into(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// `arg` quoted for `shell`, so that it reaches the program as one argument, unchanged.
///
/// - POSIX: in single quotes, a `'` as `'\''`; a word of only safe characters stays bare.
/// - `cmd.exe`: quoted as the program's own command line splits it (`"…"`, a `"` as `\"`, the
///   backslashes before a quote doubled), then every character `cmd` would act on is
///   escaped with `^` — a quote included, so `cmd` never sees a quoted part and acts on
///   nothing between them. `%` escaped this way is not expanded.
/// - PowerShell: in single quotes, a `'` as `''`. Windows PowerShell 5 passes an argument
///   with a `"` in it to a program wrongly; PowerShell 7.3 and later pass it as it is.
pub fn quote(shell: Shell, arg: &str) -> String {
    match shell {
        Shell::Posix => {
            let safe = !arg.is_empty()
                && arg.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | '@' | ',' | '+')
                });
            if safe {
                arg.to_string()
            } else {
                format!("'{}'", arg.replace('\'', r"'\''"))
            }
        }
        Shell::Cmd => cmd_escape(&quote_argv(arg)),
        Shell::PowerShell => format!("'{}'", arg.replace('\'', "''")),
    }
}

/// `text` with each character `cmd.exe` gives a meaning escaped by `^`.
fn cmd_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if matches!(c, '(' | ')' | '%' | '!' | '^' | '"' | '<' | '>' | '&' | '|') {
            out.push('^');
        }
        out.push(c);
    }
    out
}

/// `arg` as a Windows program's command line splits it (`CommandLineToArgvW`).
fn quote_argv(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Why a command on another machine did not run or did not succeed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `ssh` could not reach the machine or log in there (it ended with 255): `ssh`'s own
    /// reason, such as `Permission denied (publickey,password).`
    Unreachable(String),
    /// The command ran there and failed.
    Failed {
        /// Its exit code.
        code: Option<i32>,
        /// The end of what it wrote to stderr.
        stderr: String,
    },
    /// The local `ssh` could not be started.
    Start(String),
    /// The Glint there runs another version (both sides must match): its version, as the helper
    /// printed it.
    VersionsDiffer(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unreachable(why) => write!(f, "{why}"),
            Error::Failed { code, stderr } => match (code, stderr.is_empty()) {
                (_, false) => write!(f, "{stderr}"),
                (Some(code), true) => write!(f, "It ended with code {code}."),
                (None, true) => write!(f, "It was stopped."),
            },
            Error::Start(why) => write!(f, "{why}"),
            Error::VersionsDiffer(theirs) => {
                write!(
                    f,
                    "The Glint there runs version {theirs}; both must be the same."
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// The exit code `ssh` ends with when it could not connect or log in.
pub const SSH_FAILED: i32 = 255;

/// Runs `command` on `machine` and waits for it, `input` (if any) on its stdin. A command
/// that ran and succeeded gives its output; one that ran and failed gives
/// [`Error::Failed`]; a machine `ssh` could not reach gives [`Error::Unreachable`] with
/// `ssh`'s reason. Blocking: never on the UI thread.
pub fn run(machine: &Machine, command: &Command, input: Option<&[u8]>) -> Result<Output, Error> {
    run_carrier(machine, machine.carry(command), input)
}

/// Runs the local carrier `carrier` of `machine` and waits for it, `input` (if any) on its
/// stdin; its output as [`run`] gives it.
fn run_carrier(
    machine: &Machine,
    mut carrier: std::process::Command,
    input: Option<&[u8]>,
) -> Result<Output, Error> {
    let output = match input {
        None => carrier.output_alone(),
        Some(input) => {
            use std::io::Write as _;
            carrier
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut child = carrier.spawn_alone().map_err(|error| {
                Error::Start(format!(
                    "Could not start {}: {error}",
                    machine.ssh.display()
                ))
            })?;
            // A command that ends without reading all of it closes its stdin early; what it
            // did is in its exit code. The input is written by a thread of its own: a large
            // one would fill the pipe while the program waits for its output to be read.
            let writer = child.stdin.take().map(|mut stdin| {
                let input = input.to_vec();
                std::thread::spawn(move || {
                    stdin.write_all(&input).ok();
                })
            });
            let output = child.wait_with_output();
            if let Some(writer) = writer {
                writer.join().ok();
            }
            output
        }
    }
    .map_err(|error| {
        Error::Start(format!(
            "Could not start {}: {error}",
            machine.ssh.display()
        ))
    })?;
    if matches!(machine.carrier, Carrier::Link { .. })
        && output.status.code() == Some(LINK_VERSIONS_DIFFER)
    {
        return Err(Error::VersionsDiffer(tail(&output.stderr)));
    }
    check(output)
}

/// `output` of an `ssh` as [`run`] gives it.
pub fn check(output: Output) -> Result<Output, Error> {
    if output.status.success() {
        return Ok(output);
    }
    let stderr = tail(&output.stderr);
    if output.status.code() == Some(SSH_FAILED) {
        let why = if stderr.is_empty() {
            "The machine could not be reached.".to_string()
        } else {
            stderr
        };
        return Err(Error::Unreachable(why));
    }
    Err(Error::Failed {
        code: output.status.code(),
        stderr,
    })
}

/// The last lines of what a program wrote, trimmed.
fn tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(2000);
    String::from_utf8_lossy(&bytes[start..]).trim().to_string()
}

/// Asks the machine `target` which system and shell it has: one line every shell prints
/// differently (`echo %OS% $PSHOME`), then `uname -s` where it is POSIX. Blocking: never on
/// the UI thread.
pub fn detect(ssh: &Path, target: &str) -> Result<(Platform, Shell), Error> {
    let probe = Machine {
        ssh: ssh.to_path_buf(),
        target: target.to_string(),
        platform: Platform::Linux,
        shell: Shell::Posix,
        carrier: Carrier::Ssh,
    };
    let mut ssh_probe = crate::command(ssh);
    ssh_probe.args(ssh_args(target, "echo %OS% $PSHOME"));
    let output = ssh_probe
        .output_alone()
        .map_err(|error| Error::Start(format!("Could not start {}: {error}", ssh.display())))?;
    let output = check(output)?;
    let said = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let shell = shell_from_probe(&said);
    if shell != Shell::Posix {
        return Ok((Platform::Windows, shell));
    }
    let uname = probe.run(&Command::new("uname").arg("-s"))?;
    Ok((
        platform_from_uname(&String::from_utf8_lossy(&uname.stdout)),
        Shell::Posix,
    ))
}

/// The shell that printed `said` for `echo %OS% $PSHOME`: `cmd` expands `%OS%` and leaves
/// `$PSHOME`, PowerShell does the opposite, POSIX expands neither (`$PSHOME` is empty there).
pub fn shell_from_probe(said: &str) -> Shell {
    let said = said.trim();
    if said.starts_with("Windows_NT") {
        Shell::Cmd
    } else if said.starts_with("%OS%") && said.len() > "%OS%".len() {
        Shell::PowerShell
    } else {
        Shell::Posix
    }
}

/// The system `uname -s` names: `Darwin` is macOS, Git Bash's `MINGW64_NT-…` and Cygwin's
/// are Windows, anything else is taken as Linux.
pub fn platform_from_uname(name: &str) -> Platform {
    let name = name.trim();
    if name == "Darwin" {
        Platform::Mac
    } else if name.starts_with("MINGW") || name.starts_with("MSYS") || name.starts_with("CYGWIN") {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

/// Writes a stand-in `ssh` into `dir` for tests and screenshots, and returns its path: it
/// runs the command line it is given with `/bin/sh` in `machine` (the folder that plays the
/// other machine, its "home folder"), as `sshd` on a POSIX machine does. It refuses to run
/// without `-T` and `BatchMode=yes`, as a target that asks for a password would hang; while
/// `machine` has a file `.unreachable`, it fails as `ssh` does for a machine that is away
/// ([`SSH_FAILED`]). Each line it runs is added to `machine`'s `.ssh-log`. Unix only: on
/// Windows it is an error.
pub fn stand_in_ssh(dir: &Path, machine: &Path) -> std::io::Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::create_dir_all(dir)?;
        std::fs::create_dir_all(machine)?;
        let root = machine.display().to_string().replace('\'', r"'\''");
        let script = format!(
            "#!/bin/sh\n\
             ROOT='{root}'\n\
             batch=; notty=\n\
             for a in \"$@\"; do case \"$a\" in BatchMode=yes) batch=1 ;; -T) notty=1 ;; esac; done\n\
             if [ -z \"$batch\" ] || [ -z \"$notty\" ]; then echo 'stand-in ssh: -T and BatchMode=yes are required' >&2; exit 255; fi\n\
             while [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n\
             shift; target=$1; shift\n\
             if [ -e \"$ROOT/.unreachable\" ]; then echo \"ssh: connect to host $target port 22: Connection refused\" >&2; exit 255; fi\n\
             printf '%s\\n' \"$1\" >> \"$ROOT/.ssh-log\"\n\
             cd \"$ROOT\" && exec /bin/sh -c \"$1\"\n"
        );
        let path = dir.join("ssh");
        let staged = dir.join("ssh.new");
        std::fs::write(&staged, script)?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&staged, &path)?;
        Ok(path)
    }
    #[cfg(not(unix))]
    {
        let _unused = (dir, machine);
        Err(std::io::Error::other("the stand-in ssh needs a Unix shell"))
    }
}

/// The lines the stand-in `ssh` of [`stand_in_ssh`] ran on `machine`, oldest first.
pub fn stand_in_log(machine: &Path) -> Vec<String> {
    std::fs::read_to_string(machine.join(".ssh-log"))
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments a test program is given, each on a line of its own, as `printf` prints
    /// them: what reached it.
    #[cfg(unix)]
    fn through_sh(line: &str) -> String {
        let output = crate::command("/bin/sh")
            .args(["-c", line])
            .output_alone()
            .expect("run sh");
        assert!(
            output.status.success(),
            "sh failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn quoting_per_platform() {
        let path = r#"C:\Users\Tim O'Neil\my "work"\glint"#;
        let tricky = r#"it's 100% "done" & (ok) | <x> ^ !y $HOME `id`"#;

        // POSIX: what sh hands the program is what was quoted.
        let posix = Command::new("printf")
            .args(["%s\n", path, tricky, "", "plain"])
            .line(Shell::Posix);
        #[cfg(unix)]
        assert_eq!(through_sh(&posix), format!("{path}\n{tricky}\n\nplain\n"));
        assert!(posix.starts_with("exec printf '%s\n' "), "{posix}");

        // A folder and a variable on POSIX.
        let folder = Command::new("pwd")
            .current_dir("my work/it's")
            .env("CLAUDE_CONFIG_DIR", "/p/a b")
            .line(Shell::Posix);
        assert_eq!(
            folder,
            r"cd 'my work/it'\''s' && exec env CLAUDE_CONFIG_DIR='/p/a b' pwd"
        );

        // cmd.exe: quoted for the program's command line, then every metacharacter escaped
        // with `^`, quotes included, so cmd treats none of them.
        assert_eq!(quote(Shell::Cmd, "plain"), "plain");
        assert_eq!(quote(Shell::Cmd, "a b"), r#"^"a b^""#);
        assert_eq!(quote(Shell::Cmd, r#"say "hi""#), r#"^"say \^"hi\^"^""#);
        assert_eq!(quote(Shell::Cmd, r"C:\a b\"), r#"^"C:\a b\\^""#);
        assert_eq!(quote(Shell::Cmd, "100%&x"), "100^%^&x");
        assert_eq!(quote(Shell::Cmd, "%PATH%"), "^%PATH^%");
        let cmd = Command::new(r"C:\Program Files\claude.exe")
            .arg(path)
            .current_dir(r"D:\glint work\glint")
            .env("CLAUDE_CONFIG_DIR", r"D:\glint work\.glint-profiles\work")
            .line(Shell::Cmd);
        assert_eq!(
            cmd,
            concat!(
                r#"cd /d ^"D:\glint work\glint^" && "#,
                r#"set ^"CLAUDE_CONFIG_DIR=D:\glint work\.glint-profiles\work^" && "#,
                r#"^"C:\Program Files\claude.exe^" "#,
                r#"^"C:\Users\Tim O'Neil\my \^"work\^"\glint^""#
            )
        );
        // A value with no space is quoted too, so no space before `&&` joins it.
        let flag = Command::new("claude")
            .env("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true")
            .env("CLAUDE_CONFIG_DIR", r"D:\w\")
            .line(Shell::Cmd);
        assert_eq!(
            flag,
            concat!(
                r#"set ^"CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true^" && "#,
                r#"set ^"CLAUDE_CONFIG_DIR=D:\w\^" && claude"#
            )
        );
        // The program's own split of the unescaped argument gives the argument back.
        assert_eq!(split_argv(&quote_argv(path)), vec![path.to_string()]);
        assert_eq!(split_argv(&quote_argv(tricky)), vec![tricky.to_string()]);
        assert_eq!(split_argv(&quote_argv(r"a\\")), vec![r"a\\".to_string()]);

        // PowerShell: single quotes, a quote doubled; a failed Set-Location stops the line.
        assert_eq!(quote(Shell::PowerShell, "it's"), "'it''s'");
        let ps = Command::new("claude")
            .arg(path)
            .current_dir(r"D:\glint work")
            .env("CODEX_HOME", r"D:\p")
            .line(Shell::PowerShell);
        assert_eq!(
            ps,
            concat!(
                "$ErrorActionPreference = 'Stop'; ",
                r"Set-Location -LiteralPath 'D:\glint work'; ",
                r"$env:CODEX_HOME = 'D:\p'; ",
                r#"& 'claude' 'C:\Users\Tim O''Neil\my "work"\glint'"#
            )
        );

        // Paths use the machine's separators.
        assert_eq!(
            join(
                Platform::Windows,
                "D:/glint-work",
                &["glint", "tasks/065-x"]
            ),
            r"D:\glint-work\glint\tasks\065-x"
        );
        assert_eq!(
            join(Platform::Linux, "/home/t/work/", &["glint"]),
            "/home/t/work/glint"
        );
        assert_eq!(join(Platform::Mac, "~/work", &["glint"]), "work/glint");
        assert_eq!(join(Platform::Linux, "~", &[]), ".");
    }

    /// `CommandLineToArgvW`'s rules, for the test above.
    fn split_argv(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        let mut started = false;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' {
                let mut n = 0;
                while i < chars.len() && chars[i] == '\\' {
                    n += 1;
                    i += 1;
                }
                if i < chars.len() && chars[i] == '"' {
                    current.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        current.push('"');
                        i += 1;
                    }
                } else {
                    current.extend(std::iter::repeat_n('\\', n));
                }
                started = true;
                continue;
            }
            match c {
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                ' ' | '\t' if !quoted => {
                    if started {
                        out.push(std::mem::take(&mut current));
                        started = false;
                    }
                }
                _ => {
                    current.push(c);
                    started = true;
                }
            }
            i += 1;
        }
        if started {
            out.push(current);
        }
        out
    }

    #[test]
    fn no_prompts() {
        let args: Vec<String> = ssh_args("pc", "echo hi")
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "-T");
        assert!(
            args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]),
            "{args:?}"
        );
        assert_eq!(&args[args.len() - 3..], ["--", "pc", "echo hi"]);

        // A target that asks for a password: with BatchMode `ssh` ends with 255 and its
        // reason; the stand-in waits for an answer forever without it.
        #[cfg(unix)]
        {
            let dir = crate::temp::run_dir("glint-remote-no-prompts");
            std::fs::create_dir_all(&dir).expect("temp dir");
            let ssh = dir.join("ssh");
            std::fs::write(
                &ssh,
                "#!/bin/sh\n\
                 for a in \"$@\"; do [ \"$a\" = BatchMode=yes ] && batch=1; done\n\
                 if [ -z \"$batch\" ]; then echo 'Password:' >&2; read answer; fi\n\
                 echo 'anna@pc: Permission denied (publickey,password).' >&2\n\
                 exit 255\n",
            )
            .expect("write the stand-in");
            make_runnable(&ssh);
            let machine = Machine {
                ssh,
                target: "anna@pc".into(),
                platform: Platform::Linux,
                shell: Shell::Posix,
                carrier: Carrier::Ssh,
            };
            let error = machine
                .run(&Command::new("true"))
                .expect_err("a password prompt fails");
            assert_eq!(
                error,
                Error::Unreachable("anna@pc: Permission denied (publickey,password).".into())
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[cfg(unix)]
    fn make_runnable(path: &Path) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make it runnable");
    }

    /// The stand-in runs a line in its machine's folder and asks its system as a POSIX
    /// machine answers.
    #[cfg(unix)]
    #[test]
    fn the_stand_in_is_a_posix_machine() {
        let dir = crate::temp::run_dir("glint-remote-stand-in");
        let machine_dir = dir.join("machine");
        let ssh = stand_in_ssh(&dir, &machine_dir).expect("the stand-in");
        let (platform, shell) = detect(&ssh, "pc").expect("detect");
        assert_eq!(shell, Shell::Posix);
        assert_eq!(
            platform,
            platform_from_uname(if cfg!(target_os = "macos") {
                "Darwin"
            } else {
                "Linux"
            })
        );
        let machine = Machine {
            ssh,
            target: "pc".into(),
            platform,
            shell,
            carrier: Carrier::Ssh,
        };
        let out = machine
            .run_with_input(&Command::new("cat"), b"over ssh")
            .expect("cat");
        assert_eq!(out.stdout, b"over ssh");
        // Files there: written, read, listed, removed.
        machine
            .write_file("work/tasks/065-x/task.md", b"stage: plan\n")
            .expect("write");
        assert_eq!(
            machine.read_file("work/tasks/065-x/task.md").expect("read"),
            Some(b"stage: plan\n".to_vec())
        );
        assert_eq!(machine.read_file("work/none.md").expect("read"), None);
        assert_eq!(
            machine.list_files("work/tasks").expect("list"),
            ["065-x/task.md"]
        );
        assert!(machine.is_dir("work/tasks").expect("is dir"));
        machine.remove_dir("work/tasks").expect("remove");
        assert!(!machine.is_dir("work/tasks").expect("is dir"));
        std::fs::write(machine_dir.join(".unreachable"), "").expect("away");
        assert!(
            matches!(machine.run(&Command::new("true")), Err(Error::Unreachable(why)) if why.contains("Connection refused"))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A note is read back as it was said, and nothing an agent writes is taken for one.
    #[test]
    fn a_link_note_goes_both_ways() {
        let notes = [
            LinkNote::On,
            LinkNote::Away,
            LinkNote::At(0),
            LinkNote::At(u64::MAX),
            LinkNote::Took(7),
            LinkNote::Gone,
        ];
        for note in notes {
            assert_eq!(LinkNote::parse(&note.to_string()), Some(note), "{note}");
        }
        for line in [
            "",
            "glint-link on",
            "{\"type\":\"system\"}",
            "\u{1e}glint-link at many",
            "\u{1e}glint-link stood 7",
        ] {
            assert_eq!(LinkNote::parse(line), None, "{line}");
        }
    }

    #[test]
    fn base64_both_ways() {
        for text in [
            "",
            "f",
            "fo",
            "foo",
            "foob",
            "fooba",
            "foobar",
            "задача ✓\r\n",
        ] {
            let encoded = base64_encode(text.as_bytes());
            assert_eq!(
                base64_decode(encoded.as_bytes()).as_deref(),
                Some(text.as_bytes())
            );
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(
            base64_decode(b"Zm9v\r\nYmFy\r\n").as_deref(),
            Some(&b"foobar"[..])
        );
    }

    #[test]
    fn the_shell_and_system_are_told_apart() {
        assert_eq!(shell_from_probe("Windows_NT $PSHOME"), Shell::Cmd);
        assert_eq!(
            shell_from_probe(r"%OS% C:\Windows\System32\WindowsPowerShell\v1.0"),
            Shell::PowerShell
        );
        assert_eq!(shell_from_probe("%OS%"), Shell::Posix);
        assert_eq!(platform_from_uname("Darwin\n"), Platform::Mac);
        assert_eq!(platform_from_uname("Linux"), Platform::Linux);
        assert_eq!(
            platform_from_uname("MINGW64_NT-10.0-26100"),
            Platform::Windows
        );
        for shell in [Shell::Posix, Shell::Cmd, Shell::PowerShell] {
            assert_eq!(Shell::parse(shell.as_str()), Some(shell));
        }
    }
}
