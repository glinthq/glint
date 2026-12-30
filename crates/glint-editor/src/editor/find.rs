//! Find / replace: the match state, the find bar overlay (⌘F / ⌥⌘F) and the problems chip.
//!
//! The bar is a shadcn-style card in the editor's top-right column (fleet-ux-spec §2.3: 8px
//! from the right, under the problems widget): a query input with `Aa` / `W` / `.*` toggles,
//! the match count ("3 of 12"), previous / next, close, and a replace row.

use std::ops::Range;
use std::sync::Arc;

use glint_kit::badge::Badge;
use glint_kit::input::Input;
use glint_text::{RopeExt, SearchQuery, SelectionSet};
use glint_ui::IconName;
use gpui_kit::base::input::{Escape, IndentInline, InputEvent, InputState};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, Hsla, InteractiveElement,
    IntoElement, ParentElement, SharedString, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{Autoscroll, Editor};

/// Matches beyond this count are not collected (VS Code's limit).
pub const MAX_FIND_MATCHES: usize = glint_text::MAX_MATCH_SELECTIONS;

/// Width of the find bar (fleet-ux-spec §2.3: 360).
const FIND_BAR_WIDTH: f32 = 360.;

/// Documents up to this size are searched synchronously on each keystroke.
const SYNC_SEARCH_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FindOption {
    Case,
    Word,
    Regex,
}

/// Find state of one view.
#[derive(Default)]
pub(crate) struct FindState {
    pub open: bool,
    pub replace: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub query: String,
    pub query_input: Option<Entity<InputState>>,
    pub replace_input: Option<Entity<InputState>>,
    pub matches: Arc<[Range<usize>]>,
    /// Index of the match equal to the primary selection.
    pub active: Option<usize>,
    pub invalid: bool,
    pub capped: bool,
    /// `(version, query, flags)` the matches were computed for.
    computed_for: Option<(u64, String, (bool, bool, bool))>,
    task: Option<Task<()>>,
    /// Where incremental search starts (the caret when the bar opened).
    pub search_start: usize,
    subscriptions: Vec<Subscription>,
}

impl FindState {
    /// Forces a recomputation at the next refresh.
    pub fn invalidate(&mut self) {
        self.computed_for = None;
    }

    /// The search query, if the pattern is not empty.
    pub fn search_query(&self) -> Option<SearchQuery> {
        (!self.query.is_empty()).then(|| SearchQuery {
            pattern: self.query.clone(),
            is_regex: self.regex,
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
        })
    }

    fn flags(&self) -> (bool, bool, bool) {
        (self.case_sensitive, self.whole_word, self.regex)
    }

    /// Marks the match under the primary selection as the active one.
    pub fn sync_active(&mut self, selections: &SelectionSet) {
        let primary = selections.primary().range();
        let i = self.matches.partition_point(|m| m.start < primary.start);
        self.active = self.matches.get(i).filter(|m| **m == primary).map(|_| i);
    }

    /// "3 of 12", "No results", "Invalid pattern". When the primary selection is not a
    /// match, the count names the match the caret is in or the next one after it
    /// (wrapping), the one ⌘G selects, instead of "? of 12".
    pub fn count_label(&self, caret: usize) -> SharedString {
        if self.invalid {
            return "Invalid".into();
        }
        if self.query.is_empty() {
            return "".into();
        }
        let total = self.matches.len();
        if total == 0 {
            return "No results".into();
        }
        let plus = if self.capped { "+" } else { "" };
        let current = self.active.unwrap_or_else(|| {
            let next = self.matches.partition_point(|m| m.end < caret);
            if next >= total { 0 } else { next }
        });
        format!("{} of {total}{plus}", current + 1).into()
    }
}

impl Editor {
    /// Recomputes the matches for the current query (synchronously for small documents,
    /// on the background executor for large ones).
    pub(crate) fn refresh_find_matches(&mut self, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let version = doc.version();
        let key = (version, self.find.query.clone(), self.find.flags());
        if self.find.computed_for.as_ref() == Some(&key) {
            return;
        }
        self.find.computed_for = Some(key);
        self.find.invalid = false;
        let Some(query) = self.find.search_query() else {
            self.find.matches = Arc::from(Vec::new());
            self.find.active = None;
            self.find.task = None;
            cx.notify();
            return;
        };
        let searcher = match doc.text_editor().searcher(&query) {
            Ok(s) => s,
            Err(_) => {
                self.find.invalid = true;
                self.find.matches = Arc::from(Vec::new());
                self.find.active = None;
                cx.notify();
                return;
            }
        };
        let rope = doc.text().clone();
        if rope.len() <= SYNC_SEARCH_LIMIT {
            let matches = searcher.find_all(&rope, 0..rope.len(), MAX_FIND_MATCHES + 1);
            self.install_matches(matches);
            cx.notify();
            return;
        }
        self.find.task = Some(cx.spawn(async move |this, cx| {
            let matches = cx
                .background_executor()
                .spawn(async move { searcher.find_all(&rope, 0..rope.len(), MAX_FIND_MATCHES + 1) })
                .await;
            this.update(cx, |this, cx| {
                if this.document.read(cx).version() == version {
                    this.install_matches(matches);
                    this.find.task = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn install_matches(&mut self, mut matches: Vec<Range<usize>>) {
        self.find.capped = matches.len() > MAX_FIND_MATCHES;
        matches.truncate(MAX_FIND_MATCHES);
        self.find.matches = matches.into();
        self.find.sync_active(&self.selections);
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.query_input.is_some() {
            return;
        }
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Find"))
        });
        let replace = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Replace"))
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &query,
                window,
                |this, input, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change => {
                        this.find.query = input.read(cx).value().to_string();
                        this.find.invalidate();
                        this.refresh_find_matches(cx);
                        this.incremental_select(cx);
                    }
                    // ⌘Enter is a line break in VS Code's (multi-line) query; the
                    // single-line query ignores it rather than selecting every match
                    // and handing the keyboard to the text (a mass edit by accident).
                    // ⌥Enter (bound in the keymap) selects all matches.
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => {}
                    InputEvent::PressEnter { shift, .. } => this.find_step(!*shift, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&replace, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { secondary, .. } = event {
                    if *secondary {
                        this.replace_all(cx);
                    } else {
                        this.replace_one(cx);
                    }
                }
            }),
        ];
        self.find.query_input = Some(query);
        self.find.replace_input = Some(replace);
        self.find.subscriptions = subscriptions;
    }

    /// ⌘F / ⌥⌘F: opens the bar, seeds the query from the selection or the word at the
    /// caret, focuses and selects the query.
    pub(crate) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let seed = {
            let doc = self.document.read(cx);
            let rope = doc.text();
            let primary = self.selections.primary();
            if !primary.is_empty() {
                let range = primary.range();
                (range.len() <= 512 && rope.row_of(range.start) == rope.row_of(range.end))
                    .then(|| rope.text_in(range))
            } else if !self.find.open {
                doc.text_editor()
                    .word_at(primary.head)
                    .map(|r| rope.text_in(r))
            } else {
                None
            }
        };
        self.find.open = true;
        self.find.replace = replace || (self.find.replace && self.find.open);
        self.find.search_start = self.selections.primary().start();
        if let Some(input) = self.find.query_input.clone() {
            input.update(cx, |state, cx| {
                if let Some(seed) = &seed {
                    state.set_value(seed.clone(), window, cx);
                }
                state.select_all(window, cx);
                state.focus(window, cx);
            });
            self.find.query = input.read(cx).value().to_string();
        }
        self.find.invalidate();
        self.refresh_find_matches(cx);
        cx.notify();
    }

    /// Opens the find bar (with the replace row when `replace`), like ⌘F / ⌥⌘F.
    pub fn show_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(replace, window, cx);
    }

    /// Sets the find query (and the bar's input), selecting the first match after the
    /// caret. Opens the bar when it is closed.
    pub fn set_find_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            self.open_find(false, window, cx);
        }
        if let Some(input) = self.find.query_input.clone() {
            input.update(cx, |state, cx| {
                state.set_value(query.to_string(), window, cx)
            });
        }
        self.find.query = query.to_string();
        self.find.invalidate();
        self.refresh_find_matches(cx);
        self.incremental_select(cx);
    }

    /// The current find query.
    pub fn find_query(&self) -> &str {
        &self.find.query
    }

    /// Closes the bar and returns focus to the text.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.matches = Arc::from(Vec::new());
        self.find.active = None;
        self.find.task = None;
        self.find.invalidate();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn incremental_select(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.find.search_query() else {
            return;
        };
        let start = self.find.search_start;
        let found = {
            let doc = self.document.read(cx);
            doc.text_editor()
                .searcher(&query)
                .ok()
                .and_then(|s| s.find_next(doc.text(), start, true))
        };
        if let Some(m) = found {
            self.select(Some(Autoscroll::Center), cx, |t| {
                t.select_range(m.start, m.end)
            });
        }
    }

    /// ⌘G / ⇧⌘G (Enter / Shift+Enter in the bar): selects the next / previous match.
    pub(crate) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.find.query.is_empty() {
            let word = {
                let doc = self.document.read(cx);
                let primary = self.selections.primary();
                let range = if primary.is_empty() {
                    doc.text_editor().word_at(primary.head)
                } else {
                    Some(primary.range())
                };
                range.map(|r| doc.text().text_in(r))
            };
            match word {
                Some(w) if !w.contains('\n') => self.find.query = w,
                _ => return,
            }
            self.find.invalidate();
        }
        let Some(query) = self.find.search_query() else {
            return;
        };
        self.select(Some(Autoscroll::Center), cx, |t| {
            // No match leaves the selection where it was, which is what the user sees.
            if forward {
                t.find_next(&query).ok();
            } else {
                t.find_prev(&query).ok();
            }
        });
        self.refresh_find_matches(cx);
        self.find.sync_active(&self.selections);
    }

    /// ⌥Enter: selects every match and focuses the text.
    pub(crate) fn select_all_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.find.search_query() else {
            return;
        };
        self.select(Some(Autoscroll::Fit), cx, |t| {
            // No match leaves the selection where it was.
            t.select_all_matches(&query).ok();
        });
        window.focus(&self.focus_handle, cx);
    }

    fn replacement(&self, cx: &Context<Self>) -> String {
        self.find
            .replace_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn replace_one(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.find.search_query() else {
            return;
        };
        let replacement = self.replacement(cx);
        self.edit(false, cx, |t, out| {
            if let Ok(applied) = t.replace_next(&query, &replacement) {
                out.extend(applied);
            }
        });
        self.autoscroll = Some(Autoscroll::Center);
    }

    pub(crate) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.find.search_query() else {
            return;
        };
        let replacement = self.replacement(cx);
        self.edit(false, cx, |t, out| {
            if let Ok(applied) = t.replace_all(&query, &replacement) {
                out.extend(applied);
            }
        });
    }

    pub(crate) fn toggle_find_option(&mut self, option: FindOption, cx: &mut Context<Self>) {
        match option {
            FindOption::Case => self.find.case_sensitive = !self.find.case_sensitive,
            FindOption::Word => self.find.whole_word = !self.find.whole_word,
            FindOption::Regex => self.find.regex = !self.find.regex,
        }
        self.find.invalidate();
        self.refresh_find_matches(cx);
        cx.notify();
    }

    // ---- overlays ------------------------------------------------------------------------

    /// The top-right column: problems chip, then the find bar.
    pub(crate) fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let chip = self.render_problems_chip(cx);
        let has_chip = chip.is_some();
        out.extend(chip);
        if self.find.open {
            // Aligned with the chip (whose 3px background ring sits outside it). With
            // no chip the bar takes its place, 6px below the tab row like the chip.
            let bar = self.render_find_bar(cx);
            out.push(
                div()
                    .pr(px(3.))
                    .when(!has_chip, |this| this.pt(px(3.)))
                    .child(bar)
                    .into_any_element(),
            );
        }
        out
    }

    fn render_problems_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.options.problems_widget {
            return None;
        }
        let (errors, warnings, others) = self.document.read(cx).problem_counts();
        // Nothing to report, nothing shown: a clean file has no badge.
        if errors + warnings + others == 0 {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let group = |icon: IconName, count: usize, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(color)
                .child(glint_ui::icon(icon, px(13.), color))
                .child(count.to_string())
        };
        let chip = Badge::new()
            .secondary()
            .gap(px(8.))
            .when(errors > 0, |c| {
                c.child(group(IconName::CircleX, errors, t.status.error))
            })
            .when(warnings > 0, |c| {
                c.child(group(IconName::TriangleAlert, warnings, t.status.warning))
            })
            .when(others > 0, |c| {
                c.child(group(IconName::Info, others, t.status.info))
            });
        // A ring of the editor background masks the code around the chip, so narrow
        // editors never show text glued to its edges.
        Some(
            div()
                .p(px(3.))
                .rounded(t.radius.md)
                .bg(t.surface.editor)
                .child(div().id("glint-editor-problems").occlude().child(chip))
                .into_any_element(),
        )
    }

    fn render_find_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (Some(query), Some(replace)) = (
            self.find.query_input.clone(),
            self.find.replace_input.clone(),
        ) else {
            return div().into_any_element();
        };
        // The kit's controls as the kit draws them: glint-ui's toggle chip (kit `Toggle`),
        // `IconButton`, and the kit's ghost `Button`, each held so a click leaves the typing in the
        // field.
        let toggle = |id: &'static str, label: &'static str, on: bool, option: FindOption| {
            glint_ui::picker::ToggleChip::new(id, label, on)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_find_option(option, cx)))
        };
        let icon_button = |id: &'static str, icon: IconName| glint_ui::IconButton::new(id, icon);
        let text_button = |id: &'static str, label: &'static str| {
            glint_kit::button::Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
        };
        let count = self.find.count_label(self.selections.primary().head);
        let count_color =
            if self.find.invalid || (!self.find.query.is_empty() && self.find.matches.is_empty()) {
                t.status.error
            } else {
                t.text.muted
            };
        let options = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(toggle(
                "glint-find-case",
                "Aa",
                self.find.case_sensitive,
                FindOption::Case,
            ))
            .child(toggle(
                "glint-find-word",
                "W",
                self.find.whole_word,
                FindOption::Word,
            ))
            .child(toggle(
                "glint-find-regex",
                ".*",
                self.find.regex,
                FindOption::Regex,
            ));
        let find_row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(glint_ui::style::keeps_focus(
                icon_button(
                    "glint-find-expand",
                    if self.find.replace {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.find.replace = !this.find.replace;
                    cx.notify();
                })),
            ))
            .child(
                // The kit's field with its options inside it (shadcn Input Group).
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&query).suffix(options)),
            )
            .child(
                div()
                    .ml(px(4.))
                    .min_w(px(52.))
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(count_color)
                    .whitespace_nowrap()
                    .child(count),
            )
            .child(glint_ui::style::keeps_focus(
                icon_button("glint-find-prev", IconName::ArrowUp)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
            ))
            .child(glint_ui::style::keeps_focus(
                icon_button("glint-find-next", IconName::ArrowDown)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
            ))
            .child(glint_ui::style::keeps_focus(
                icon_button("glint-find-close", IconName::Close)
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            ));
        let replace_row = self.find.replace.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                // Under the find field: past the expand button and the gap after it.
                .pl(t.metrics.icon_button + px(4.))
                .child(div().flex_1().min_w_0().child(Input::new(&replace)))
                .child(glint_ui::style::keeps_focus(
                    text_button("glint-find-replace-one", "Replace")
                        .on_click(cx.listener(|this, _, _, cx| this.replace_one(cx))),
                ))
                .child(glint_ui::style::keeps_focus(
                    text_button("glint-find-replace-all", "All")
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                ))
                .child(div().w(px(24.)).flex_none())
        });
        div()
            .id("glint-find-bar")
            .occlude()
            .w(px(FIND_BAR_WIDTH))
            // Room for the fields' focus ring, which the kit draws outside a field.
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                this.close_find(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                // Tab moves between the find and replace inputs.
                if let (Some(q), Some(r)) = (
                    this.find.query_input.clone(),
                    this.find.replace_input.clone(),
                ) && this.find.replace
                {
                    let target = if q.read(cx).focus_handle(cx).is_focused(window) {
                        r
                    } else {
                        q
                    };
                    target.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.stop_propagation();
            }))
            .child(find_row)
            .children(replace_row)
            .into_any_element()
    }
}
