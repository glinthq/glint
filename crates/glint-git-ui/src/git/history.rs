//! How History draws a commit: the graph beside it, the branches and tags on it,
//! and the card it shows under the pointer (who, when, the message, what it
//! changed, its id to copy).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use glint_kit::badge::Badge;
use glint_platform::num::saturate;
use glint_project::git::{CommitInfo, CommitRef, RefKind, Repository};
use glint_theme::Theme;
use glint_ui::IconName;
use gpui_kit::{
    AppContext as _, Bounds, ClipboardItem, Context, Hsla, IntoElement, ParentElement, PathBuilder,
    Pixels, Render, SharedString, Styled, Task, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, size,
};

use super::card::{CommitCardFrame, lines_shown};
use super::graph::{GraphRow, LaneColor, Node, PALETTE, To};
use glint_tools::common::format_since_unix;

/// The width of a lane of the graph.
pub(super) const LANE: f32 = 12.;
/// The width of a commit's card.
pub(super) const CARD_WIDTH: f32 = 460.;
/// How round a line turns from one lane into another.
const TURN: f32 = 5.;
/// The lines' width.
const STROKE: f32 = 1.5;

/// The graph's colors, from the theme: the checked-out branch in the accent,
/// its upstream, the remote's default branch, and the hues the other lines
/// take in turn.
#[derive(Clone, Debug)]
pub(super) struct GraphColors {
    head: Hsla,
    upstream: Hsla,
    base: Hsla,
    palette: [Hsla; PALETTE as usize],
}

impl GraphColors {
    pub(super) fn new(t: &Theme) -> Self {
        // The theme's own yellow and blue, and three more hues at the blue's
        // strength, so they sit right in a dark and in a light theme alike.
        let blue = t.terminal.normal[4];
        let hue = |degrees: f32| Hsla {
            h: degrees / 360.,
            ..blue
        };
        Self {
            head: t.accent.primary,
            upstream: t.terminal.normal[5],
            base: t.git.conflict,
            palette: [t.terminal.normal[3], blue, hue(325.), hue(85.), hue(232.)],
        }
    }

    pub(super) fn of(&self, color: LaneColor) -> Hsla {
        match color {
            LaneColor::Head => self.head,
            LaneColor::Upstream => self.upstream,
            LaneColor::Base => self.base,
            LaneColor::Palette(nth) => self.palette[nth as usize % self.palette.len()],
        }
    }
}

/// The width the graph takes in a row.
pub(super) fn graph_width(row: &GraphRow) -> Pixels {
    px(row.columns.max(1) as f32 * LANE)
}

/// The graph's part of a commit's row, as tall as the row so the lines of
/// neighboring rows meet. `ground` is the row's own color: it rings the dot.
pub(super) fn graph_cell(
    row: &GraphRow,
    colors: &GraphColors,
    ground: Hsla,
    height: Pixels,
) -> impl IntoElement + use<> {
    let width = graph_width(row);
    let (row, colors) = (row.clone(), colors.clone());
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_graph(&row, &colors, ground, bounds, window),
    )
    .flex_none()
    .w(width)
    .h(height)
}

fn paint_graph(
    row: &GraphRow,
    colors: &GraphColors,
    ground: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let x = |column: usize| bounds.origin.x + px(LANE * column as f32 + LANE / 2.);
    let top = bounds.origin.y;
    let bottom = top + bounds.size.height;
    let middle = top + bounds.size.height / 2.;
    let dot = x(row.column);
    let turn = px(TURN);
    let straight = |window: &mut Window, at: Pixels, from: Pixels, to: Pixels, color: Hsla| {
        window.paint_quad(fill(
            Bounds::new(
                point(at - px(STROKE / 2.), from),
                size(px(STROKE), to - from),
            ),
            color,
        ));
    };
    let stroke = |window: &mut Window, path: PathBuilder, color: Hsla| {
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    // Towards `to` from `from`: -1 to the left, 1 to the right.
    let toward = |from: Pixels, to: Pixels| if to < from { -1. } else { 1. };

    for line in &row.top {
        let color = colors.of(line.color);
        let from = x(line.from);
        match line.to {
            To::Bottom(column) if column == line.from => straight(window, from, top, bottom, color),
            // Down, over into its new lane, down.
            To::Bottom(column) => {
                let to = x(column);
                let side = turn * toward(from, to);
                let mut path = PathBuilder::stroke(px(STROKE));
                path.move_to(point(from, top));
                path.line_to(point(from, middle - turn));
                path.curve_to(point(from + side, middle), point(from, middle));
                path.line_to(point(to - side, middle));
                path.curve_to(point(to, middle + turn), point(to, middle));
                path.line_to(point(to, bottom));
                stroke(window, path, color);
            }
            To::Dot if line.from == row.column => straight(window, from, top, middle, color),
            // Down and over into the dot.
            To::Dot => {
                let side = turn * toward(from, dot);
                let mut path = PathBuilder::stroke(px(STROKE));
                path.move_to(point(from, top));
                path.line_to(point(from, middle - turn));
                path.curve_to(point(from + side, middle), point(from, middle));
                path.line_to(point(dot, middle));
                stroke(window, path, color);
            }
        }
    }
    for (column, color) in &row.bottom {
        let color = colors.of(*color);
        if *column == row.column {
            straight(window, dot, middle, bottom, color);
            continue;
        }
        // From the dot over to a parent's lane, and down.
        let to = x(*column);
        let side = turn * toward(dot, to);
        let mut path = PathBuilder::stroke(px(STROKE));
        path.move_to(point(dot, middle));
        path.line_to(point(to - side, middle));
        path.curve_to(point(to, middle + turn), point(to, middle));
        path.line_to(point(to, bottom));
        stroke(window, path, color);
    }

    let color = colors.of(row.color);
    let mut disc = |radius: f32, color: Hsla| {
        let radius = px(radius);
        window.paint_quad(
            fill(
                Bounds::new(
                    point(dot - radius, middle - radius),
                    size(radius * 2., radius * 2.),
                ),
                color,
            )
            .corner_radii(radius),
        );
    };
    match row.node {
        Node::Commit => {
            disc(5.5, ground);
            disc(4., color);
        }
        // A ring with a dot in it.
        Node::Merge => {
            disc(6.5, ground);
            disc(5., color);
            disc(3.25, ground);
            disc(1.75, color);
        }
        // A wide ring: here you are.
        Node::Head => {
            disc(7.5, ground);
            disc(6., color);
            disc(3.5, ground);
        }
    }
}

/// The icon of a branch or a tag on a commit.
pub(super) fn ref_icon(r: &CommitRef) -> IconName {
    match r.kind {
        RefKind::Local if r.is_head => IconName::Target,
        RefKind::Local => IconName::GitBranch,
        RefKind::Remote => IconName::Cloud,
        RefKind::Tag => IconName::Tag,
    }
}

/// A branch or a tag on a commit, as a pill with its icon and name. `color` fills the pill of a
/// branch of note; the others are plain. The pill gives up room along with the summary beside it:
/// its name shrinks first, down to the icon alone.
pub(super) fn ref_badge(t: &Theme, r: &CommitRef, color: Option<Hsla>) -> Badge {
    let badge = match color {
        Some(color) => Badge::new().bg(color).text_color(t.surface.panel),
        None => Badge::new().secondary(),
    };
    badge
        .icon_start(ref_icon(r))
        .flex_shrink(10_000.)
        // The narrowest pill is its icon, the gap, these paddings and the border, with nothing
        // left over: a pixel more would show the first dot of the name's "…".
        .px(px(6.))
        .min_w(px(28.))
        .max_w(px(184.))
        .overflow_hidden()
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(r.name.clone())),
        )
}

/// Branches and tags a row of History shows by name; the rest are counted in a
/// [`more_refs_badge`].
pub(super) const ROW_REFS: usize = 2;

/// "+3": how many more branches and tags a commit has than its row shows. A plain
/// pill, as tall as the others, that keeps its width.
pub(super) fn more_refs_badge(more: usize) -> Badge {
    Badge::new()
        .secondary()
        .child(SharedString::from(format!("+{more}")))
}

/// What a commit changed, read once for its card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitStats {
    /// Files changed against the first parent.
    pub files: usize,
    /// Lines added over its text files.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
}

/// The stats of the commits whose cards were shown, by commit id.
pub(super) type StatsCache = Rc<RefCell<HashMap<String, CommitStats>>>;

/// `git`'s own summary line in parts: "84 files changed", "1409 insertions(+)",
/// "1220 deletions(-)" (a part with nothing to say is left out, as git does).
pub fn stats_parts(stats: &CommitStats) -> (String, Option<String>, Option<String>) {
    let plural = |count: u32, word: &str| {
        if count == 1 {
            format!("1 {word}")
        } else {
            format!("{count} {word}s")
        }
    };
    (
        format!("{} changed", plural(saturate::<u32>(stats.files), "file")),
        (stats.added > 0).then(|| format!("{}(+)", plural(stats.added, "insertion"))),
        (stats.removed > 0).then(|| format!("{}(-)", plural(stats.removed, "deletion"))),
    )
}

/// `2026-11-19 13:41` as "November 19, 2026 at 1:41 PM".
pub fn long_date(date: &str) -> Option<String> {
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
    let (day, time) = date.trim().split_once(' ')?;
    let mut parts = day.split('-').map(str::parse::<u32>);
    let (year, month, day) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    let (hour, minute) = time.split_once(':')?;
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    let month = MONTHS.get(month.checked_sub(1)? as usize)?;
    if day == 0 || day > 31 || hour > 23 || minute > 59 {
        return None;
    }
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

/// "4 days ago" for an age as the lists show it ("4 days").
pub fn ago(age: &str) -> String {
    match age {
        "now" => "just now".to_string(),
        "yesterday" => age.to_string(),
        _ => format!("{age} ago"),
    }
}

/// The card a commit shows under the pointer.
pub(super) struct CommitCard {
    commit: CommitInfo,
    /// Its branches and tags, with the color of the ones of note.
    refs: Vec<(CommitRef, Option<Hsla>)>,
    stats: Option<CommitStats>,
    copied: bool,
    _load: Option<Task<()>>,
}

impl CommitCard {
    /// A card for `commit`; what it changed is read in the background `after` a
    /// moment (none: at once) unless `cache` has it. A card dropped before then
    /// reads nothing.
    pub(super) fn new(
        repo: Arc<Repository>,
        commit: CommitInfo,
        refs: Vec<(CommitRef, Option<Hsla>)>,
        cache: StatsCache,
        after: Duration,
        cx: &mut Context<Self>,
    ) -> Self {
        let stats = cache.borrow().get(&commit.oid).cloned();
        let load = stats.is_none().then(|| {
            let oid = commit.oid.clone();
            let base = commit.parents.first().cloned();
            cx.spawn(async move |this, cx| {
                if !after.is_zero() {
                    cx.background_executor().timer(after).await;
                }
                // One git process: the totals, not the whole commit.
                let read = cx.background_spawn({
                    let oid = oid.clone();
                    async move { repo.commit_totals(&oid, base.as_deref()) }
                });
                let Ok(totals) = read.await else {
                    return;
                };
                let stats = CommitStats {
                    files: totals.files,
                    added: totals.added,
                    removed: totals.removed,
                };
                cache.borrow_mut().insert(oid, stats.clone());
                this.update(cx, |this, cx| {
                    this.stats = Some(stats);
                    cx.notify();
                })
                .ok();
            })
        });
        Self {
            commit,
            refs,
            stats,
            copied: false,
            _load: load,
        }
    }
}

impl Render for CommitCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let age = ago(&format_since_unix(SystemTime::now(), self.commit.time));
        let when = match long_date(&self.commit.date) {
            Some(date) => format!("{age} ({date})"),
            None => age,
        };
        // The whole card is known from the start but for one line (what the
        // commit changed), which has its place kept: the card never resizes.
        let body = Some(self.commit.body.trim())
            .filter(|body| !body.is_empty())
            .map(lines_shown);
        let changed = match &self.stats {
            Some(stats) => {
                let (files, added, removed) = stats_parts(stats);
                div()
                    .flex()
                    .gap_x(px(6.))
                    .whitespace_nowrap()
                    .child(files)
                    .when_some(added, |row, added| {
                        row.child(div().text_color(t.git.added).child(added))
                    })
                    .when_some(removed, |row, removed| {
                        row.child(div().text_color(t.git.deleted).child(removed))
                    })
            }
            None => div().text_color(t.text.faint).child("…"),
        };
        let oid = self.commit.oid.clone();
        CommitCardFrame::new(
            "git-commit-card-body",
            px(CARD_WIDTH),
            self.commit.author_name.clone(),
            when,
            self.commit.summary.clone(),
            self.commit.short_oid.clone(),
            cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()));
                this.copied = true;
                cx.notify();
            }),
        )
        .body(body)
        .copied(self.copied)
        .section(changed)
        .when(!self.refs.is_empty(), |card| {
            card.section(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(self.refs.iter().map(|(r, color)| ref_badge(&t, r, *color))),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A branch's pill in a row as narrow as the pill gets.
    struct Narrow;

    impl gpui_kit::Render for Narrow {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let branch = CommitRef {
                name: "feature/long-name".into(),
                kind: RefKind::Local,
                is_head: false,
            };
            let t = glint_theme::theme(cx).clone();
            // The line under the text tells how much of the name is drawn.
            div()
                .flex()
                .w(px(28.))
                .child(ref_badge(&t, &branch, None).underline())
        }
    }

    #[gpui_kit::test]
    fn the_narrowest_pill_is_its_icon_alone(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        cx.update(|cx| {
            gpui_kit::init(cx);
            glint_theme::init(cx);
            glint_ui::init(cx);
        });
        let (window, _) =
            glint_ui::testing::open_window(cx, gpui_kit::WindowOptions::default(), |_, cx| {
                cx.new(|_| Narrow)
            });
        cx.run_until_parked();
        let drawn: f32 = cx
            .update_window(window, |_, window, _| {
                let lines = window.painted_underlines();
                lines
                    .iter()
                    .map(|line| {
                        line.bounds
                            .intersect(&line.content_mask.bounds)
                            .size
                            .width
                            .0
                    })
                    .sum()
            })
            .expect("the window is open");
        assert_eq!(drawn, 0., "a part of the name is drawn");
    }

    #[test]
    fn dates_read_as_a_person_writes_them() {
        assert_eq!(
            long_date("2026-11-19 13:41").as_deref(),
            Some("November 19, 2026 at 1:41 PM")
        );
        assert_eq!(
            long_date("2026-01-01 00:05").as_deref(),
            Some("January 1, 2026 at 12:05 AM")
        );
        assert_eq!(
            long_date("2025-06-30 12:00").as_deref(),
            Some("June 30, 2025 at 12:00 PM")
        );
        assert_eq!(
            long_date("2025-06-30 11:59").as_deref(),
            Some("June 30, 2025 at 11:59 AM")
        );
        for bad in [
            "",
            "yesterday",
            "2026-13-01 10:00",
            "2026-11-19",
            "2026-11-19 25:00",
        ] {
            assert_eq!(long_date(bad), None, "{bad:?}");
        }
        assert_eq!(ago("4 days"), "4 days ago");
        assert_eq!(ago("now"), "just now");
        assert_eq!(ago("yesterday"), "yesterday");
    }

    #[test]
    fn stats_read_as_git_writes_them() {
        let stats = |files, added, removed| CommitStats {
            files,
            added,
            removed,
        };
        assert_eq!(
            stats_parts(&stats(84, 1409, 1220)),
            (
                "84 files changed".to_string(),
                Some("1409 insertions(+)".to_string()),
                Some("1220 deletions(-)".to_string())
            )
        );
        assert_eq!(
            stats_parts(&stats(1, 1, 0)),
            (
                "1 file changed".to_string(),
                Some("1 insertion(+)".to_string()),
                None
            )
        );
        assert_eq!(
            stats_parts(&stats(2, 0, 1)),
            (
                "2 files changed".to_string(),
                None,
                Some("1 deletion(-)".to_string())
            )
        );
    }
}
