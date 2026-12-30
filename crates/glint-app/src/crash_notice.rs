//! Crash reports in the app. `main` installs the panic hook of [`glint_platform::crash`] first
//! thing ([`install_hook`]); the next start offers the report a panic left, once
//! ([`offer_on_start`]): **Open Report** opens its text in a tab, **Report on GitHub** opens the
//! browser on a new issue filled with its first lines ([`issue_url`]), and **Dismiss** removes the
//! notice. Glint itself sends nothing anywhere.
//!
//! `glint.crashReports.write` turns the writing off, `glint.crashReports.offerOnStart` the
//! notice; **Help: Open Crash Reports Folder** (`glint.crashReports.openFolder`) shows the
//! folder in the system's file manager.

use std::path::{Path, PathBuf};

use glint_l10n::{Locale, tr};
use glint_platform::crash;
use gpui_kit::App;

use glint_base::notifications::{DISMISS_COMMAND, Notification};

/// A notice's Open Report: the report named by its argument, in a tab.
pub const OPEN_REPORT_COMMAND: &str = "glint.crashReports.openReport";
/// A notice's Report on GitHub: a new issue about the report named by its argument, in the
/// browser.
pub const REPORT_ON_GITHUB_COMMAND: &str = "glint.crashReports.reportOnGitHub";
/// Where a new issue is filed.
pub const NEW_ISSUE_URL: &str = "https://github.com/glinthq/glint/issues/new";
/// The longest issue URL Report on GitHub opens. Browsers and GitHub take longer ones, but
/// not all of them, and a report's first lines say enough.
pub const MAX_ISSUE_URL: usize = 8 * 1024;

/// The crash reports folder inside Glint's data folder `data`.
pub fn folder(data: &Path) -> PathBuf {
    data.join("crash-reports")
}

/// The crash reports folder of this run: `None` when Glint runs without a data folder.
pub fn this_folder() -> Option<PathBuf> {
    glint_base::persistence::data_dir().map(|data| folder(&data))
}

/// Installs the crash hook for this build: reports go to [`this_folder`], with the home
/// folder written as `~`. Without a data folder there is nowhere to write, and no hook.
///
/// It runs first in `main`, for every kind of start (the window, `--host`, the helpers),
/// before the app reads its settings: so it reads `glint.crashReports.write` from the
/// user's settings file itself.
pub fn install_hook() {
    let Some(dir) = this_folder() else {
        return;
    };
    let settings = glint_settings::paths::ConfigPaths::user()
        .and_then(|paths| std::fs::read_to_string(paths.settings()).ok())
        .unwrap_or_default();
    crash::install(reporter(dir, &settings));
}

/// The reporter of this build writing into `dir`, writing or not as the user settings'
/// text `settings` says (`glint.crashReports.write`).
pub fn reporter(dir: PathBuf, settings: &str) -> crash::Reporter {
    let reporter = crash::Reporter::new(dir, env!("CARGO_PKG_VERSION"), env!("GLINT_COMMIT"))
        .with_home(glint_settings::paths::BaseDirs::system().home);
    let mut store = glint_settings::settings::SettingsStore::new();
    store.set_text(glint_settings::settings::LayerKind::User, settings);
    reporter.set_writing(store.settings().workbench.crash_reports_write);
    reporter
}

/// Keeps the hook's writing in step with `glint.crashReports.write`, now and whenever the
/// settings change. (`main` marks the process as the window's Glint before the app starts,
/// so a panic during the start is offered too.)
pub fn init(cx: &mut App) {
    follow_settings(cx);
    cx.observe_global::<glint_base::config::AppConfig>(follow_settings)
        .detach();
}

fn follow_settings(cx: &mut App) {
    crash::set_writing(
        glint_base::config::settings(cx)
            .workbench
            .crash_reports_write,
    );
}

/// Offers the newest report this start has not offered yet, in the window in front, when
/// `glint.crashReports.offerOnStart` is on. It counts as offered once a window shows it.
pub fn offer_on_start(cx: &mut App) {
    if !glint_base::config::settings(cx)
        .workbench
        .crash_reports_offer_on_start
    {
        return;
    }
    let Some(dir) = this_folder() else {
        return;
    };
    let Some(report) = crash::newest_unshown(&dir) else {
        return;
    };
    let notice = notification(&report, glint_ui::locale(cx));
    // Deferred, as every app-wide notice is: the caller may be inside a window's update.
    cx.defer(move |cx| {
        let Some(front) = glint_base::windows::front_window(cx) else {
            log::info!("no window for the crash notice");
            return;
        };
        let shown = front
            .handle
            .update(cx, |_, _, cx| front.project.notify(notice, cx));
        if shown.is_ok()
            && let Err(error) = crash::mark_shown(&report)
        {
            log::warn!("could not remember the crash report as shown: {error}");
        }
    });
}

/// The notice about `report`.
pub fn notification(report: &Path, locale: Locale) -> Notification {
    let argument = report.to_string_lossy().to_string();
    Notification::warning(tr!(locale, "Glint closed unexpectedly last time.").to_string())
        .action_with(
            tr!(locale, "Open Report").to_string(),
            OPEN_REPORT_COMMAND,
            argument.clone(),
        )
        .secondary_with(
            tr!(locale, "Report on GitHub").to_string(),
            REPORT_ON_GITHUB_COMMAND,
            argument,
        )
        .tertiary(tr!(locale, "Dismiss").to_string(), DISMISS_COMMAND)
}

/// A new issue about the report whose text is `text` (the file `report`): the panic's
/// message as the title, the report's first lines as the body, and where the rest is. As
/// many lines as keep the URL under [`MAX_ISSUE_URL`].
pub fn issue_url(text: &str, report: &Path) -> String {
    let message = text
        .lines()
        .find_map(|line| line.strip_prefix("Message: "))
        .unwrap_or("a panic");
    let title = format!("Crash: {}", clip(message, 120));
    let name = report
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let head = "Glint closed unexpectedly. What were you doing?\n\n\n\n```\n";
    let tail = format!(
        "```\n\nThe whole report is `{name}` in Glint's crash reports folder \
         (Help: Open Crash Reports Folder).\n"
    );
    let fixed = format!(
        "{NEW_ISSUE_URL}?title={}&body={}{}",
        encode(&title),
        encode(head),
        encode(&tail)
    );
    let mut room = MAX_ISSUE_URL.saturating_sub(fixed.len() + 1);
    let mut lines = String::new();
    for line in text.lines() {
        let line = format!("{line}\n");
        let cost = encode(&line).len();
        if cost > room {
            break;
        }
        room -= cost;
        lines.push_str(&line);
    }
    format!(
        "{NEW_ISSUE_URL}?title={}&body={}",
        encode(&title),
        encode(&format!("{head}{lines}{tail}"))
    )
}

/// `text` cut to `chars` characters, with "…" when it was longer.
fn clip(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(chars.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// `text` as a URL's query value: every byte but letters, digits and `-_.~` as `%XX`.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
