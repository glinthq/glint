//! The branch picker: VS Code's "Select a branch or tag to checkout" in Glint's popup
//! (title-bar branch, `glint.showBranches`, `git.checkout`).
//!
//! - **Checkout** (the start): Create new branch…, Create new branch from…, Checkout
//!   detached…, then local branches, remote branches and tags, newest commit first,
//!   each with its age, author and last commit. Typing filters (fuzzy); a name that is
//!   not a local branch also offers "Create branch 'name'". ↵ switches to the branch (a
//!   remote one through a local tracking branch; a tag checks out detached).
//! - **From** / **Detached**: pick the ref to branch from / to check out detached.
//! - **Name**: type the new branch's name; ↵ creates it and switches to it.
//!
//! - **History**: which branches the Git tool's History shows (its branch button):
//!   Auto, All, or one branch or tag.
//!
//! Backspace in an empty query goes back to the start. Confirming dismisses the popup
//! and hands a [`BranchOutcome`] to the workspace, which runs git in the background.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use glint_project::fuzzy_match_paths;
use glint_project::git::{GitError, GitRef, LogScope, RefKind, Repository};
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, DismissEvent, IntoElement, ParentElement,
    SharedString, Styled, Task, Window, div, px,
};

/// What confirming the branch picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchOutcome {
    /// Switch to this branch (a remote one through a local tracking branch) or check
    /// out this tag detached.
    Switch(GitRef),
    /// Create `name` at `from` (HEAD when `None`) and switch to it.
    Create {
        /// The new branch.
        name: String,
        /// Where it starts.
        from: Option<String>,
    },
    /// Check out `rev` without a branch.
    Detach(String),
    /// Show these commits in the Git tool's History.
    History(LogScope),
}

/// What does the branch picker's pick, in the window that opened it.
pub type ApplyBranch = Rc<dyn Fn(BranchOutcome, &mut Window, &mut App)>;

/// Does what `outcome` asks on `repo`: git work, for a background thread. History's
/// branches are the Git tool's own, so there is nothing to do for them.
pub fn run_outcome(repo: &Repository, outcome: &BranchOutcome) -> Result<(), GitError> {
    match outcome {
        BranchOutcome::Switch(r) => match r.kind {
            RefKind::Local => repo.switch_branch(&r.name),
            RefKind::Remote => repo.switch_to_remote_branch(r).map(drop),
            RefKind::Tag => repo.checkout_detached(&r.name),
        },
        BranchOutcome::Create { name, from } => repo.create_branch(name, from.as_deref()),
        BranchOutcome::Detach(rev) => repo.checkout_detached(rev),
        BranchOutcome::History(_) => Ok(()),
    }
}

/// The error notice's title when `outcome` failed; `None` for History's branches, which
/// run nothing.
pub fn failure_title(outcome: &BranchOutcome) -> Option<String> {
    Some(match outcome {
        BranchOutcome::Switch(r) if r.kind == RefKind::Tag => {
            format!("Cannot check out {}", r.name)
        }
        BranchOutcome::Switch(r) => format!("Cannot switch to {}", r.name),
        BranchOutcome::Create { name, .. } => format!("Cannot create branch {name}"),
        BranchOutcome::Detach(rev) => format!("Cannot check out {rev}"),
        BranchOutcome::History(_) => return None,
    })
}

/// Where the picker starts: the checkout list, or right at one of its actions (the
/// `git.branch`, `git.branchFrom` and `git.checkoutDetached` commands).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchStart {
    /// Branches and tags to check out.
    Checkout,
    /// The new branch's name (from HEAD).
    Create,
    /// The ref a new branch starts from.
    CreateFrom,
    /// The ref to check out detached.
    Detached,
    /// The branches the Git tool's History shows.
    History,
}

/// Which list the picker shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    Checkout,
    /// Picking the ref a new branch starts from.
    From,
    /// Picking the ref to check out detached.
    Detached,
    /// Typing the new branch's name.
    Name {
        from: Option<String>,
    },
    /// Picking the branches History shows.
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Create,
    CreateFrom,
    Detach,
    /// History: what is checked out, its upstream, the remote's default branch.
    HistoryAuto,
    /// History: every branch and tag.
    HistoryAll,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::Create => "Create new branch…",
            Action::CreateFrom => "Create new branch from…",
            Action::Detach => "Checkout detached…",
            Action::HistoryAuto => "Auto",
            Action::HistoryAll => "All",
        }
    }

    /// What a History choice shows.
    fn detail(self) -> Option<&'static str> {
        match self {
            Action::HistoryAuto => {
                Some("the checked-out branch, its upstream and the remote's default branch")
            }
            Action::HistoryAll => Some("every branch and tag"),
            _ => None,
        }
    }

    fn icon(self) -> IconName {
        match self {
            Action::Create => IconName::Plus,
            Action::CreateFrom => IconName::GitBranchPlus,
            Action::Detach => IconName::Unplug,
            Action::HistoryAuto => IconName::Target,
            Action::HistoryAll => IconName::Layers,
        }
    }
}

#[derive(Clone, Debug)]
enum Row {
    Heading(SharedString),
    Action(Action, Vec<Range<usize>>),
    /// "Create branch 'name'" (from the query).
    Create {
        name: String,
        from: Option<String>,
    },
    /// A message that cannot be confirmed (an invalid name, a hint).
    Note(SharedString),
    Ref {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
}

/// The [`PickerDelegate`] of the branch picker.
pub struct BranchPicker {
    apply: Option<ApplyBranch>,
    refs: Arc<Vec<GitRef>>,
    loading: bool,
    stage: Stage,
    rows: Vec<Row>,
    selected: usize,
    now: SystemTime,
    /// What History shows now (its row says so).
    shown: Option<LogScope>,
}

/// Why `name` cannot be a branch name (git's `check-ref-format` rules), if it cannot.
pub fn invalid_branch_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("the name is empty");
    }
    if name.starts_with('-') {
        return Some("it starts with '-'");
    }
    if name.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Some("it contains a space");
    }
    if name.contains(['~', '^', ':', '?', '*', '[', '\\']) {
        return Some("it contains one of ~ ^ : ? * [ \\");
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") || name == "@" {
        return Some("it contains '..', '@{' or '//'");
    }
    if name.starts_with('/') || name.ends_with('/') || name.ends_with('.') {
        return Some("it starts or ends with '/' or ends with '.'");
    }
    if name
        .split('/')
        .any(|part| part.starts_with('.') || part.ends_with(".lock"))
    {
        return Some("a part starts with '.' or ends with '.lock'");
    }
    None
}

/// Refs matching `query` (all, newest first, for an empty one) with highlight ranges,
/// grouped by kind (local, remote, tags) and in fuzzy order inside a group.
fn match_refs(refs: &[GitRef], query: &str) -> Vec<(usize, Vec<Range<usize>>)> {
    if query.is_empty() {
        return (0..refs.len()).map(|ix| (ix, Vec::new())).collect();
    }
    // Names back to their refs (a name may appear twice: a branch and a tag).
    let mut by_name: std::collections::HashMap<&str, Vec<usize>> =
        std::collections::HashMap::with_capacity(refs.len());
    for (ix, r) in refs.iter().enumerate().rev() {
        by_name.entry(r.name.as_str()).or_default().push(ix);
    }
    let mut matched: Vec<(usize, Vec<Range<usize>>)> =
        fuzzy_match_paths(refs.iter().map(|r| r.name.as_str()), query, MATCH_LIMIT)
            .into_iter()
            .filter_map(|m| {
                let ix = by_name.get_mut(&*m.path)?.pop()?;
                Some((ix, m.highlight_ranges()))
            })
            .collect();
    matched.sort_by_key(|(ix, _)| refs[*ix].kind as u8);
    matched
}

/// Most matches shown for a query.
const MATCH_LIMIT: usize = 200;

/// Up to this many refs, a query is matched on the spot (under 2 ms); beyond, on a
/// background thread so typing never waits (50 000 refs take up to 16 ms).
const SYNC_REFS: usize = 2_000;

impl BranchPicker {
    /// A picker starting at `start`, what it picks done by `apply`; the refs arrive with
    /// [`Self::set_refs`].
    pub fn new(apply: Option<ApplyBranch>, start: BranchStart) -> Self {
        let stage = match start {
            BranchStart::Checkout => Stage::Checkout,
            BranchStart::Create => Stage::Name { from: None },
            BranchStart::CreateFrom => Stage::From,
            BranchStart::Detached => Stage::Detached,
            BranchStart::History => Stage::History,
        };
        let mut picker = Self {
            apply,
            refs: Arc::new(Vec::new()),
            loading: true,
            stage,
            rows: Vec::new(),
            selected: 0,
            now: SystemTime::now(),
            shown: None,
        };
        picker.rebuild("");
        picker
    }

    /// What History shows now: its row is marked.
    pub fn showing(mut self, scope: LogScope) -> Self {
        self.shown = Some(scope);
        self
    }

    /// The repository's branches and tags (from `Repository::refs`).
    pub fn set_refs(&mut self, refs: Vec<GitRef>) {
        self.refs = Arc::new(refs);
        self.loading = false;
    }

    /// The labels of the rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(h) => format!("# {h}"),
                Row::Action(a, _) => a.label().to_string(),
                Row::Create { name, from } => match from {
                    Some(from) => format!("Create branch '{name}' from {from}"),
                    None => format!("Create branch '{name}'"),
                },
                Row::Note(note) => format!("! {note}"),
                Row::Ref { ix, .. } => self.refs[*ix].name.clone(),
            })
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        self.rebuild_with(query, None);
    }

    /// Rebuilds the rows for `query`; `matched` are the refs matching it when they were
    /// computed in the background (see [`SYNC_REFS`]).
    fn rebuild_with(&mut self, query: &str, matched: Option<Vec<(usize, Vec<Range<usize>>)>>) {
        let query = query.trim();
        let mut rows = Vec::new();
        match &self.stage {
            Stage::Name { from } => {
                rows.push(match invalid_branch_name(query) {
                    _ if query.is_empty() => Row::Note("Type a name for the new branch".into()),
                    Some(why) => Row::Note(format!("Not a valid branch name: {why}").into()),
                    None if self.local_exists(query) => {
                        Row::Note(format!("A branch named '{query}' already exists").into())
                    }
                    None => Row::Create {
                        name: query.to_string(),
                        from: from.clone(),
                    },
                });
            }
            stage => {
                let checkout = *stage == Stage::Checkout;
                if *stage == Stage::History {
                    // The two that are no branch; typing their name finds them.
                    let lower = query.to_lowercase();
                    for action in [Action::HistoryAuto, Action::HistoryAll] {
                        if action.label().to_lowercase().starts_with(&lower) {
                            let typed = std::iter::once(0..lower.len()).collect();
                            rows.push(Row::Action(action, typed));
                        }
                    }
                }
                if checkout {
                    if query.is_empty() {
                        for action in [Action::Create, Action::CreateFrom, Action::Detach] {
                            rows.push(Row::Action(action, Vec::new()));
                        }
                    } else if invalid_branch_name(query).is_none() && !self.local_exists(query) {
                        rows.push(Row::Create {
                            name: query.to_string(),
                            from: None,
                        });
                    }
                }
                let matched = matched.unwrap_or_else(|| self.matched_refs(query));
                for (kind, heading) in [
                    (RefKind::Local, "Branches"),
                    (RefKind::Remote, "Remote branches"),
                    (RefKind::Tag, "Tags"),
                ] {
                    let mut group = matched
                        .iter()
                        .filter(|(ix, _)| self.refs[*ix].kind == kind)
                        .peekable();
                    if group.peek().is_some() {
                        rows.push(Row::Heading(heading.into()));
                        rows.extend(group.map(|(ix, ranges)| Row::Ref {
                            ix: *ix,
                            ranges: ranges.clone(),
                        }));
                    }
                }
            }
        }
        self.rows = rows;
        self.selected = self
            .rows
            .iter()
            .position(|row| !matches!(row, Row::Heading(_) | Row::Note(_)))
            .unwrap_or(0);
    }

    fn local_exists(&self, name: &str) -> bool {
        self.refs
            .iter()
            .any(|r| r.kind == RefKind::Local && r.name == name)
    }

    fn matched_refs(&self, query: &str) -> Vec<(usize, Vec<Range<usize>>)> {
        match_refs(&self.refs, query)
    }

    fn go_to(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.stage = stage;
        cx.defer_in(window, |picker, window, cx| {
            picker.set_query("", window, cx)
        });
    }

    fn finish(
        &mut self,
        outcome: BranchOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        cx.emit(DismissEvent);
        if let Some(apply) = self.apply.clone() {
            window.defer(cx, move |window, cx| apply(outcome, window, cx));
        }
    }

    fn age(&self, time: i64) -> String {
        let age = glint_tools::common::format_since_unix(self.now, time);
        if age == "now" {
            "just now".into()
        } else {
            format!("{age} ago")
        }
    }
}

impl PickerDelegate for BranchPicker {
    fn placeholder(&self) -> SharedString {
        match &self.stage {
            Stage::History => "Select the branches History shows".into(),
            Stage::Checkout => "Select a branch or tag to checkout".into(),
            Stage::From => "Select a ref to create the new branch from".into(),
            Stage::Detached => "Select a ref to checkout in detached mode".into(),
            Stage::Name { from: Some(from) } => {
                format!("New branch name (from {from}), ↵ to create").into()
            }
            Stage::Name { from: None } => "New branch name, ↵ to create".into(),
        }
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
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let text = query.trim().to_string();
        let lists_refs = !matches!(self.stage, Stage::Name { .. });
        if !lists_refs || text.is_empty() || self.refs.len() <= SYNC_REFS {
            self.rebuild(query);
            return Task::ready(());
        }
        // A newer query replaces this task, which drops (cancels) it.
        let refs = self.refs.clone();
        let matching = cx.background_spawn(async move { match_refs(&refs, &text) });
        let query = query.to_string();
        cx.spawn_in(window, async move |picker, cx| {
            let matched = matching.await;
            picker
                .update_in(cx, |picker, window, cx| {
                    picker.delegate.rebuild_with(&query, Some(matched));
                    picker.matches_updated(window, cx);
                })
                .ok();
        })
    }

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        match self.rows.get(ix)? {
            Row::Heading(heading) => Some(heading.clone()),
            _ => None,
        }
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        match row {
            Row::Heading(_) => div().into_any_element(),
            Row::Action(action, ranges) => {
                let shown = matches!(
                    (action, &self.shown),
                    (Action::HistoryAuto, Some(LogScope::Auto))
                        | (Action::HistoryAll, Some(LogScope::All))
                );
                let mut row = PickerRow::new(HighlightedLabel::new(action.label(), ranges.clone()))
                    .leading(icon(
                        action.icon(),
                        px(14.),
                        if shown {
                            t.accent.primary
                        } else {
                            t.text.primary
                        },
                    ));
                if let Some(detail) = action.detail() {
                    row = row.detail(detail);
                }
                if shown {
                    row = row.selected(selected).trailing_text("shown");
                }
                row.into_any_element()
            }
            Row::Create { name, from } => {
                let label = format!("Create branch '{name}'");
                let row = PickerRow::new(HighlightedLabel::new(label, Vec::new())).leading(icon(
                    IconName::Plus,
                    px(14.),
                    t.accent.primary,
                ));
                match from {
                    Some(from) => row.detail(format!("from {from}")),
                    None => row.detail("from the current HEAD"),
                }
                .into_any_element()
            }
            Row::Note(note) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(t.text.faint)
                .child(icon(IconName::Info, px(14.), t.text.faint))
                .child(note.clone())
                .into_any_element(),
            Row::Ref { ix, ranges } => {
                let r = &self.refs[*ix];
                let glyph = match r.kind {
                    RefKind::Local => IconName::GitBranch,
                    RefKind::Remote => IconName::Cloud,
                    RefKind::Tag => IconName::Tag,
                };
                let detail = match (r.author.is_empty(), r.subject.is_empty()) {
                    (false, false) => format!("{} • {}", r.author, r.subject),
                    (false, true) => r.author.clone(),
                    _ => r.subject.clone(),
                };
                let trailing = if self.stage == Stage::History
                    && self.shown == Some(LogScope::Ref(r.full_name()))
                {
                    "shown".to_string()
                } else if r.is_head {
                    "current".to_string()
                } else {
                    self.age(r.time)
                };
                PickerRow::new(HighlightedLabel::new(r.name.clone(), ranges.clone()))
                    .leading(icon(
                        glyph,
                        px(14.),
                        if r.is_head {
                            t.accent.primary
                        } else {
                            t.text.primary
                        },
                    ))
                    .detail(detail)
                    .selected(selected)
                    .trailing_text(trailing)
                    .into_any_element()
            }
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        match (row, self.stage.clone()) {
            (Row::Heading(_) | Row::Note(_), _) => {}
            (Row::Action(Action::Create, _), _) => {
                self.go_to(Stage::Name { from: None }, window, cx)
            }
            (Row::Action(Action::CreateFrom, _), _) => self.go_to(Stage::From, window, cx),
            (Row::Action(Action::Detach, _), _) => self.go_to(Stage::Detached, window, cx),
            (Row::Action(Action::HistoryAuto, _), _) => {
                self.finish(BranchOutcome::History(LogScope::Auto), window, cx)
            }
            (Row::Action(Action::HistoryAll, _), _) => {
                self.finish(BranchOutcome::History(LogScope::All), window, cx)
            }
            (Row::Ref { ix, .. }, Stage::History) => {
                let scope = LogScope::Ref(self.refs[ix].full_name());
                self.finish(BranchOutcome::History(scope), window, cx)
            }
            (Row::Create { name, from }, _) => {
                self.finish(BranchOutcome::Create { name, from }, window, cx)
            }
            (Row::Ref { ix, .. }, Stage::From) => {
                let from = self.refs[ix].name.clone();
                self.go_to(Stage::Name { from: Some(from) }, window, cx)
            }
            (Row::Ref { ix, .. }, Stage::Detached) => {
                let rev = self.refs[ix].name.clone();
                self.finish(BranchOutcome::Detach(rev), window, cx)
            }
            (Row::Ref { ix, .. }, _) => {
                let r = self.refs[ix].clone();
                if r.is_head {
                    cx.emit(DismissEvent);
                } else {
                    self.finish(BranchOutcome::Switch(r), window, cx)
                }
            }
        }
    }

    fn backspace_on_empty(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        if matches!(self.stage, Stage::Checkout | Stage::History) {
            return false;
        }
        self.go_to(Stage::Checkout, window, cx);
        true
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        match self.stage {
            Stage::Checkout => vec![KeyHint::new("enter", "checkout")],
            Stage::History => vec![KeyHint::new("enter", "show")],
            Stage::From | Stage::Detached => vec![
                KeyHint::new("enter", "select"),
                KeyHint::new("backspace", "back"),
            ],
            Stage::Name { .. } => vec![
                KeyHint::new("enter", "create"),
                KeyHint::new("backspace", "back"),
            ],
        }
    }

    fn empty_text(&self) -> SharedString {
        if self.loading {
            "Loading branches…".into()
        } else {
            "No branch or tag matches".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(name: &str, kind: RefKind, head: bool) -> GitRef {
        GitRef {
            name: name.into(),
            kind,
            short_oid: "abc1234".into(),
            author: "Ann".into(),
            time: 1_700_000_000,
            subject: "Fix".into(),
            is_head: head,
        }
    }

    /// What each step lists for what is typed: a `#` line is a heading, a `!` one a note that
    /// cannot be picked. Actions come first, and the first row that can be picked is selected.
    #[test]
    fn each_step_lists_its_rows_for_what_is_typed() {
        let all = [
            "# Branches",
            "main",
            "feat/login",
            "# Remote branches",
            "origin/main",
            "origin/fix/crash",
            "# Tags",
            "v1.0",
        ];
        let with = |first: &[&'static str]| [first, &all].concat();
        let from_main = Stage::Name {
            from: Some("origin/main".into()),
        };
        for (stage, typed, rows, selected) in [
            (
                Stage::Checkout,
                "",
                with(&[
                    "Create new branch…",
                    "Create new branch from…",
                    "Checkout detached…",
                ]),
                0,
            ),
            // A name no branch here has makes one.
            (
                Stage::Checkout,
                "crash",
                vec![
                    "Create branch 'crash'",
                    "# Remote branches",
                    "origin/fix/crash",
                ],
                0,
            ),
            // One that a branch has does not, nor one git would refuse.
            (
                Stage::Checkout,
                "main",
                vec!["# Branches", "main", "# Remote branches", "origin/main"],
                1,
            ),
            (Stage::Checkout, "a b", vec![], 0),
            // A new branch starts from any of them, and any can be checked out detached.
            (Stage::From, "", all.to_vec(), 1),
            (Stage::Detached, "v1", vec!["# Tags", "v1.0"], 1),
            // History shows Auto, All or one of them, found by their names alike.
            (Stage::History, "", with(&["Auto", "All"]), 0),
            (Stage::History, "auto", vec!["Auto"], 0),
            (Stage::History, "v1", vec!["# Tags", "v1.0"], 1),
            (Stage::History, "brand-new", vec![], 0),
            // The new branch's name is checked before git is asked.
            (
                from_main.clone(),
                "",
                vec!["! Type a name for the new branch"],
                0,
            ),
            (
                from_main.clone(),
                "feat/new",
                vec!["Create branch 'feat/new' from origin/main"],
                0,
            ),
            (
                from_main.clone(),
                "feat/login",
                vec!["! A branch named 'feat/login' already exists"],
                0,
            ),
            (
                from_main,
                "bad..name",
                vec!["! Not a valid branch name: it contains '..', '@{' or '//'"],
                0,
            ),
        ] {
            let mut picker = BranchPicker::new(None, BranchStart::Checkout);
            picker.set_refs(vec![
                r("main", RefKind::Local, true),
                r("feat/login", RefKind::Local, false),
                r("origin/main", RefKind::Remote, false),
                r("origin/fix/crash", RefKind::Remote, false),
                r("v1.0", RefKind::Tag, false),
            ]);
            picker.stage = stage.clone();
            picker.rebuild(typed);
            assert_eq!(picker.row_labels(), rows, "{stage:?}, {typed:?}");
            assert_eq!(picker.selected, selected, "{stage:?}, {typed:?}");
        }
    }

    #[test]
    fn branch_names_follow_git_rules() {
        for good in ["main", "feat/NT-1248/Notebooks", "release/0.3.3", "a.b"] {
            assert_eq!(invalid_branch_name(good), None, "{good}");
        }
        for bad in [
            "", "-x", "a b", "a..b", "a~1", "a:b", "x.lock", "a/", "/a", "a.", "@", "a@{b",
            ".hidden", "a//b",
        ] {
            assert!(invalid_branch_name(bad).is_some(), "{bad}");
        }
    }
}
