//! Holding the computer's idle sleep back while an agent works.
//!
//! Each system does it its own way, and none of them as a setting Glint could change: macOS
//! and Linux hold sleep back for as long as a program runs (`caffeinate`, `systemd-inhibit`),
//! and Windows for as long as a thread of Glint's own asks it to
//! (`SetThreadExecutionState`). [`holder`] says which, as a value, so every system's answer
//! is tested on any machine; the app starts the program, or makes the call, and ends it.
//!
//! ```
//! use glint_platform::Platform;
//! use glint_platform::awake::{Holder, holder};
//! let Holder::Program { program, args } = holder(Platform::Mac, 42) else {
//!     unreachable!()
//! };
//! assert_eq!(program, "caffeinate");
//! assert_eq!(args, ["-i", "-w", "42"]);
//! assert_eq!(holder(Platform::Windows, 42), Holder::ExecutionState);
//! ```

use crate::Platform;

/// How a system holds idle sleep back for Glint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    /// A program that holds it for as long as it runs: started to hold, ended to let go. It
    /// also ends by itself when Glint does, so a Glint that crashed holds nothing.
    Program {
        /// The program, found on `PATH`.
        program: &'static str,
        /// Its arguments.
        args: Vec<String>,
    },
    /// Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` on a thread
    /// Glint keeps for it, and `ES_CONTINUOUS` alone to let go. Windows has no program that
    /// holds sleep back for another process.
    ExecutionState,
}

/// How `platform` holds idle sleep back for the Glint whose process id is `glint_pid`. Only
/// idle sleep: the display may still turn off and the screen lock, and sleep the person asks
/// for (closing the lid, the Sleep menu item, a low battery) is never held back.
pub fn holder(platform: Platform, glint_pid: u32) -> Holder {
    let pid = glint_pid.to_string();
    match platform {
        // `-i`: idle sleep only; `-w`: until that process ends.
        Platform::Mac => Holder::Program {
            program: "caffeinate",
            args: vec!["-i".into(), "-w".into(), pid],
        },
        // logind's idle action and GNOME respect a `sleep` lock; `tail --pid` ends with
        // Glint, and the lock with it.
        Platform::Linux => Holder::Program {
            program: "systemd-inhibit",
            args: vec![
                "--what=sleep".into(),
                "--who=Glint".into(),
                "--why=An agent is working".into(),
                "--mode=block".into(),
                "tail".into(),
                format!("--pid={pid}"),
                "-f".into(),
                "/dev/null".into(),
            ],
        },
        Platform::Windows => Holder::ExecutionState,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Glint that crashed lets go of nothing itself, so the program that holds sleep back is told
    /// whose end to wait for. It holds sleep alone: told nothing, systemd's would hold back a
    /// shutdown too.
    #[test]
    fn a_hold_ends_with_its_glint() {
        for (platform, holds, told) in [
            (Platform::Mac, "caffeinate", &["-w", "4242"][..]),
            (Platform::Linux, "systemd-inhibit", &["tail", "--pid=4242"]),
            (Platform::Linux, "systemd-inhibit", &["--what=sleep"]),
        ] {
            let Holder::Program { program, args } = holder(platform, 4242) else {
                panic!("{platform} holds with a program");
            };
            assert_eq!(program, holds);
            let mut runs = args.windows(told.len());
            assert!(runs.any(|run| run == told), "{platform}: {args:?}");
        }
    }
}
