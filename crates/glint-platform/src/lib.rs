//! # glint-platform
//!
//! What differs between macOS, Windows and Linux, as values.
//!
//! Glint branches on a [`Platform`] value wherever an operating system's *conventions*
//! differ: the default keymap, how a key is written, the window's buttons, the name of
//! the file manager, where an installed copy lives. `cfg` is kept for the places that
//! call an operating system's own API. A value can be passed in, so the Windows and
//! Linux behaviour is tested (and drawn, in headless screenshots) on any machine.
//!
//! ```
//! use glint_platform::Platform;
//! let here = Platform::native();
//! assert_eq!(Platform::Mac.primary_modifier(), "cmd");
//! assert_eq!(Platform::Windows.primary_modifier(), "ctrl");
//! assert_eq!(Platform::Linux.reveal_label(), "Open Containing Folder");
//! # let _ = here;
//! ```
//!
//! [`process`] finds and starts programs the way each system expects: `PATHEXT` on
//! Windows (`claude` is `claude.exe` or `claude.cmd` there), no console window
//! flashing up beside a windowed app, and one at a time, so that a program started
//! on macOS takes no other program's pipes along ([`process::Spawn`]).
//!
//! [`timing`] says how long a test waits for an event before it calls it a hang
//! ([`timing::HANG_GUARD`]).
//!
//! [`temp`] names temporary folders a test can trust to be its own: never one an
//! earlier process with the same id left behind.
//!
//! [`seeds`] runs random tests once per seed and prints the seed that replays a failure, for the
//! crates whose random tests do not run on GPUI's scheduler.
//!
//! [`remote`] runs a program on another machine over SSH, quoted for that machine's shell.
//!
//! [`awake`] says how each system holds idle sleep back while an agent works.
//!
//! [`load`] says how busy this machine is and how long since someone touched it.
//!
//! [`crash`] writes a report when Glint panics, for the next start to offer.
//!
//! [`error`] shares a system's error between the copies of an error type.
//!
//! [`num`] turns a number into a type that may not hold it, without wrapping.
//!
//! The crate has no dependencies, and no UI: every other Glint crate may use it.

#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod awake;
pub mod crash;
pub mod date;
pub mod error;
pub mod load;
pub mod login_item;
pub mod num;
pub mod process;
pub mod remote;
pub mod seeds;
pub mod temp;
pub mod timing;

pub use process::{command, find_executable, is_executable};

/// An operating system Glint runs on, as far as its conventions go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Platform {
    /// macOS: ⌘ shortcuts, a menu bar owned by the system, traffic lights.
    Mac,
    /// Windows: Ctrl shortcuts, window buttons on the right, File Explorer.
    Windows,
    /// Linux (and the other Unix desktops): Ctrl shortcuts, XDG folders.
    Linux,
}

impl Platform {
    /// Every platform, for tests that go through all of them.
    pub const ALL: [Platform; 3] = [Platform::Mac, Platform::Windows, Platform::Linux];

    /// The platform this build runs on.
    pub const fn native() -> Self {
        if cfg!(target_os = "macos") {
            Platform::Mac
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }

    /// Whether this is macOS.
    pub const fn is_mac(self) -> bool {
        matches!(self, Platform::Mac)
    }

    /// Whether this is Windows.
    pub const fn is_windows(self) -> bool {
        matches!(self, Platform::Windows)
    }

    /// Whether this is Linux.
    pub const fn is_linux(self) -> bool {
        matches!(self, Platform::Linux)
    }

    /// The system's name: `macOS`, `Windows`, `Linux`.
    pub const fn name(self) -> &'static str {
        match self {
            Platform::Mac => "macOS",
            Platform::Windows => "Windows",
            Platform::Linux => "Linux",
        }
    }

    /// The modifier of the everyday shortcuts (save, copy, find), in keymap spelling:
    /// `cmd` on macOS, `ctrl` elsewhere.
    pub const fn primary_modifier(self) -> &'static str {
        match self {
            Platform::Mac => "cmd",
            Platform::Windows | Platform::Linux => "ctrl",
        }
    }

    /// What the machine is called in a sentence: "installed on this Mac".
    pub const fn this_computer(self) -> &'static str {
        match self {
            Platform::Mac => "this Mac",
            Platform::Windows => "this PC",
            Platform::Linux => "this computer",
        }
    }

    /// The system's file manager.
    pub const fn file_manager(self) -> &'static str {
        match self {
            Platform::Mac => "Finder",
            Platform::Windows => "File Explorer",
            Platform::Linux => "the file manager",
        }
    }

    /// The command that shows a file in the file manager, as VS Code names it on
    /// each system.
    pub const fn reveal_label(self) -> &'static str {
        match self {
            Platform::Mac => "Reveal in Finder",
            Platform::Windows => "Reveal in File Explorer",
            Platform::Linux => "Open Containing Folder",
        }
    }

    /// Where deleted files wait: the Trash, or the Recycle Bin.
    pub const fn trash(self) -> &'static str {
        match self {
            Platform::Mac | Platform::Linux => "Trash",
            Platform::Windows => "Recycle Bin",
        }
    }

    /// The command that moves a file there.
    pub const fn move_to_trash_label(self) -> &'static str {
        match self {
            Platform::Mac | Platform::Linux => "Move to Trash",
            Platform::Windows => "Move to Recycle Bin",
        }
    }

    /// The command that ends the application: "Quit" (macOS, Linux) or "Exit".
    pub const fn quit_label(self) -> &'static str {
        match self {
            Platform::Mac => "Quit Glint",
            Platform::Windows => "Exit",
            Platform::Linux => "Quit",
        }
    }

    /// The system's settings application, for messages that send the person there.
    pub const fn system_settings(self) -> &'static str {
        match self {
            Platform::Mac => "System Settings",
            Platform::Windows => "Settings",
            Platform::Linux => "the system settings",
        }
    }

    /// The suffix of this platform's settings keys, as VS Code spells it:
    /// `terminal.integrated.profiles.osx`, `.windows`, `.linux`.
    pub const fn settings_suffix(self) -> &'static str {
        match self {
            Platform::Mac => "osx",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    }

    /// One of two values: `mac` on macOS, `pc` on Windows and Linux. For the keys and
    /// labels that differ only between ⌘ and Ctrl conventions.
    pub const fn pick<T: Copy>(self, mac: T, pc: T) -> T {
        match self {
            Platform::Mac => mac,
            Platform::Windows | Platform::Linux => pc,
        }
    }

    /// One of three values, where Windows and Linux differ as well.
    pub const fn pick3<T: Copy>(self, mac: T, windows: T, linux: T) -> T {
        match self {
            Platform::Mac => mac,
            Platform::Windows => windows,
            Platform::Linux => linux,
        }
    }

    /// The separator between folders in a path shown to the person.
    pub const fn path_separator(self) -> char {
        match self {
            Platform::Windows => '\\',
            Platform::Mac | Platform::Linux => '/',
        }
    }

    /// The program that runs one command line of a project's own (a worktree's setup commands),
    /// with the arguments that come before the line: `/bin/sh -c` on macOS and Linux,
    /// `cmd.exe /d /s /c` on Windows, as Grok Build runs its `.cursor/worktrees.json`. `/d` skips
    /// cmd's AutoRun commands, `/s` keeps the line's quotes as they are written.
    pub const fn command_shell(self) -> CommandShell {
        match self {
            Platform::Mac | Platform::Linux => CommandShell {
                program: "/bin/sh",
                args: &["-c"],
            },
            Platform::Windows => CommandShell {
                program: "cmd.exe",
                args: &["/d", "/s", "/c"],
            },
        }
    }

    /// The exit codes with which [`Platform::command_shell`] says that it could not run the
    /// command: `sh` ends with 127 when it does not find it and with 126 when it may not start it.
    /// `None` on Windows, where `cmd.exe` ends with 1, as a command that ran and failed does, so
    /// the command has to be looked up before it runs.
    pub const fn command_not_found(self) -> Option<&'static [i32]> {
        match self {
            Platform::Mac | Platform::Linux => Some(&[126, 127]),
            Platform::Windows => None,
        }
    }

    /// How a folder is linked into another place (a worktree's shared folders): a symbolic link on
    /// macOS and Linux, a junction on Windows, which needs neither an administrator nor Developer
    /// Mode.
    pub const fn folder_link(self) -> FolderLink {
        match self {
            Platform::Mac | Platform::Linux => FolderLink::Symlink,
            Platform::Windows => FolderLink::Junction,
        }
    }
}

/// The program that runs one command line ([`Platform::command_shell`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandShell {
    /// The shell (`/bin/sh`, `cmd.exe`).
    pub program: &'static str,
    /// Its arguments before the command line (`-c`).
    pub args: &'static [&'static str],
}

/// How a folder is linked into another place ([`Platform::folder_link`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderLink {
    /// A symbolic link.
    Symlink,
    /// An NTFS junction.
    Junction,
}

/// Links the folder `target` at `link`, as [`Platform::folder_link`] says for this system.
/// `link` must not exist; its parent must. Removing the link later leaves `target` as it is.
pub fn link_folder(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    match Platform::native().folder_link() {
        FolderLink::Symlink => {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(target, link)
            }
            #[cfg(not(unix))]
            {
                let _ = (target, link);
                Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
            }
        }
        FolderLink::Junction => {
            use process::Spawn as _;
            // `mklink /J` is cmd's own: there is no program of that name.
            let output = command("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output_alone()?;
            if output.status.success() {
                Ok(())
            } else {
                let words = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                Err(std::io::Error::other(if words.is_empty() {
                    "mklink /J failed".to_owned()
                } else {
                    words
                }))
            }
        }
    }
}

/// Removes a link [`link_folder`] made, never what it points to: a symbolic link is
/// removed as a file on macOS and Linux, a junction as an empty folder on Windows.
pub fn unlink_folder(link: &std::path::Path) -> std::io::Result<()> {
    match Platform::native().folder_link() {
        FolderLink::Symlink => std::fs::remove_file(link),
        // `remove_dir` takes a junction away without entering it.
        FolderLink::Junction => std::fs::remove_dir(link),
    }
}

/// Whether `path` is a link [`link_folder`] made (not followed): a symbolic link, or on
/// Windows a junction too.
pub fn is_folder_link(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        /// `FILE_ATTRIBUTE_REPARSE_POINT`: a junction is one.
        const REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project's own command line runs as it is written, its quotes kept.
    #[test]
    fn a_command_line_runs_in_this_systems_shell() {
        use process::Spawn as _;
        let shell = Platform::native().command_shell();
        let mut command = command(shell.program);
        command.args(shell.args);
        // `cmd.exe` reads its command line itself, and prints an `echo` with its quotes.
        #[cfg(windows)]
        let first = {
            use std::os::windows::process::CommandExt as _;
            command.raw_arg(r#""echo "a  b"&& echo done""#);
            r#""a  b""#
        };
        #[cfg(not(windows))]
        let first = {
            command.arg(r#"echo "a  b"&& echo done"#);
            "a  b"
        };
        let output = command.output_alone().expect("the shell runs");
        let printed = String::from_utf8_lossy(&output.stdout);
        assert_eq!(printed.lines().collect::<Vec<_>>(), [first, "done"]);
    }

    #[test]
    fn folder_link_per_system() {
        assert_eq!(Platform::Mac.folder_link(), FolderLink::Symlink);
        assert_eq!(Platform::Linux.folder_link(), FolderLink::Symlink);
        assert_eq!(Platform::Windows.folder_link(), FolderLink::Junction);
        // This system's link points at the folder and goes without it.
        let dir = crate::temp::run_dir("folder-link");
        let target = dir.join("cache");
        std::fs::create_dir_all(&target).expect("folder");
        std::fs::write(target.join("kept.txt"), "kept").expect("file");
        let link = dir.join("link");
        link_folder(&target, &link).expect("link");
        assert!(is_folder_link(&link));
        assert!(!is_folder_link(&target));
        assert_eq!(
            std::fs::read_to_string(link.join("kept.txt")).expect("through the link"),
            "kept"
        );
        unlink_folder(&link).expect("unlink");
        std::fs::symlink_metadata(&link).unwrap_err();
        assert_eq!(
            std::fs::read_to_string(target.join("kept.txt")).expect("still there"),
            "kept"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
