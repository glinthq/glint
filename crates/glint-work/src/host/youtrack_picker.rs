//! Work: Take from YouTrack…: the issues of `glint.youtrack.query`, newest change first, a page at
//! a time, and what the typed text finds among them. Enter makes a task of an issue and the picker
//! stays open; Enter on an issue that is in Work opens its task; ⌘Enter takes every issue listed
//! that is not in Work yet.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use glint_kit::button::Button;
use glint_kit::link::Link;
use glint_l10n::{Locale, tr};
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_youtrack::{Error, IssueRow, PAGE, is_issue_id};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Task, WeakEntity, Window, div, px,
};

use super::work_asks::*;
use crate::youtrack::{Connection, Failure, Remedy, apart};

/// How long typing pauses before the server is asked.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

/// How long a request runs before the spinner shows.
const SPINNER_DELAY: Duration = Duration::from_millis(300);

/// The [`PickerDelegate`] of Take from YouTrack….
pub struct YouTrackPicker<W> {
    workspace: WeakEntity<W>,
    /// The Work host the issues go to.
    work_id: u64,
    connection: Connection,
    /// `glint.youtrack.query`.
    query: String,
    typed: String,
    rows: Vec<IssueRow>,
    selected: usize,
    /// The rows are of an older text: its answer has not come yet.
    reading: bool,
    /// The request runs long enough to say so.
    slow: bool,
    /// The last page came.
    end: bool,
    /// The next page was asked for.
    more: Cell<bool>,
    next_page: Option<Task<()>>,
    failure: Option<Failure>,
    /// The issues the last Enter or ⌘Enter could not take, by id.
    not_taken: Vec<(String, Failure)>,
    /// Enter came while the issue of a pasted id or link is being read: it is meant for it.
    enter_waits: bool,
    /// The issues in Work, by their database id.
    in_work: HashMap<String, u32>,
    /// The issues being taken.
    taking: HashSet<String>,
    locale: Locale,
}

impl<W: WorkWindow> YouTrackPicker<W> {
    pub(super) fn new(
        workspace: WeakEntity<W>,
        work_id: u64,
        connection: Connection,
        query: String,
        in_work: HashMap<String, u32>,
        locale: Locale,
    ) -> Self {
        Self {
            workspace,
            work_id,
            connection,
            query,
            typed: String::new(),
            rows: Vec::new(),
            selected: 0,
            reading: true,
            slow: false,
            end: false,
            more: Cell::new(false),
            next_page: None,
            failure: None,
            not_taken: Vec::new(),
            enter_waits: false,
            in_work,
            taking: HashSet::new(),
            locale,
        }
    }

    /// The Work host the issues go to.
    pub(super) fn work_id(&self) -> u64 {
        self.work_id
    }

    /// The rows as drawn (tests): the id, the title and the words at the right.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| format!("{} {} | {}", row.id, row.title, self.trailing(row)))
            .collect()
    }

    /// Whether the answer to the typed text has not come yet.
    pub fn is_reading(&self) -> bool {
        self.reading
    }

    /// The line of the failure, when there is one.
    pub fn failure_text(&self) -> Option<String> {
        let mut lines: Vec<String> = Vec::new();
        lines.extend(self.failure.as_ref().map(|why| why.text(self.locale)));
        // Issues that failed for one reason share a line.
        let mut reasons: Vec<(String, Vec<&str>)> = Vec::new();
        for (id, why) in &self.not_taken {
            let why = why.text(self.locale);
            match reasons.iter_mut().find(|(known, _)| *known == why) {
                Some((_, ids)) => ids.push(id),
                None => reasons.push((why, vec![id])),
            }
        }
        lines.extend(reasons.into_iter().map(|(why, ids)| {
            tr!(
                self.locale,
                "Could not take {id}: {why}",
                id = ids.join(", "),
                why = why
            )
        }));
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// The tasks that have issues, as last read from the disk.
    pub(super) fn set_in_work(&mut self, tasks: HashMap<String, u32>) {
        // One taken a moment ago may not be read yet.
        self.in_work.extend(tasks);
    }

    /// An issue became the task `number`, or was one already.
    pub(super) fn taken(&mut self, entity: &str, number: u32) {
        self.taking.remove(entity);
        self.in_work.insert(entity.to_owned(), number);
    }

    /// The issue could not be taken.
    pub(super) fn not_taken(&mut self, row: &IssueRow, why: Failure) {
        self.taking.remove(&row.entity);
        if why.is_of_one_issue() {
            self.not_taken.push((row.id.clone(), why));
        } else {
            self.failure = Some(why);
        }
    }

    /// Nothing can be asked: there is no server to ask any more.
    pub(super) fn no_connection(&mut self, rows: &[IssueRow]) {
        self.given_up(rows);
        self.failure = Some(Failure::NoToken);
    }

    /// These issues are not going to be taken after all.
    pub(super) fn given_up(&mut self, rows: &[IssueRow]) {
        for row in rows {
            self.taking.remove(&row.entity);
        }
    }

    /// The issues ⌘Enter takes.
    fn free(&self) -> Vec<IssueRow> {
        if self.reading {
            return Vec::new();
        }
        self.rows
            .iter()
            .filter(|row| {
                !self.in_work.contains_key(&row.entity) && !self.taking.contains(&row.entity)
            })
            .cloned()
            .collect()
    }

    fn trailing(&self, row: &IssueRow) -> String {
        if let Some(number) = self.in_work.get(&row.entity) {
            return tr!(
                self.locale,
                "in Work · {number}",
                number = glint_tasks::format_number(*number)
            );
        }
        if self.taking.contains(&row.entity) {
            return tr!(self.locale, "taking…").into();
        }
        let words: Vec<&str> = [&row.state, &row.priority]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        words.join(" · ")
    }

    fn take(&mut self, rows: Vec<IssueRow>, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if rows.is_empty() {
            return;
        }
        // The line of a next page that did not come stays, with its Try Again.
        if !self.more.get() {
            self.failure = None;
        }
        self.not_taken.clear();
        self.taking
            .extend(rows.iter().map(|row| row.entity.clone()));
        let (workspace, work_id) = (self.workspace.clone(), self.work_id);
        window.defer(cx, move |_, cx| {
            workspace
                .update(cx, |workspace, cx| workspace.take_issues(work_id, rows, cx))
                .ok();
        });
        cx.notify();
    }

    /// Takes in a page: the first replaces what is listed.
    fn page(&mut self, first: bool, page: Result<Vec<IssueRow>, Failure>) {
        self.slow = false;
        if first {
            self.reading = false;
            self.rows.clear();
            self.selected = 0;
        }
        match page {
            Ok(rows) => {
                self.end = rows.len() < PAGE;
                // An issue changed meanwhile moves between the pages.
                for row in rows {
                    if !self.rows.iter().any(|known| known.entity == row.entity) {
                        self.rows.push(row);
                    }
                }
                self.failure = None;
                self.more.set(false);
            }
            // `more` stays set, so that drawing the last row does not ask again and again.
            Err(why) => {
                self.failure = Some(why);
            }
        }
    }

    fn read_more(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let (connection, query) = (self.connection.clone(), self.query.clone());
        let (typed, skip) = (self.typed.clone(), self.rows.len());
        self.next_page = Some(cx.spawn_in(window, async move |picker, cx| {
            let page = apart(move || Ok(connection.client()?.issues(&query, &typed, skip)?)).await;
            picker
                .update_in(cx, |picker, window, cx| {
                    picker.delegate.page(false, page);
                    picker.matches_updated(window, cx);
                })
                .ok();
        }));
    }

    /// The issue the typed text names: an id, or a link to one of this server's.
    fn typed_issue(&self) -> Option<String> {
        let link = self.connection.address().issue_of_link(&self.typed);
        link.or_else(|| is_issue_id(&self.typed).then(|| self.typed.clone()))
    }

    fn connect(&self, window: &mut Window, cx: &mut App) {
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.open_youtrack_form(true, window, cx)
                })
                .ok();
        });
    }

    fn open_query_setting(&self, window: &mut Window, cx: &mut App) {
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.close_youtrack_picker(window, cx);
                    workspace.open_youtrack_query(window, cx)
                })
                .ok();
        });
    }
}

impl<W: WorkWindow> PickerDelegate for YouTrackPicker<W> {
    fn placeholder(&self) -> SharedString {
        tr!(
            self.locale,
            "Search your YouTrack issues, or paste an id or a link"
        )
        .into()
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let typed = typed.trim().to_owned();
        let pause = !typed.is_empty() || !self.typed.is_empty();
        if self.typed != typed {
            self.not_taken.clear();
        }
        self.typed.clone_from(&typed);
        self.enter_waits = false;
        self.reading = true;
        self.slow = false;
        self.end = false;
        self.next_page = None;
        self.more.set(false);
        let (connection, query) = (self.connection.clone(), self.query.clone());
        let id = self.typed_issue();
        cx.spawn_in(window, async move |picker, cx| {
            if pause {
                cx.background_executor().timer(SEARCH_DELAY).await;
            }
            // Dropped with this search, so an answer that came in time shows no spinner.
            let _slow = cx.spawn({
                let picker = picker.clone();
                async move |cx| {
                    cx.background_executor().timer(SPINNER_DELAY).await;
                    picker
                        .update(cx, |picker, cx| {
                            picker.delegate.slow = picker.delegate.reading;
                            cx.notify();
                        })
                        .ok();
                }
            });
            let page = apart(move || {
                let client = connection.client()?;
                // An id or a link finds its issue whoever has it; text that only looks like
                // an id is searched for.
                if let Some(id) = id {
                    match client.issue_row(&id) {
                        Ok(row) => return Ok((vec![row], true)),
                        Err(Error::NoIssue { .. }) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok((client.issues(&query, &typed, 0)?, false))
            })
            .await;
            picker
                .update_in(cx, |picker, window, cx| {
                    let meant = page.as_ref().is_ok_and(|(_, by_id)| *by_id);
                    picker.delegate.page(true, page.map(|(rows, _)| rows));
                    picker.matches_updated(window, cx);
                    if std::mem::take(&mut picker.delegate.enter_waits) && meant {
                        picker.confirm(false, window, cx);
                    }
                })
                .ok();
        })
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        if ix + 1 == self.rows.len() && !self.end && !self.reading && !self.more.replace(true) {
            cx.defer_in(window, |picker, window, cx| {
                picker.delegate.read_more(window, cx)
            });
        }
        let t = glint_theme::theme(cx);
        let id = div()
            .flex_none()
            // The titles of ids of one length or nearly start in one column.
            .min_w(px(52.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(row.id.clone());
        PickerRow::new(HighlightedLabel::new(row.title.clone(), Vec::new()))
            .leading(id)
            .selected(selected)
            .trailing_text(self.trailing(row))
            .into_any_element()
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        // The rows drawn answer an older text: the one meant may not be among them. A pasted
        // id or link names its issue, so Enter waits for that one.
        if self.reading {
            if !secondary {
                self.confirm_without_rows(window, cx);
            }
            return;
        }
        if secondary {
            let free = self.free();
            return self.take(free, window, cx);
        }
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        if let Some(&number) = self.in_work.get(&row.entity) {
            cx.emit(DismissEvent);
            let workspace = self.workspace.clone();
            window.defer(cx, move |window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.open_task_of_issue(number, window, cx)
                    })
                    .ok();
            });
            return;
        }
        if !self.taking.contains(&row.entity) {
            self.take(vec![row], window, cx);
        }
    }

    fn confirm_without_rows(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.enter_waits = self.reading && self.typed_issue().is_some();
    }

    fn render_input_suffix(
        &self,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        let t = glint_theme::theme(cx);
        self.slow
            .then(|| glint_ui::spinner(px(13.), t.text.faint, cx))
    }

    fn render_filters(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let line = div()
            .debug_selector(|| "youtrack-picker-line".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(18.))
            .py(px(8.))
            .text_size(t.font.ui_size);
        let words = |text: String| div().flex_1().min_w_0().whitespace_normal().child(text);
        if let Some(text) = self.failure_text() {
            let remedy = self.failure.as_ref().and_then(Failure::remedy);
            let button = remedy.map(|remedy| {
                let button = Button::new("youtrack-picker-remedy").outline().small();
                match remedy {
                    Remedy::Connect => button.label(tr!(self.locale, "Connect…")).on_click(
                        cx.listener(|picker, _, window, cx| picker.delegate.connect(window, cx)),
                    ),
                    Remedy::Query => button.label("glint.youtrack.query").on_click(cx.listener(
                        |picker, _, window, cx| picker.delegate.open_query_setting(window, cx),
                    )),
                    Remedy::Retry => {
                        button
                            .label(tr!(self.locale, "Try Again"))
                            .on_click(cx.listener(|picker, _, window, cx| {
                                picker.delegate.failure = None;
                                picker.refresh(window, cx)
                            }))
                    }
                }
            });
            return Some(
                line.text_color(t.text.secondary)
                    .child(glint_ui::icon(
                        glint_ui::IconName::CircleAlert,
                        px(14.),
                        t.status.error,
                    ))
                    .child(words(text))
                    .children(button.map(|button| div().flex_none().child(button)))
                    .into_any_element(),
            );
        }
        if self.rows.is_empty() && !self.reading {
            return Some(
                line.flex_wrap()
                    .text_color(t.text.muted)
                    .child(if self.typed.is_empty() {
                        SharedString::from(tr!(self.locale, "No issues match"))
                    } else {
                        tr!(
                            self.locale,
                            "No issues match “{text}” in",
                            text = self.typed
                        )
                        .into()
                    })
                    .child(
                        Link::new("youtrack-picker-query")
                            .inline(true)
                            .debug_selector(|| "youtrack-picker-query".into())
                            .child(self.query.clone())
                            .on_click(cx.listener(|picker, _, window, cx| {
                                picker.delegate.open_query_setting(window, cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let mut hints = Vec::new();
        if let Some(row) = self.rows.get(self.selected).filter(|_| !self.reading) {
            let label = if self.in_work.contains_key(&row.entity) {
                tr!(self.locale, "open its task")
            } else {
                tr!(self.locale, "take")
            };
            hints.push(KeyHint::new("enter", label));
        }
        let free = self.free().len();
        if free > 0 {
            hints.push(KeyHint::new(
                "secondary-enter",
                tr!(self.locale, "take all {count}", count = free),
            ));
        }
        hints
    }

    fn empty_text(&self) -> SharedString {
        if self.reading {
            tr!(self.locale, "Reading your issues…").into()
        } else {
            // The line under the field says it.
            SharedString::default()
        }
    }
}
