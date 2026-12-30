//! How busy this machine is, and how long since someone touched it.
//!
//! A host reports both to the Glints paired with it, so that Auto sends a new task to a PC
//! that has room, and, when its owner asks, only to one nobody is using. Each system says
//! it in its own way:
//!
//! - **CPU** over the last minute: the one-minute load average over the number of cores on
//!   macOS and Linux; on Windows the share of busy time `GetSystemTimes` gives between a
//!   sample of a minute ago and now ([`Sampler`] keeps the samples).
//! - **Memory** in use: `MemTotal` less `MemAvailable` on Linux, free, inactive and
//!   purgeable pages subtracted on macOS (`vm_stat`), `dwMemoryLoad` on Windows.
//! - **Idle**: `CGEventSourceSecondsSinceLastEventType` on macOS, `GetLastInputInfo` on
//!   Windows, the session's idle hint from logind on Linux; unknown elsewhere.
//!
//! The parts that read text (`/proc`, `vm_stat`, `loginctl`) are plain functions over that
//! text, so each system's numbers are tested on any machine.

use crate::num::saturate;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::Platform;

/// How busy a machine is, each 0–100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Load {
    /// CPU in use over the last minute.
    pub cpu: u8,
    /// Memory in use.
    pub memory: u8,
}

/// How far back the CPU is averaged.
pub const WINDOW: Duration = Duration::from_secs(60);

/// Reads this machine's load, keeping what a system needs between two readings.
#[derive(Debug, Default)]
pub struct Sampler {
    /// Windows: (when, busy, total) ticks of each reading within [`WINDOW`].
    samples: VecDeque<(Instant, u64, u64)>,
}

impl Sampler {
    /// A sampler with no readings yet.
    pub fn new() -> Sampler {
        Sampler::default()
    }

    /// The load now. A value a system does not give is 0: a machine whose load is unknown
    /// is not taken for a busy one.
    pub fn read(&mut self) -> Load {
        let platform = Platform::native();
        let cpu = match platform {
            Platform::Windows => self.windows_cpu(),
            Platform::Linux => std::fs::read_to_string("/proc/loadavg")
                .ok()
                .and_then(|text| load_average(&text))
                .map(|load| cpu_of(load, cores())),
            Platform::Mac => program_text("sysctl", &["-n", "vm.loadavg"])
                .and_then(|text| load_average(text.trim_start_matches(['{', ' '])))
                .map(|load| cpu_of(load, cores())),
        };
        let memory = match platform {
            Platform::Linux => std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|text| meminfo_used(&text)),
            Platform::Mac => {
                let total = program_text("sysctl", &["-n", "hw.memsize"])
                    .and_then(|text| text.trim().parse::<u64>().ok());
                let vm_stat = program_text("vm_stat", &[]);
                match (total, vm_stat) {
                    (Some(total), Some(text)) => vm_stat_used(&text, total),
                    _ => None,
                }
            }
            Platform::Windows => native::memory_load(),
        };
        Load {
            cpu: cpu.unwrap_or(0),
            memory: memory.unwrap_or(0),
        }
    }

    fn windows_cpu(&mut self) -> Option<u8> {
        let (idle, total) = native::system_times()?;
        let now = Instant::now();
        let busy = total.saturating_sub(idle);
        self.samples.push_back((now, busy, total));
        while self.samples.len() > 2
            && self
                .samples
                .get(1)
                .is_some_and(|(when, _, _)| now.duration_since(*when) >= WINDOW)
        {
            self.samples.pop_front();
        }
        let (_, first_busy, first_total) = *self.samples.front()?;
        share(
            busy.saturating_sub(first_busy),
            total.saturating_sub(first_total),
        )
    }
}

/// The number of cores, at least one.
fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// `part` of `whole` in percent, none when `whole` is 0.
fn share(part: u64, whole: u64) -> Option<u8> {
    if whole == 0 {
        return None;
    }
    Some(u8::try_from((part.saturating_mul(100) / whole).min(100)).unwrap_or(100))
}

/// The one-minute load average: the first number of `/proc/loadavg` or of
/// `sysctl -n vm.loadavg` (`{ 1.52 1.40 1.31 }`).
pub fn load_average(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

/// A load average as CPU in use on `cores` cores, 0–100.
pub fn cpu_of(load: f64, cores: usize) -> u8 {
    let cores = cores.max(1) as f64;
    saturate::<u8>((load / cores * 100.0).round()).min(100)
}

/// Memory in use from `/proc/meminfo`: `MemTotal` less `MemAvailable`.
pub fn meminfo_used(text: &str) -> Option<u8> {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
    };
    let total = field("MemTotal")?;
    let available = field("MemAvailable")?;
    share(total.saturating_sub(available), total)
}

/// Memory in use from `vm_stat`'s output and the machine's `total` bytes: what is not free,
/// inactive, speculative or purgeable.
pub fn vm_stat_used(text: &str, total: u64) -> Option<u8> {
    let page = text
        .lines()
        .next()
        .and_then(|line| line.split("page size of ").nth(1))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(4096);
    let pages = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| {
                rest.trim_start_matches(':')
                    .trim()
                    .trim_end_matches('.')
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0)
    };
    let spare = pages("Pages free")
        + pages("Pages inactive")
        + pages("Pages speculative")
        + pages("Pages purgeable");
    share(total.saturating_sub(spare.saturating_mul(page)), total)
}

/// Seconds since the last input from `loginctl show-session … -p IdleHint
/// -p IdleSinceHint` and the time now in microseconds since 1970: none when it says
/// neither, 0 while the session is in use.
pub fn logind_idle(text: &str, now_micros: u64) -> Option<u64> {
    let value = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
    };
    match value("IdleHint")? {
        "no" => Some(0),
        "yes" => {
            let since: u64 = value("IdleSinceHint")?.parse().ok()?;
            Some(now_micros.saturating_sub(since) / 1_000_000)
        }
        _ => None,
    }
}

/// Seconds since someone last used this machine's keyboard or mouse; none where the system
/// does not say.
pub fn idle_seconds() -> Option<u64> {
    match Platform::native() {
        Platform::Mac | Platform::Windows => native::idle_seconds(),
        Platform::Linux => {
            let text = program_text(
                "loginctl",
                &[
                    "show-session",
                    "auto",
                    "-p",
                    "IdleHint",
                    "-p",
                    "IdleSinceHint",
                ],
            )?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_micros();
            logind_idle(&text, u64::try_from(now).ok()?)
        }
    }
}

/// What `program` prints, when it is there and succeeds.
fn program_text(program: &str, args: &[&str]) -> Option<String> {
    use crate::process::Spawn as _;
    let path = crate::find_executable(program)?;
    let output = crate::command(&path).args(args).output_alone().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "macos")]
mod native {
    use crate::num::saturate;

    /// Any kind of input event (`kCGAnyInputEventType`).
    const ANY_INPUT: u32 = !0;
    /// The state of the whole login session (`kCGEventSourceStateCombinedSessionState`).
    const COMBINED_SESSION: i32 = 0;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    pub fn idle_seconds() -> Option<u64> {
        // SAFETY: the function takes two plain integers, reads no memory of ours and only
        // returns a number; any state and event type are valid inputs.
        let seconds =
            unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION, ANY_INPUT) };
        (seconds.is_finite() && seconds >= 0.0).then_some(saturate::<u64>(seconds))
    }

    pub fn memory_load() -> Option<u8> {
        None
    }

    pub fn system_times() -> Option<(u64, u64)> {
        None
    }
}

#[cfg(windows)]
mod native {
    use crate::num::saturate;

    #[repr(C)]
    struct LastInputInfo {
        size: u32,
        time: u32,
    }

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
    }

    pub fn idle_seconds() -> Option<u64> {
        let mut info = LastInputInfo {
            size: saturate::<u32>(std::mem::size_of::<LastInputInfo>()),
            time: 0,
        };
        // SAFETY: `info` is a valid, writable LASTINPUTINFO with `cbSize` set to its size,
        // as the function requires; it lives across the call.
        let ok = unsafe { GetLastInputInfo(&mut info) } != 0;
        // SAFETY: takes nothing and only returns a number.
        let now = unsafe { GetTickCount() };
        // Both count milliseconds since boot and wrap together after 49 days.
        ok.then(|| u64::from(now.wrapping_sub(info.time)) / 1000)
    }

    fn ticks(time: &FileTime) -> u64 {
        (u64::from(time.high) << 32) | u64::from(time.low)
    }

    pub fn system_times() -> Option<(u64, u64)> {
        let mut idle = FileTime { low: 0, high: 0 };
        let mut kernel = FileTime { low: 0, high: 0 };
        let mut user = FileTime { low: 0, high: 0 };
        // SAFETY: the three pointers are valid, writable FILETIMEs that live across the call.
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
        // Kernel time includes the idle time.
        ok.then(|| (ticks(&idle), ticks(&kernel) + ticks(&user)))
    }

    pub fn memory_load() -> Option<u8> {
        let mut status = MemoryStatusEx {
            length: saturate::<u32>(std::mem::size_of::<MemoryStatusEx>()),
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: `status` is a valid, writable MEMORYSTATUSEX with `dwLength` set to its
        // size, as the function requires; it lives across the call.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        ok.then(|| u8::try_from(status.memory_load.min(100)).unwrap_or(100))
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod native {
    pub fn idle_seconds() -> Option<u64> {
        None
    }

    pub fn memory_load() -> Option<u8> {
        None
    }

    pub fn system_times() -> Option<(u64, u64)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_systems_text_reads() {
        assert_eq!(load_average("1.50 1.20 0.90 2/345 6789"), Some(1.5));
        assert_eq!(
            load_average("{ 3.00 2.00 1.00 }".trim_start_matches(['{', ' '])),
            Some(3.0)
        );
        assert_eq!(cpu_of(3.0, 4), 75);
        assert_eq!(cpu_of(9.0, 4), 100);
        let meminfo =
            "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(meminfo_used(meminfo), Some(75));
        let vm_stat = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                       Pages free:                               10000.\n\
                       Pages active:                            300000.\n\
                       Pages inactive:                           20000.\n\
                       Pages speculative:                         2000.\n\
                       Pages purgeable:                           1000.\n";
        // 33,000 spare pages of 16 KiB in 2 GiB.
        assert_eq!(vm_stat_used(vm_stat, 2 << 30), Some(74));
        assert_eq!(
            logind_idle("IdleHint=no\nIdleSinceHint=0\n", 5_000_000),
            Some(0)
        );
        assert_eq!(
            logind_idle("IdleHint=yes\nIdleSinceHint=1000000\n", 601_000_000),
            Some(600)
        );
        assert_eq!(logind_idle("", 1), None);
    }
}
