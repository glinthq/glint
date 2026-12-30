//! Crash reports: a panic in any thread leaves a text file behind, and the next start can offer it.
//! Only one that is expected and caught ([`catching`]) leaves none.
//!
//! [`install`] puts a panic hook in front of the one already there. On a panic it writes
//! `<folder>/<UTC time>-<short id>.txt`: Glint's version and commit, the system and its
//! version, the CPU architecture, the thread, the panic's message and location, a backtrace
//! and the last [`LOG_LINES`] lines of the log ([`LogTee`] keeps them). Then the hook that was
//! there before runs, so the panic is printed and handled as it was. The home folder is
//! written as `~`; nothing else about the machine is collected: no file contents, no
//! settings, no environment. At most [`KEEP`] reports stay.
//!
//! The rest is plain functions over a folder, so the app's notice on the next start
//! ([`newest_unshown`], [`mark_shown`]) and every rule here are tested without a panic.
//!
//! ```
//! use glint_platform::crash::{Report, Reporter};
//! let dir = glint_platform::temp::run_dir("glint-crash-doc");
//! let reporter = Reporter::new(&dir, "1.2.3", "abc1234");
//! let report = Report {
//!     thread: "main".into(),
//!     message: "boom".into(),
//!     location: "src/main.rs:1:1".into(),
//!     backtrace: String::new(),
//!     log: Vec::new(),
//!     when: std::time::SystemTime::now(),
//!     closed: true,
//! };
//! let path = reporter.write(&report).expect("written").expect("writing is on");
//! assert!(std::fs::read_to_string(&path).expect("read").contains("Message: boom"));
//! # std::fs::remove_dir_all(&dir).ok();
//! ```

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many reports are kept: writing one more removes the oldest.
pub const KEEP: usize = 20;

/// How many of the log's last lines a report holds.
pub const LOG_LINES: usize = 200;

/// The line that says whether a panic closed the window's Glint ([`Report::closed`]).
const CLOSED: &str = "Closed Glint:";

/// The file in the reports folder that names the last report the app offered.
const SHOWN_FILE: &str = ".last-shown";

/// What a report says about one panic, apart from what the [`Reporter`] knows itself.
#[derive(Clone, Debug)]
pub struct Report {
    /// The thread's name, or `unnamed`.
    pub thread: String,
    /// The panic's message.
    pub message: String,
    /// Where it panicked: `file:line:column`, or `unknown`.
    pub location: String,
    /// The backtrace, as the standard library prints it.
    pub backtrace: String,
    /// The log's last lines, oldest first.
    pub log: Vec<String>,
    /// When it happened.
    pub when: SystemTime,
    /// Whether the panic closed the window's Glint: its main thread panicked. Only such a
    /// report is offered on the next start; the rest stay in the folder.
    pub closed: bool,
}

/// Writes reports into one folder for one build of Glint.
#[derive(Debug)]
pub struct Reporter {
    dir: PathBuf,
    version: String,
    commit: String,
    home: Option<PathBuf>,
    writing: AtomicBool,
    window_app: AtomicBool,
}

impl Reporter {
    /// Reports of Glint `version`, built from `commit`, written into `dir` (made when the
    /// first report is written).
    pub fn new(dir: impl Into<PathBuf>, version: &str, commit: &str) -> Self {
        Reporter {
            dir: dir.into(),
            version: version.to_string(),
            commit: commit.to_string(),
            home: None,
            writing: AtomicBool::new(true),
            window_app: AtomicBool::new(false),
        }
    }

    /// Writes `home` as `~` in every report.
    #[must_use]
    pub fn with_home(mut self, home: Option<PathBuf>) -> Self {
        self.home = home;
        self
    }

    /// The folder the reports go to.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Turns writing on or off (`glint.crashReports.write`). Off, a panic writes nothing.
    pub fn set_writing(&self, on: bool) {
        self.writing.store(on, Ordering::Relaxed);
    }

    /// Says this process is the window's Glint (not `--host` or a helper): a panic on its
    /// main thread closes it.
    pub fn set_window_app(&self, on: bool) {
        self.window_app.store(on, Ordering::Relaxed);
    }

    /// Whether a panic on the main thread closes the window's Glint.
    pub fn window_app(&self) -> bool {
        self.window_app.load(Ordering::Relaxed)
    }

    /// Whether a panic writes a report.
    pub fn writing(&self) -> bool {
        self.writing.load(Ordering::Relaxed)
    }

    /// The report's text: what [`Reporter::write`] puts in the file.
    pub fn text(&self, report: &Report) -> String {
        let mut text = String::new();
        text.push_str("Glint crash report\n\n");
        text.push_str(&format!("Glint: {} ({})\n", self.version, self.commit));
        text.push_str(&format!(
            "System: {} {} ({})\n",
            crate::Platform::native().name(),
            os_version(),
            std::env::consts::ARCH
        ));
        text.push_str(&format!("Time: {}\n", utc(report.when, " ", ":", " UTC")));
        text.push_str(&format!("Thread: {}\n", report.thread));
        text.push_str(&format!(
            "{CLOSED} {}\n",
            if report.closed { "yes" } else { "no" }
        ));
        text.push_str(&format!("Location: {}\n", report.location));
        text.push_str(&format!("Message: {}\n", report.message));
        text.push_str("\nBacktrace:\n");
        text.push_str(report.backtrace.trim_end());
        text.push_str(&format!(
            "\n\nLog (the last {} lines):\n",
            report.log.len().min(LOG_LINES)
        ));
        let skip = report.log.len().saturating_sub(LOG_LINES);
        for line in report.log.iter().skip(skip) {
            text.push_str(line.trim_end());
            text.push('\n');
        }
        match &self.home {
            Some(home) => hide_home(&text, home),
            None => text,
        }
    }

    /// Writes `report` into the folder and removes the oldest reports past [`KEEP`]. The new
    /// file's path, or `None` when writing is off.
    pub fn write(&self, report: &Report) -> io::Result<Option<PathBuf>> {
        if !self.writing() {
            return Ok(None);
        }
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(file_name(report.when));
        std::fs::write(&path, self.text(report))?;
        prune(&self.dir, KEEP)?;
        Ok(Some(path))
    }
}

/// The reporter the panic hook writes with, once [`install`] has run.
static INSTALLED: OnceLock<Mutex<Option<Arc<Reporter>>>> = OnceLock::new();

fn installed() -> &'static Mutex<Option<Arc<Reporter>>> {
    INSTALLED.get_or_init(|| Mutex::new(None))
}

/// Puts the crash hook in front of the panic hook there now, writing with `reporter` from now
/// on. Called again, the hook stays one and writes with the newer reporter.
pub fn install(reporter: Reporter) -> Arc<Reporter> {
    static HOOK: Once = Once::new();
    let reporter = Arc::new(reporter);
    *installed()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reporter.clone());
    HOOK.call_once(|| {
        // The system's version is read once, away from the thread that starts Glint.
        std::thread::Builder::new()
            .name("glint-os-version".into())
            .spawn(|| {
                os_version();
            })
            .ok();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            on_panic(info);
            previous(info);
        }));
    });
    reporter
}

/// Turns writing on or off for the installed hook (`glint.crashReports.write`).
pub fn set_writing(on: bool) {
    if let Some(reporter) = current() {
        reporter.set_writing(on);
    }
}

/// The reporter of the installed hook.
pub fn current() -> Option<Arc<Reporter>> {
    // A panic while this lock was held has poisoned nothing that matters: it holds a pointer.
    installed()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

thread_local! {
    /// Set while this thread writes a report: a panic in the writing itself writes none.
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set while this thread runs what [`catching`] was given.
    static CATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `work`, and gives `None` when it panics: for a library that is known to panic on some of
/// what it reads. Glint goes on after such a panic, so it leaves no report: on the main thread one
/// would say that Glint was closed. `work` should change nothing outside of itself, since a panic
/// can leave that half done.
///
/// ```
/// let read = glint_platform::crash::catching(|| -> u32 { panic!("cannot read this") });
/// assert_eq!(read, None);
/// ```
pub fn catching<T>(work: impl FnOnce() -> T) -> Option<T> {
    let before = CATCHING.with(|catching| catching.replace(true));
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    CATCHING.with(|catching| catching.set(before));
    done.ok()
}

fn on_panic(info: &std::panic::PanicHookInfo<'_>) {
    if CATCHING.with(std::cell::Cell::get) || WRITING.with(|writing| writing.replace(true)) {
        return;
    }
    // The lock may be held by the thread that panicked: then there is no report, rather than
    // a hang.
    let reporter = match installed().try_lock() {
        Ok(guard) => guard.clone(),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner().clone(),
        Err(std::sync::TryLockError::WouldBlock) => None,
    };
    if let Some(reporter) = reporter
        && reporter.writing()
    {
        let thread = std::thread::current();
        let report = Report {
            thread: thread.name().unwrap_or("unnamed").to_string(),
            message: payload_text(info.payload()),
            location: info.location().map_or_else(
                || "unknown".to_string(),
                |at| format!("{}:{}:{}", at.file(), at.line(), at.column()),
            ),
            backtrace: std::backtrace::Backtrace::force_capture().to_string(),
            log: log_tail(),
            when: SystemTime::now(),
            // Rust names the main thread `main`; a panic there ends the process.
            closed: reporter.window_app() && thread.name() == Some("main"),
        };
        if let Err(error) = reporter.write(&report) {
            eprintln!("Glint could not write a crash report: {error}");
        }
    }
    WRITING.with(|writing| writing.set(false));
}

/// A panic's message: the text it was given, or a note that it was something else.
fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "(a value that is not text)".to_string()
    }
}

/// `text` with the home folder written as `~`, with either slash. Only a whole folder is
/// replaced: `/Users/me` in `/Users/meg` stays. A Windows home (one with `\\` or a drive
/// letter) matches in any letter case, as Windows' paths do.
pub fn hide_home(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return text.to_string();
    }
    let windows = home.contains('\\') || home.as_bytes().get(1) == Some(&b':');
    // Both slashes compare alike, and on Windows both cases: one byte for one byte, so
    // positions in the folded text are positions in `text`.
    let fold = |byte: u8| match byte {
        b'\\' => b'/',
        _ if windows => byte.to_ascii_lowercase(),
        _ => byte,
    };
    let needle: Vec<u8> = home.bytes().map(fold).collect();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while at + needle.len() <= bytes.len() {
        let matches = bytes[at..at + needle.len()]
            .iter()
            .zip(&needle)
            .all(|(&byte, &want)| fold(byte) == want);
        // A folder name goes on with letters, digits, `.`, `-` or `_`: then it is another
        // folder, not the home.
        let whole = bytes.get(at + needle.len()).is_none_or(|&next| {
            !(next.is_ascii_alphanumeric() || b"._-".contains(&next)) && next < 0x80
        });
        if matches && whole {
            out.push_str(&text[copied..at]);
            out.push('~');
            at += needle.len();
            copied = at;
        } else {
            at += 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// The reports in `dir`, oldest first. Their names begin with the time, so the order of the
/// names is the order of the panics.
pub fn reports(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_report(path))
        .collect();
    reports.sort();
    reports
}

fn is_report(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "txt")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.as_bytes().first().is_some_and(u8::is_ascii_digit))
}

/// Removes the oldest reports in `dir` until `keep` are left.
pub fn prune(dir: &Path, keep: usize) -> io::Result<()> {
    let reports = reports(dir);
    let extra = reports.len().saturating_sub(keep);
    for old in &reports[..extra] {
        match std::fs::remove_file(old) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// The newest report in `dir` of a panic that closed Glint ([`Report::closed`]), when it is
/// newer than the last one offered ([`mark_shown`]).
pub fn newest_unshown(dir: &Path) -> Option<PathBuf> {
    let shown = std::fs::read_to_string(dir.join(SHOWN_FILE)).unwrap_or_default();
    let shown = shown.trim();
    reports(dir)
        .into_iter()
        .rev()
        .take_while(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name > shown)
        })
        .find(|path| {
            std::fs::read_to_string(path).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.trim() == format!("{CLOSED} yes"))
            })
        })
}

/// Turns on the window app's reports for the installed hook ([`Reporter::set_window_app`]).
pub fn set_window_app(on: bool) {
    if let Some(reporter) = current() {
        reporter.set_window_app(on);
    }
}

/// Remembers `report` as offered: [`newest_unshown`] passes it, and every older one, over.
pub fn mark_shown(report: &Path) -> io::Result<()> {
    let (Some(dir), Some(name)) = (report.parent(), report.file_name()) else {
        return Ok(());
    };
    std::fs::write(dir.join(SHOWN_FILE), name.to_string_lossy().as_bytes())
}

/// A report's file name: `2026-12-17T09-30-12.345Z-1a2b3c.txt`. No colons, which Windows
/// does not allow; the milliseconds and the id keep two panics apart.
fn file_name(when: SystemTime) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = when.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    // Only the low bits differ between two panics, and a seed is all they are for.
    #[allow(clippy::cast_possible_truncation)]
    let seed = (nanos as u64)
        ^ u64::from(std::process::id()).rotate_left(32)
        ^ NEXT
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let id = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40;
    format!("{}-{id:06x}.txt", utc(when, "T", "-", "Z"))
}

/// `when` in UTC with milliseconds ([`crate::date::utc`]), then `zone`.
fn utc(when: SystemTime, between: &str, colon: &str, zone: &str) -> String {
    let millis = when
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_millis();
    let seconds = crate::date::utc(when, between, colon);
    format!("{seconds}.{millis:03}{zone}")
}

/// The system's version: `15.2` on macOS, the distribution's name and the kernel on Linux,
/// the version of the system's `kernel32.dll` on Windows (`10.0.22631.4602`). Read once.
pub fn os_version() -> String {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(read_os_version).clone()
}

fn read_os_version() -> String {
    let version = match crate::Platform::native() {
        crate::Platform::Mac => {
            std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
                .ok()
                .and_then(|plist| plist_string(&plist, "ProductVersion"))
        }
        crate::Platform::Linux => {
            let name = std::fs::read_to_string("/etc/os-release")
                .ok()
                .and_then(|text| {
                    text.lines()
                        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                        .map(|name| name.trim_matches('"').to_string())
                });
            let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .ok()
                .map(|kernel| kernel.trim().to_string());
            match (name, kernel) {
                (Some(name), Some(kernel)) => Some(format!("{name}, kernel {kernel}")),
                (name, kernel) => name.or(kernel),
            }
        }
        // The version of the system's own kernel32.dll is the system's: read from the file,
        // with no program started and no call into Windows.
        crate::Platform::Windows => {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            std::fs::read(Path::new(&root).join("System32").join("kernel32.dll"))
                .ok()
                .and_then(|dll| product_version(&dll))
        }
    };
    version.unwrap_or_else(|| "(version unknown)".to_string())
}

/// The product version in a Windows program's version resource (`VS_FIXEDFILEINFO`, found by
/// its signature): `major.minor.build.revision`.
fn product_version(file: &[u8]) -> Option<String> {
    const SIGNATURE: [u8; 4] = 0xFEEF_04BD_u32.to_le_bytes();
    let at = file.windows(4).position(|w| w == SIGNATURE)?;
    let word = |index: usize| -> Option<u32> {
        let start = at + index * 4;
        let bytes: [u8; 4] = file.get(start..start + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    };
    // The signature, the structure's version, the file's version (two words), then the
    // product's.
    let (high, low) = (word(4)?, word(5)?);
    Some(format!(
        "{}.{}.{}.{}",
        high >> 16,
        high & 0xFFFF,
        low >> 16,
        low & 0xFFFF
    ))
}

/// The `<string>` after `<key>key</key>` in a property list.
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let after = plist.split(&format!("<key>{key}</key>")).nth(1)?;
    let start = after.find("<string>")? + "<string>".len();
    let end = after[start..].find("</string>")? + start;
    Some(after[start..end].trim().to_string())
}

/// The log's last [`LOG_LINES`] lines, as [`LogTee`] passed them on.
static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// The log's last lines, oldest first. Empty while another thread is writing to the log
/// (a report is not worth a hang).
pub fn log_tail() -> Vec<String> {
    match LOG.try_lock() {
        Ok(lines) => lines.iter().cloned().collect(),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            poisoned.into_inner().iter().cloned().collect()
        }
        Err(std::sync::TryLockError::WouldBlock) => Vec::new(),
    }
}

/// A log target that writes to standard error, as the log did, and keeps the last
/// [`LOG_LINES`] lines for a crash report.
#[derive(Debug, Default)]
pub struct LogTee {
    partial: String,
}

impl Write for LogTee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = io::stderr().write(buf)?;
        self.partial
            .push_str(&String::from_utf8_lossy(&buf[..written]));
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            let mut lines = LOG
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if lines.len() == LOG_LINES {
                lines.pop_front();
            }
            lines.push_back(line.trim_end().to_string());
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn scratch(name: &str) -> PathBuf {
        let dir = crate::temp::run_dir(&format!("glint-crash-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        dir
    }

    fn report(message: &str, when: SystemTime) -> Report {
        Report {
            thread: "worker".into(),
            message: message.into(),
            location: "src/lib.rs:1:1".into(),
            backtrace: "   0: a frame".into(),
            log: vec!["a log line".into()],
            when,
            closed: true,
        }
    }

    /// A panic on a background thread writes one report with the version, the system, the message,
    /// the location and a backtrace, and the panic stays a panic.
    #[test]
    fn a_panic_writes_a_report() {
        let dir = scratch("panic");
        install(Reporter::new(&dir, "9.8.7", "c0ffee1"));
        let thread = std::thread::Builder::new()
            .name("crash-test-worker".into())
            .spawn(|| panic!("crash test: on purpose"))
            .expect("spawned");
        assert!(thread.join().is_err(), "the panic still unwinds the thread");
        // Another test of this crate may panic on purpose meanwhile (a seed's replay): only
        // this panic's reports count.
        let written: Vec<String> = reports(&dir)
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .filter(|text| text.contains("crash test: on purpose"))
            .collect();
        assert_eq!(written.len(), 1, "{written:?}");
        let text = &written[0];
        assert!(text.contains("Glint: 9.8.7 (c0ffee1)"), "{text}");
        assert!(
            text.contains(&format!("System: {} ", crate::Platform::native().name())),
            "{text}"
        );
        assert!(text.contains(std::env::consts::ARCH), "{text}");
        assert!(text.contains("Thread: crash-test-worker"), "{text}");
        assert!(
            text.contains("Closed Glint: no"),
            "a worker's panic: {text}"
        );
        assert!(text.contains("Message: crash test: on purpose"), "{text}");
        // As the compiler writes this file's path: with backslashes on Windows.
        assert!(text.contains(concat!("Location: ", file!(), ":")), "{text}");
        let backtrace = text
            .split("Backtrace:\n")
            .nth(1)
            .and_then(|rest| rest.split("\n\nLog").next())
            .unwrap_or_default();
        assert!(backtrace.lines().count() > 1, "a backtrace: {text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A panic that is expected and caught is no crash. The next one on the same thread is.
    #[test]
    fn an_expected_panic_writes_no_report() {
        let dir = scratch("expected");
        install(Reporter::new(&dir, "1.0.0", "abc"));
        let expected = || panic!("crash test: expected");
        assert_eq!(catching(expected), None::<()>);
        assert_eq!(catching(|| (catching(expected), 7)), Some((None, 7)));
        assert!(std::panic::catch_unwind(|| panic!("crash test: not expected")).is_err());
        let said: Vec<String> = reports(&dir)
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .filter_map(|text| {
                let message = text.lines().find(|line| line.contains("crash test: "))?;
                Some(message.to_string())
            })
            .collect();
        assert_eq!(said, ["Message: crash test: not expected"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The home folder is `~`, and no environment variable's value is written.
    #[test]
    fn a_report_hides_the_home_folder() {
        let dir = scratch("home");
        let home = PathBuf::from("/Users/someone");
        let reporter = Reporter::new(&dir, "1.0.0", "abc").with_home(Some(home));
        // The environment the test runs in: no value of it is in a report.
        let values: Vec<String> = std::env::vars()
            .map(|(_, value)| value)
            .filter(|value| value.len() > 12 && !value.contains("/Users/someone"))
            .collect();
        let mut panic = report(
            "cannot read /Users/someone/project/src/main.rs",
            SystemTime::now(),
        );
        panic.location = "/Users/someone/.cargo/registry/src/x.rs:3:9".into();
        panic.backtrace = "   0: f\n      at /Users/someone/glint/src/a.rs:1".into();
        let path = reporter.write(&panic).expect("written").expect("on");
        let text = std::fs::read_to_string(path).expect("read");
        assert!(!text.contains("/Users/someone"), "{text}");
        assert!(text.contains("cannot read ~/project/src/main.rs"), "{text}");
        assert!(
            text.contains("Location: ~/.cargo/registry/src/x.rs:3:9"),
            "{text}"
        );
        for value in &values {
            assert!(!text.contains(value.as_str()), "{value} in {text}");
        }
        // Only a whole folder, and a Windows home in any case.
        assert_eq!(
            hide_home("/Users/meg/x and /Users/me/y", Path::new("/Users/me")),
            "/Users/meg/x and ~/y"
        );
        assert_eq!(
            hide_home(r"c:\users\me\x", Path::new(r"C:\Users\me")),
            r"~\x"
        );
        assert_eq!(
            hide_home("/Users/Me/x", Path::new("/Users/me")),
            "/Users/Me/x"
        );
        assert_eq!(
            hide_home(
                r"at C:\Users\me\glint and C:/Users/me/x",
                Path::new(r"C:\Users\me")
            ),
            "at ~\\glint and ~/x"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The 21st report removes the oldest.
    #[test]
    fn reports_are_capped_at_twenty() {
        let dir = scratch("cap");
        let reporter = Reporter::new(&dir, "1.0.0", "abc");
        let start = UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        let mut first = None;
        for i in 0..KEEP {
            let when = start + Duration::from_secs(i as u64);
            let path = reporter.write(&report("n", when)).expect("w").expect("on");
            first.get_or_insert(path);
        }
        let first = first.expect("a first report");
        // The time comes first, so that names sort by it, and no colon, which Windows forbids.
        let name = first.file_name().expect("a name").to_string_lossy();
        assert!(name.starts_with("2025-12-06T05-46-40.000Z-"), "{name}");
        assert_eq!(reports(&dir).len(), KEEP);
        assert!(first.exists());
        let last = start + Duration::from_secs(KEEP as u64);
        let newest = reporter.write(&report("n", last)).expect("w").expect("on");
        let left = reports(&dir);
        assert_eq!(left.len(), KEEP);
        assert!(!first.exists(), "the oldest is gone");
        assert_eq!(left.last(), Some(&newest));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The next start says that Glint closed, so a panic it lived through (a worker thread's, one
    /// of `--host`) is kept and not offered. Neither is a crash older than one already offered.
    #[test]
    fn only_the_newest_crash_of_glint_is_offered_once() {
        let dir = scratch("offer");
        assert_eq!(newest_unshown(&dir), None);
        let reporter = Reporter::new(&dir, "1.0.0", "abc");
        let write = |second: u64, closed: bool| {
            let when = UNIX_EPOCH + Duration::from_secs(1_765_000_000 + second);
            let mut report = report("a", when);
            report.closed = closed;
            reporter.write(&report).expect("written").expect("on")
        };
        write(0, true);
        let crash = write(5, true);
        let lived_through = write(6, false);
        assert!(lived_through.exists());
        assert_eq!(newest_unshown(&dir), Some(crash.clone()));
        mark_shown(&crash).expect("marked");
        assert_eq!(newest_unshown(&dir), None);
        let next = write(9, true);
        assert_eq!(newest_unshown(&dir), Some(next));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_tee_keeps_the_last_lines() {
        let mut tee = LogTee::default();
        for i in 0..LOG_LINES + 5 {
            writeln!(tee, "crash-tee line {i}").expect("written");
        }
        let tail = log_tail();
        assert!(tail.len() <= LOG_LINES);
        assert_eq!(
            tail.last().map(String::as_str),
            Some(format!("crash-tee line {}", LOG_LINES + 4).as_str())
        );
    }

    /// Windows' in the version resource of its `kernel32.dll`, macOS' in a property list.
    #[test]
    fn a_systems_version_is_read_from_its_own_file() {
        let mut dll = vec![0u8; 64];
        dll.extend_from_slice(&0xFEEF_04BD_u32.to_le_bytes());
        for word in [
            0x0001_0000_u32,
            0x000A_0000,
            0x5867_11FA,
            0x000A_0000,
            0x5867_11FA,
        ] {
            dll.extend_from_slice(&word.to_le_bytes());
        }
        assert_eq!(product_version(&dll).as_deref(), Some("10.0.22631.4602"));
        assert_eq!(product_version(&[0u8; 16]), None);
        let plist = "<key>ProductVersion</key>\n\t<string>15.2</string>";
        let version = plist_string(plist, "ProductVersion");
        assert_eq!(version.as_deref(), Some("15.2"));
    }
}
