//! Who changed this line: git blame at the caret's line, after the end of its text and in the info
//! bar, with a card that shows the whole commit.
//!
//! - [`BlameState`] is a document's blame, kept by its [`GitGutter`]: asked of git once
//!   when first needed (glint-project's `Repository::blame`, with the editor's text),
//!   again after a save, a reload or a change of the repository, and carried through the
//!   edits in between.
//! - The editor tab (`glint_tabs::items::editor::EditorItem`) draws it at its carets 300 ms after they stop
//!   ([`annotations`]) and gives the info bar its item ([`status`]).
//! - [`BlameCard`] is the card under the pointer.
//! - [`init`] registers VS Code's two toggles, which write the user's settings.
//!
//! [`GitGutter`]: crate::documents::GitGutter

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_git_ui::git::{CommitCardFrame, lines_shown};
use glint_l10n::{Locale, tr, trn};
use glint_platform::num::saturate;
use glint_project::git::{BlameCommit, CommitDetails, LineBlame, LineEdit, Repository};
use glint_text::{ChangeSet, Rope, RopeExt as _};
use gpui_kit::{
    AnyView, App, AppContext as _, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, Render, Styled, Task, Window, div, prelude::FluentBuilder as _, px,
};

use glint_kit::button::Button;

use glint_base::actions::{ToggleBlameEditorDecoration, ToggleBlameStatusBarItem, ToggleErrorLens};

/// How long the caret rests on a line before its note shows.
pub const SHOW_DELAY: Duration = Duration::from_millis(300);

/// Registers the two toggles (`git.blame.toggleEditorDecoration`,
/// `git.blame.toggleStatusBarItem`): each flips its setting in the user's settings.json,
/// as VS Code's do, so the choice stays.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &ToggleBlameEditorDecoration, cx| {
        let on = glint_base::config::settings(cx)
            .explorer
            .blame_editor_decoration_enabled;
        write(EDITOR_DECORATION_KEY, !on, cx);
    });
    cx.on_action(|_: &ToggleBlameStatusBarItem, cx| {
        let on = glint_base::config::settings(cx)
            .explorer
            .blame_status_bar_item_enabled;
        write(STATUS_BAR_ITEM_KEY, !on, cx);
    });
    // A line's problem at its end has its toggle here too: like blame's, it flips a note after the
    // line in the user's settings.json.
    cx.on_action(|_: &ToggleErrorLens, cx| {
        let on = glint_base::config::settings(cx).error_lens.enabled;
        write(ERROR_LENS_KEY, !on, cx);
    });
}

/// `errorLens.enabled`.
pub const ERROR_LENS_KEY: &str = "errorLens.enabled";

/// `git.blame.editorDecoration.enabled`.
pub const EDITOR_DECORATION_KEY: &str = "git.blame.editorDecoration.enabled";
/// `git.blame.statusBarItem.enabled`.
pub const STATUS_BAR_ITEM_KEY: &str = "git.blame.statusBarItem.enabled";

fn write(key: &str, on: bool, cx: &mut App) {
    if let Err(err) = glint_base::config::write_user_setting(key, serde_json::Value::Bool(on), cx) {
        log::warn!("cannot write {key}: {err:#}");
    }
}

// ----- a document's blame -----

/// A document's blame and what it was asked for.
#[derive(Default)]
pub struct BlameState {
    /// Someone showed it once: it is kept up to date from then on.
    wanted: bool,
    /// The last answer, moved through the edits since (`None`: not asked yet, or the file
    /// has none).
    blame: Option<glint_project::git::Blame>,
    /// The text `blame` describes.
    rope: Rope,
    /// While git is asked: the text it was asked about, and the edits made since, to
    /// replay on its answer. `blame` keeps following the edits meanwhile.
    in_flight: Option<(Rope, Vec<Arc<[ChangeSet]>>)>,
    task: Option<Task<()>>,
    /// How many times git was asked (tests).
    runs: usize,
}

impl BlameState {
    /// Whether it was asked for.
    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// Marks it as asked for; `true` the first time (git should be asked).
    pub fn want(&mut self) -> bool {
        !std::mem::replace(&mut self.wanted, true)
    }

    /// Whether git was asked for the current file: it answered, or is still at it.
    pub fn asked(&self) -> bool {
        self.blame.is_some() || self.in_flight.is_some()
    }

    /// Who changed `row`.
    pub fn line(&self, row: usize) -> Option<&LineBlame> {
        self.blame.as_ref()?.line(row)
    }

    /// Whether git answered with a blame for the file.
    pub fn has_blame(&self) -> bool {
        self.blame.is_some()
    }

    /// How many times git was asked.
    pub fn runs(&self) -> usize {
        self.runs
    }

    /// Forgets the answer (another file, another repository).
    pub fn clear(&mut self) {
        self.blame = None;
        self.in_flight = None;
        self.task = None;
    }

    /// Follows edits of the text (the document's `Edited` event).
    pub fn edited(&mut self, changes: &Arc<[ChangeSet]>) {
        if let Some((_, pending)) = &mut self.in_flight {
            pending.push(changes.clone());
        }
        // The last answer moves too, so the notes stay on their lines until git answers.
        if let Some(blame) = &mut self.blame {
            follow(blame, &mut self.rope, changes);
        }
    }

    /// Starts asking git for the blame of `rope` (the editor's text, its line breaks
    /// written as `line_ending`, after a byte order mark when the file has one): the
    /// edits from here on are replayed on the answer.
    pub fn begin(
        &mut self,
        repo: Arc<Repository>,
        path: std::path::PathBuf,
        rope: Rope,
        line_ending: glint_text::LineEnding,
        bom: bool,
        cx: &App,
    ) -> gpui_kit::Task<Option<glint_project::git::Blame>> {
        self.runs += 1;
        self.in_flight = Some((rope.clone(), Vec::new()));
        cx.background_spawn(async move {
            let text = as_in_the_file(&rope, line_ending, bom);
            repo.blame(&path, &text).ok()
        })
    }

    /// Keeps the task that waits for git's answer.
    pub fn set_task(&mut self, task: Task<()>) {
        self.task = Some(task);
    }

    /// Takes git's answer and replays the edits made meanwhile.
    pub fn finish(&mut self, blame: Option<glint_project::git::Blame>) {
        let Some((rope, pending)) = self.in_flight.take() else {
            return;
        };
        self.rope = rope;
        self.blame = blame;
        self.task = None;
        if let Some(blame) = &mut self.blame {
            for changes in &pending {
                follow(blame, &mut self.rope, changes);
            }
        }
    }
}

/// The editor's text with the file's own line breaks, and its byte order mark: without them git
/// would see every line, or line 1, as changed.
fn as_in_the_file(rope: &Rope, line_ending: glint_text::LineEnding, bom: bool) -> String {
    let mut text = rope.to_string();
    if line_ending != glint_text::LineEnding::Lf {
        text = text.replace('\n', line_ending.as_str());
    }
    if bom {
        text.insert(0, '\u{feff}');
    }
    text
}

/// Moves `blame` (of `rope`) through `changes`, and `rope` with it.
fn follow(blame: &mut glint_project::git::Blame, rope: &mut Rope, changes: &Arc<[ChangeSet]>) {
    for set in changes.iter() {
        if set.validate(rope).is_err() {
            // Not the text the blame describes: forget the lines rather than guess.
            *blame = glint_project::git::Blame::default();
            return;
        }
        // Back to front: an edit's rows are those of the text before it, and the edits
        // after it in the set do not move them.
        for edit in set.edits().iter().rev() {
            let start = edit.range.start;
            let row = rope.row_of(start);
            let removed = rope.text_in(edit.range.clone());
            blame.edit(LineEdit {
                start_row: row,
                start_column: start - rope.line_start(row),
                at_line_end: matches!(rope.char_at(start), None | Some('\n')),
                removed: &removed,
                inserted: &edit.text,
            });
        }
        set.apply(rope);
    }
}

// ----- what it says -----

/// "3 days ago", as VS Code's `${authorDateAgo}` says it, in `locale`.
pub fn ago(time: i64, now: SystemTime, locale: Locale) -> String {
    let now: i64 = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| saturate(d.as_secs()));
    let seconds: u64 = saturate(now.saturating_sub(time));
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match seconds {
        s if s < MINUTE => tr!(locale, "just now").to_owned(),
        s if s < HOUR => trn!(locale, s / MINUTE, "{n} minute ago", "{n} minutes ago"),
        s if s < DAY => trn!(locale, s / HOUR, "{n} hour ago", "{n} hours ago"),
        s if s < 7 * DAY => trn!(locale, s / DAY, "{n} day ago", "{n} days ago"),
        s if s < 30 * DAY => trn!(locale, s / (7 * DAY), "{n} week ago", "{n} weeks ago"),
        s if s < 365 * DAY => trn!(locale, s / (30 * DAY), "{n} month ago", "{n} months ago"),
        s => trn!(locale, s / (365 * DAY), "{n} year ago", "{n} years ago"),
    }
}

/// `template` with the commit's fields: `${authorName}`, `${authorDateAgo}`, `${subject}`,
/// `${hash}`, and VS Code's `${hashShort}`, `${authorEmail}`. A name it does not know stays as
/// written.
pub fn fill(template: &str, commit: &BlameCommit, now: SystemTime, locale: Locale) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find("${") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        match &after[..close] {
            "authorName" => out.push_str(&commit.author_name),
            "authorEmail" => out.push_str(&commit.author_email),
            "authorDateAgo" => out.push_str(&ago(commit.author_time, now, locale)),
            "subject" => out.push_str(&commit.summary),
            "hash" => out.push_str(&commit.oid),
            "hashShort" => out.push_str(commit.short_oid()),
            other => {
                out.push_str("${");
                out.push_str(other);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// What a line's note or info bar item says with `template`.
pub fn line_text(line: &LineBlame, template: &str, now: SystemTime, locale: Locale) -> String {
    match line {
        LineBlame::Committed(commit) => fill(template, commit, now, locale),
        LineBlame::Uncommitted => tr!(locale, "You, not committed yet").to_owned(),
    }
}

/// `2026-11-19 13:41` in `locale`: "November 19, 2026 at 1:41 PM",
/// «19 ноября 2026 г., 13:41».
pub fn long_date(date: &str, locale: Locale) -> Option<String> {
    let (day, time) = date.trim().split_once(' ')?;
    let mut parts = day.split('-').map(str::parse::<u32>);
    let (year, month, day) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    let (hour, minute) = time.split_once(':')?;
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    if !(1..=12).contains(&month) || day == 0 || day > 31 || hour > 23 || minute > 59 {
        return None;
    }
    match locale {
        Locale::Ru => {
            const MONTHS: [&str; 12] = [
                "января",
                "февраля",
                "марта",
                "апреля",
                "мая",
                "июня",
                "июля",
                "августа",
                "сентября",
                "октября",
                "ноября",
                "декабря",
            ];
            let month = MONTHS[(month - 1) as usize];
            Some(format!("{day} {month} {year} г., {hour}:{minute:02}"))
        }
        Locale::En => {
            const MONTHS: [&str; 12] = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ];
            let month = MONTHS[(month - 1) as usize];
            let (clock, half) = match hour {
                0 => (12, "AM"),
                1..=11 => (hour, "AM"),
                12 => (12, "PM"),
                _ => (hour - 12, "PM"),
            };
            Some(format!(
                "{month} {day}, {year} at {clock}:{minute:02} {half}"
            ))
        }
    }
}

// ----- the card -----

/// What Open Commit does: opens the commit's details in the card's window.
pub type OpenCommit = Rc<dyn Fn(&mut Window, &mut App)>;

/// The gap between the info bar and a card opened from it.
const CARD_GAP_ABOVE: f32 = 6.;

/// How much empty room under a card keeps it clear of an info bar item whose top is
/// at `item_top`, for a pointer at `pointer_y`. GPUI opens a card that does not fit below
/// the pointer so that it ends 1 px above the pointer; the room moves it up past the bar.
pub fn room_below_card(item_top: Pixels, pointer_y: Pixels) -> Pixels {
    (pointer_y - px(1.) - (item_top - px(CARD_GAP_ABOVE))).max(px(0.))
}

/// A card with empty room under it (see [`room_below_card`]). The room is part of the
/// card, so the pointer can move from the item onto the card.
pub struct AboveTheBar {
    room: Pixels,
    card: AnyView,
}

impl AboveTheBar {
    /// `card` with `room` under it.
    pub fn new(card: AnyView, room: Pixels) -> Self {
        Self { room, card }
    }
}

impl Render for AboveTheBar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pb(self.room).child(self.card.clone())
    }
}

/// The card under the pointer: the author and e-mail, the date, the short id with a
/// copy button, the whole message, and Open Commit.
pub struct BlameCard {
    commit: Arc<BlameCommit>,
    details: Option<Arc<CommitDetails>>,
    copied: bool,
    open: OpenCommit,
    /// Opens the file's history.
    history: Option<OpenCommit>,
    _load: Option<Task<()>>,
}

impl BlameCard {
    /// A card for `commit` of `repo`; its whole message is read in the background.
    /// `open` opens the commit's details.
    pub fn new(
        repo: Option<Arc<Repository>>,
        commit: Arc<BlameCommit>,
        open: OpenCommit,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = repo.map(|repo| {
            let oid = commit.oid.clone();
            let read = cx.background_spawn(async move { repo.commit_details(&oid) });
            cx.spawn(async move |this, cx| {
                let Ok(details) = read.await else {
                    return;
                };
                this.update(cx, |this, cx| {
                    this.details = Some(Arc::new(details));
                    cx.notify();
                })
                .ok();
            })
        });
        Self {
            commit,
            details: None,
            copied: false,
            open,
            history: None,
            _load: load,
        }
    }

    /// Adds "File History": `open` shows the Git tool's History filtered to the file.
    pub fn with_file_history(mut self, open: OpenCommit) -> Self {
        self.history = Some(open);
        self
    }

    /// Opens the file's history, as File History does.
    pub fn open_file_history(&self, window: &mut Window, cx: &mut App) {
        if let Some(history) = &self.history {
            history(window, cx)
        }
    }

    /// The commit it shows.
    pub fn commit(&self) -> &Arc<BlameCommit> {
        &self.commit
    }

    /// The message's first line.
    fn subject(&self) -> String {
        match &self.details {
            Some(details) => details.info.summary.clone(),
            None => self.commit.summary.clone(),
        }
    }

    /// The whole message, once read (else the subject).
    pub fn message(&self) -> String {
        match &self.details {
            Some(details) => {
                let body = details.body().trim();
                if body.is_empty() {
                    details.info.summary.clone()
                } else {
                    format!("{}\n\n{body}", details.info.summary)
                }
            }
            None => self.commit.summary.clone(),
        }
    }

    /// The date it shows, in `locale` (once the commit is read).
    pub fn date(&self, locale: Locale) -> Option<String> {
        let details = self.details.as_ref()?;
        long_date(&details.info.date, locale)
    }

    /// Copies the full id, as the copy button does.
    pub fn copy_id(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.commit.oid.clone()));
        self.copied = true;
        cx.notify();
    }

    /// Opens the commit's details, as Open Commit does.
    pub fn open_commit(&self, window: &mut Window, cx: &mut App) {
        (self.open)(window, cx)
    }
}

/// Width of the card: the message wraps the same on every frame.
const CARD_WIDTH: f32 = 380.;

impl Render for BlameCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = glint_ui::locale(cx);
        let ago = ago(self.commit.author_time, SystemTime::now(), locale);
        let when = match self.date(locale) {
            Some(date) => format!("{ago} ({date})"),
            None => ago,
        };
        let author = if self.commit.author_email.is_empty() {
            self.commit.author_name.clone()
        } else {
            format!("{} <{}>", self.commit.author_name, self.commit.author_email)
        };
        let body = self
            .details
            .as_ref()
            .map(|details| details.body().trim())
            .filter(|body| !body.is_empty())
            .map(lines_shown);
        let open = glint_ui::style::keeps_focus(
            Button::new("blame-card-open")
                .ghost()
                .xsmall()
                .label(tr!(locale, "Open Commit"))
                .on_click(cx.listener(|this, _, window, cx| this.open_commit(window, cx))),
        )
        .debug_selector(|| "blame-card-open".into());
        let card = CommitCardFrame::new(
            "blame-card",
            px(CARD_WIDTH),
            author,
            when,
            self.subject(),
            self.commit.short_oid().to_string(),
            cx.listener(|this, _, _, cx| this.copy_id(cx)),
        )
        .body(body)
        .copied(self.copied)
        .action(open)
        .when(self.history.is_some(), |card| {
            card.action(
                glint_ui::style::keeps_focus(
                    Button::new("blame-card-history")
                        .ghost()
                        .xsmall()
                        .label(tr!(locale, "File History"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_file_history(window, cx)),
                        ),
                )
                .debug_selector(|| "blame-card-history".into()),
            )
        });
        // A press on the card is the card's alone: it lies over the text and its caret.
        div().occlude().child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit() -> BlameCommit {
        BlameCommit {
            oid: "0123456789abcdef0123456789abcdef01234567".into(),
            author_name: "Ada Lovelace".into(),
            author_email: "ada@example.invalid".into(),
            author_time: 1_000_000,
            summary: "Editor: soft wrap".into(),
        }
    }

    #[test]
    fn templates_take_the_fields() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000 + 3 * 86_400 + 60);
        let c = commit();
        assert_eq!(
            fill(
                glint_settings::settings::BLAME_EDITOR_DECORATION_TEMPLATE,
                &c,
                now,
                Locale::En
            ),
            "Editor: soft wrap, Ada Lovelace (3 days ago)"
        );
        assert_eq!(
            fill(
                "${hash} ${hashShort} ${authorEmail} ${nope} ${",
                &c,
                now,
                Locale::En
            ),
            "0123456789abcdef0123456789abcdef01234567 0123456 ada@example.invalid ${nope} ${"
        );
        assert_eq!(
            fill("${authorName}, ${authorDateAgo}", &c, now, Locale::Ru),
            "Ada Lovelace, 3 дня назад"
        );
        assert_eq!(
            line_text(&LineBlame::Uncommitted, "${subject}", now, Locale::En),
            "You, not committed yet"
        );
    }

    #[test]
    fn ages_and_dates_read_in_the_locale() {
        let at = |secs: u64| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(ago(100, at(110), Locale::En), "just now");
        assert_eq!(ago(0, at(120), Locale::En), "2 minutes ago");
        assert_eq!(ago(0, at(3_600), Locale::En), "1 hour ago");
        assert_eq!(ago(0, at(86_400 * 10), Locale::En), "1 week ago");
        assert_eq!(ago(0, at(86_400 * 65), Locale::En), "2 months ago");
        assert_eq!(ago(0, at(86_400 * 800), Locale::En), "2 years ago");
        assert_eq!(ago(0, at(86_400 * 800), Locale::Ru), "2 года назад");
        assert_eq!(
            long_date("2026-11-19 13:41", Locale::En).as_deref(),
            Some("November 19, 2026 at 1:41 PM")
        );
        assert_eq!(
            long_date("2026-11-19 13:41", Locale::Ru).as_deref(),
            Some("19 ноября 2026 г., 13:41")
        );
        assert_eq!(long_date("2026-13-19 13:41", Locale::Ru), None);
    }

    #[test]
    fn git_is_asked_about_the_text_as_the_file_has_it() {
        use glint_text::LineEnding::{CrLf, Lf};
        for (line_ending, bom, asked) in [
            (Lf, false, "a\nb\n"),
            (CrLf, false, "a\r\nb\r\n"),
            (CrLf, true, "\u{feff}a\r\nb\r\n"),
        ] {
            let rope = Rope::from("a\nb\n");
            assert_eq!(as_in_the_file(&rope, line_ending, bom), asked);
        }
    }

    /// While git is asked again, the last answer keeps following the edits, and the
    /// answer is moved through the edits made meanwhile.
    #[test]
    fn edits_while_git_is_asked() {
        use glint_project::git::Blame;
        let committed = LineBlame::Committed(Arc::new(commit()));
        let old = Rope::from("a\nb\n");
        let mut state = BlameState {
            wanted: true,
            blame: Some(Blame::from_lines(vec![committed.clone(); 2])),
            rope: old.clone(),
            ..BlameState::default()
        };
        // Git is asked about the text as it is now.
        state.in_flight = Some((old, Vec::new()));
        // A line typed at the top before it answers.
        let typed: Arc<[ChangeSet]> = Arc::from(vec![ChangeSet::insert(0, "new\n")]);
        state.edited(&typed);
        let row = |state: &BlameState, row| state.line(row).map(|l| l.commit().is_some());
        assert_eq!(row(&state, 0), Some(false), "the typed line, at once");
        assert_eq!(row(&state, 1), Some(true), "line a moved down");
        assert_eq!(row(&state, 2), Some(true));
        // The answer describes the text git was asked about; the edit is replayed.
        state.finish(Some(Blame::from_lines(vec![committed; 2])));
        assert_eq!(row(&state, 0), Some(false));
        assert_eq!(row(&state, 1), Some(true));
        assert_eq!(row(&state, 2), Some(true));
        assert!(state.in_flight.is_none());
    }
}
