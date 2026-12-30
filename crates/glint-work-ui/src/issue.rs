//! The issue a task was taken from, as the board, the List and the panel show it: its id with a dot
//! when it changed after it was copied, and the panel's YouTrack row.
//!
//! YouTrack is only read. What the row says never moves the task: its stage is the person's and the
//! agent's.

use std::time::{Duration, SystemTime};

use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_tasks::issue::Link as IssueLink;
use gpui_kit::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};

use super::TaskEntry;

/// What a card shows of its task's issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueMark {
    /// The issue's id (`ADM-12`).
    pub id: String,
    /// It changed in YouTrack after it was copied.
    pub changed: bool,
}

impl IssueMark {
    /// The mark of a task with an issue.
    pub fn of(entry: &TaskEntry) -> Option<Self> {
        entry.issue().map(|link| IssueMark {
            changed: link.changed(),
            id: link.id,
        })
    }
}

/// What the host knows of the shown task's issue beyond its link.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueNote {
    /// Its copy is being replaced.
    pub updating: bool,
    /// Why YouTrack could not be asked the last time.
    pub problem: Option<String>,
}

/// The panel's YouTrack row in words: the id, then what is said beside it, in order.
pub fn row_words(
    link: &IssueLink,
    now: SystemTime,
    locale: glint_l10n::Locale,
) -> (String, Vec<String>) {
    let mut words: Vec<String> = Vec::new();
    if link.gone {
        // What it was in when last seen is not what it is now.
        words.push(tr!(locale, "deleted in YouTrack, or closed to you").to_string());
        return (link.id.clone(), words);
    }
    words.extend(link.state.clone());
    if link.resolved {
        words.push(tr!(locale, "resolved in YouTrack").to_string());
    }
    if link.changed() {
        let at = SystemTime::UNIX_EPOCH
            + Duration::from_millis(u64::try_from(link.updated).unwrap_or_default());
        words.push(tr!(
            locale,
            "changed in YouTrack {when}",
            when = super::list_age(at, now, locale)
        ));
    }
    (link.id.clone(), words)
}

/// The issue's id on a card or in the List, muted, with a dot when it changed. `id` names the
/// element: a card and its drag draw it at once.
pub(super) fn mark(
    mark: &IssueMark,
    id: (&'static str, usize),
    locale: glint_l10n::Locale,
    t: &glint_theme::Theme,
) -> AnyElement {
    let selector = format!("{}-{}", id.0, id.1);
    let dot = mark.changed.then(|| {
        div()
            .debug_selector({
                let selector = selector.clone();
                move || format!("{selector}-changed")
            })
            .flex_none()
            .size(px(6.))
            .rounded_full()
            .bg(t.status.info)
    });
    div()
        .id(id)
        .debug_selector(move || selector)
        .flex()
        .flex_none()
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap(px(4.))
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.muted)
        .child(div().min_w_0().truncate().child(mark.id.clone()))
        .children(dot)
        .when(mark.changed, |this| {
            let tip = tr!(locale, "Changed in YouTrack after it was taken").to_string();
            this.tip(move |_, _| glint_ui::tooltip(tip.clone()))
        })
        .into_any_element()
}
