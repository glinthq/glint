//! Starting a program when the person signs in, through each system's own login items ("Keep
//! running after Glint is closed" starts `glint --host` with no window).
//!
//! None of them needs administrator rights: a LaunchAgent in the person's own
//! `~/Library/LaunchAgents` on macOS, a value under `HKCU\…\Run` on Windows, an XDG
//! autostart file on Linux. What is written where is a value ([`login_item`]); only
//! [`install`] and [`remove`] touch the system.

use std::io;
use std::path::{Path, PathBuf};

use crate::Platform;
use crate::process::Spawn as _;

/// The name the login item goes by.
pub const NAME: &str = "Glint Host";

/// The macOS label of the LaunchAgent.
pub const LABEL: &str = "dev.tryglint.glint.host";

/// The key of Windows' per-user programs started at sign-in.
pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// What starts a program at sign-in on one system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginItem {
    /// A file the system reads at sign-in (macOS, Linux).
    File {
        /// Where it goes.
        path: PathBuf,
        /// What it says.
        contents: String,
    },
    /// A value of the registry (Windows).
    Registry {
        /// Its key.
        key: &'static str,
        /// Its name.
        name: &'static str,
        /// The command line it holds.
        value: String,
    },
}

/// `text` with XML's special characters escaped.
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The login item that starts `program` with `args` on `platform`, for a person whose home
/// folder is `home` and whose XDG configuration folder is `config_home` (Linux: none means
/// `~/.config`).
pub fn login_item(
    platform: Platform,
    home: &Path,
    config_home: Option<&Path>,
    program: &Path,
    args: &[&str],
) -> LoginItem {
    let program_text = program.display().to_string();
    match platform {
        Platform::Mac => {
            let mut arguments = format!("        <string>{}</string>\n", xml(&program_text));
            for arg in args {
                arguments.push_str(&format!("        <string>{}</string>\n", xml(arg)));
            }
            LoginItem::File {
                path: home
                    .join("Library")
                    .join("LaunchAgents")
                    .join(format!("{LABEL}.plist")),
                contents: format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                     <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                     <plist version=\"1.0\">\n\
                     <dict>\n    \
                     <key>Label</key>\n    \
                     <string>{LABEL}</string>\n    \
                     <key>ProgramArguments</key>\n    \
                     <array>\n{arguments}    </array>\n    \
                     <key>RunAtLoad</key>\n    \
                     <true/>\n    \
                     <key>ProcessType</key>\n    \
                     <string>Background</string>\n\
                     </dict>\n\
                     </plist>\n"
                ),
            }
        }
        Platform::Windows => {
            let mut value = format!("\"{program_text}\"");
            for arg in args {
                value.push(' ');
                value.push_str(arg);
            }
            LoginItem::Registry {
                key: RUN_KEY,
                name: NAME,
                value,
            }
        }
        Platform::Linux => {
            let folder = config_home
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.join(".config"));
            // The Exec key quotes an argument with spaces in double quotes, and a `"`, `` ` ``,
            // `$` or `\` inside it with a backslash.
            let quote = |word: &str| {
                if word.contains(|c: char| c.is_whitespace() || "\"`$\\".contains(c)) {
                    let mut quoted = String::from("\"");
                    for c in word.chars() {
                        if "\"`$\\".contains(c) {
                            quoted.push('\\');
                        }
                        quoted.push(c);
                    }
                    quoted.push('"');
                    quoted
                } else {
                    word.to_string()
                }
            };
            let mut exec = quote(&program_text);
            for arg in args {
                exec.push(' ');
                exec.push_str(&quote(arg));
            }
            LoginItem::File {
                path: folder.join("autostart").join("glint-host.desktop"),
                contents: format!(
                    "[Desktop Entry]\n\
                     Type=Application\n\
                     Name={NAME}\n\
                     Exec={exec}\n\
                     NoDisplay=true\n\
                     X-GNOME-Autostart-enabled=true\n"
                ),
            }
        }
    }
}

/// The login item of this machine for `program` with `args`.
pub fn this_machine(program: &Path, args: &[&str]) -> LoginItem {
    let home = std::env::var_os(if crate::Platform::native() == crate::Platform::Windows {
        "USERPROFILE"
    } else {
        "HOME"
    })
    .map(PathBuf::from)
    .unwrap_or_default();
    let config_home = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    login_item(
        Platform::native(),
        &home,
        config_home.as_deref(),
        program,
        args,
    )
}

/// Writes `item`, so that the program starts at the next sign-in. Blocking.
pub fn install(item: &LoginItem) -> io::Result<()> {
    match item {
        LoginItem::File { path, contents } => {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(path, contents)
        }
        LoginItem::Registry { key, name, value } => {
            let status = crate::command("reg")
                .args(["add", key, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status_alone()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!("reg add ended with {status}")))
            }
        }
    }
}

/// Removes `item`; one not there is no error. Blocking.
pub fn remove(item: &LoginItem) -> io::Result<()> {
    match item {
        LoginItem::File { path, .. } => match std::fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
        LoginItem::Registry { key, name, .. } => {
            // `reg delete` fails for a value that is not there, which is what was asked.
            crate::command("reg")
                .args(["delete", key, "/v", name, "/f"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status_alone()
                .map(|_| ())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_platform() {
        let mac = login_item(
            Platform::Mac,
            Path::new("/Users/anna"),
            None,
            Path::new("/Applications/Glint.app/Contents/MacOS/glint"),
            &["--host"],
        );
        let LoginItem::File { path, contents } = &mac else {
            panic!("a LaunchAgent is a file: {mac:?}");
        };
        assert_eq!(
            path,
            &Path::new("/Users/anna")
                .join("Library")
                .join("LaunchAgents")
                .join("dev.tryglint.glint.host.plist")
        );
        assert!(contents.contains("<string>dev.tryglint.glint.host</string>"));
        assert!(contents.contains(
            "<string>/Applications/Glint.app/Contents/MacOS/glint</string>\n        <string>--host</string>"
        ));
        assert!(contents.contains("<key>RunAtLoad</key>\n    <true/>"));

        let windows = login_item(
            Platform::Windows,
            Path::new(r"C:\Users\Anna"),
            None,
            Path::new(r"C:\Program Files\Glint\glint.exe"),
            &["--host"],
        );
        assert_eq!(
            windows,
            LoginItem::Registry {
                key: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                name: "Glint Host",
                value: r#""C:\Program Files\Glint\glint.exe" --host"#.into(),
            }
        );

        let linux = login_item(
            Platform::Linux,
            Path::new("/home/anna"),
            None,
            Path::new("/opt/glint app/glint"),
            &["--host"],
        );
        let LoginItem::File { path, contents } = &linux else {
            panic!("an autostart entry is a file: {linux:?}");
        };
        assert_eq!(
            path,
            &Path::new("/home/anna")
                .join(".config")
                .join("autostart")
                .join("glint-host.desktop")
        );
        assert!(contents.contains("Exec=\"/opt/glint app/glint\" --host\n"));
        assert!(contents.starts_with("[Desktop Entry]\nType=Application\n"));
        let elsewhere = login_item(
            Platform::Linux,
            Path::new("/home/anna"),
            Some(Path::new("/home/anna/cfg")),
            Path::new("/opt/glint"),
            &["--host"],
        );
        assert!(
            matches!(&elsewhere, LoginItem::File { path, .. } if path.starts_with("/home/anna/cfg/autostart"))
        );
    }

    #[test]
    fn a_file_item_is_written_and_removed() {
        let dir = crate::temp::run_dir("login-item");
        let item = login_item(
            Platform::Linux,
            &dir,
            None,
            Path::new("/opt/glint"),
            &["--host"],
        );
        install(&item).expect("written");
        let LoginItem::File { path, contents } = &item else {
            panic!("a file");
        };
        assert_eq!(&std::fs::read_to_string(path).expect("there"), contents);
        remove(&item).expect("removed");
        assert!(!path.exists());
        remove(&item).expect("a missing item is no error");
        std::fs::remove_dir_all(&dir).ok();
    }
}
