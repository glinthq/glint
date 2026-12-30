//! [`EditorElement`]: the custom GPUI element that paints an [`Editor`].
//!
//! `prepaint` builds a [`Frame`] (a flat list of quads, shaped lines and underlines) for the
//! visible display rows only; `paint` replays it and registers input handlers. Layers, back
//! to front: background, current line, selections / find matches / word highlights /
//! bracket boxes / indent guides / rulers, text, whitespace markers and fold chips,
//! diagnostic squiggles and the IME underline, carets, then the gutter (line numbers,
//! diagnostic dots, git bars, fold chevrons) and the overlay scrollbar with its markers.

use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use glint_platform::num::saturate;
use glint_text::{RopeExt, SearchQuery, Searcher};
use glint_theme::Theme;
use gpui_kit::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, ContentMask, Corners, CursorStyle,
    DispatchPhase, Element, ElementId, ElementInputHandler, Entity, FocusHandle, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, PathBuilder, Pixels, Point, ScrollEvent, ShapedLine, SharedString,
    Style, TextAlign, TransformationMatrix, UnderlineStyle, Window, fill, point, px, quad,
    relative, size, transparent_black,
};

use crate::document::{HunkKind, Severity};
use crate::editor::{Autoscroll, Editor, Geometry, ScrollbarGeometry};
use crate::layout::{Metrics, RowInputs, RowLayout, indent_columns, palette_key, shape_plain};
use crate::motion::{self, Wake};
use crate::options::{CursorStyle as CaretStyle, LineNumbers, RenderWhitespace};

/// Space above the first row.
pub(crate) const TOP_PAD: Pixels = px(4.);
/// Space between the gutter and the text.
pub(crate) const TEXT_PAD_LEFT: Pixels = px(6.);
const GUTTER_LEFT_PAD: f32 = 4.;
const DOT_ZONE: f32 = 12.;
const NUMBERS_GAP: f32 = 9.;
const BAR_WIDTH: f32 = 3.;
const FOLD_ZONE: f32 = 16.;
const CHEVRON_SIZE: f32 = 12.;
const MIN_THUMB: f32 = 24.;

const CHEVRON_DOWN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"#;
const CHEVRON_RIGHT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"#;

// Lucide's circle-x, triangle-alert and info (ISC licence), as the hover card draws a
// problem's level.
const CIRCLE_X: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/></svg>"#;
const TRIANGLE_ALERT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>"#;
const INFO: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>"#;
const ICON_ERROR: (&str, &[u8]) = ("glint-editor/circle-x.svg", CIRCLE_X);
const ICON_WARNING: (&str, &[u8]) = ("glint-editor/triangle-alert.svg", TRIANGLE_ALERT);
const ICON_INFO: (&str, &[u8]) = ("glint-editor/info.svg", INFO);

/// How strongly a row with an error or a warning is tinted in its level's color.
const INLINE_TINT: f32 = 0.06;

/// `text` cut to `cells` characters of the code font, the last one "…" when it is cut.
fn fit(text: &str, cells: usize) -> String {
    if text.chars().count() <= cells {
        return text.to_string();
    }
    if cells < 2 {
        return String::new();
    }
    let mut out: String = text.chars().take(cells - 1).collect();
    out.push('…');
    out
}

fn snap(value: Pixels, scale: f32) -> Pixels {
    px((f32::from(value) * scale).round() / scale)
}

fn snapped(x0: Pixels, y0: Pixels, x1: Pixels, y1: Pixels, scale: f32) -> Bounds<Pixels> {
    let (x0, y0, x1, y1) = (
        snap(x0, scale),
        snap(y0, scale),
        snap(x1, scale),
        snap(y1, scale),
    );
    Bounds::new(
        point(x0, y0),
        size((x1 - x0).max(px(0.)), (y1 - y0).max(px(0.))),
    )
}

/// Everything `paint` needs, built in `prepaint`.
#[derive(Default)]
pub(crate) struct Frame {
    background: Hsla,
    /// The background's bottom corners (`Editor::set_bottom_corner_radius`).
    bottom_corner_radius: Pixels,
    /// Blocks in view: where each goes and what builds its element.
    blocks: Vec<(Bounds<Pixels>, crate::display_map::RenderBlock)>,
    text_mask: Bounds<Pixels>,
    gutter_mask: Bounds<Pixels>,
    full_width: Vec<PaintQuad>,
    under: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    over: Vec<PaintQuad>,
    chip_text: Vec<(Point<Pixels>, ShapedLine)>,
    /// Icons in the text area: the problems' notes.
    icons: Vec<(Bounds<Pixels>, &'static str, &'static [u8], Hsla)>,
    underlines: Vec<(Point<Pixels>, Pixels, UnderlineStyle)>,
    carets: Vec<PaintQuad>,
    gutter_quads: Vec<PaintQuad>,
    gutter_paths: Vec<(Vec<Point<Pixels>>, Hsla)>,
    gutter_lines: Vec<(Point<Pixels>, ShapedLine)>,
    chevrons: Vec<(Bounds<Pixels>, bool, Hsla)>,
    scrollbar: Vec<PaintQuad>,
    message: Option<(Point<Pixels>, ShapedLine)>,
    line_height: Pixels,
    animate: bool,
    text_area: Bounds<Pixels>,
    gutter_area: Bounds<Pixels>,
    scrollbar_area: Option<Bounds<Pixels>>,
    started: Option<Instant>,
}

/// Per-row selection extent used to round outer corners only.
#[derive(Clone, Copy)]
struct Span {
    display: usize,
    x0: Pixels,
    x1: Pixels,
}

fn push_rounded_spans(
    spans: &[Span],
    y_of: &dyn Fn(usize) -> Pixels,
    lh: Pixels,
    radius: Pixels,
    color: Hsla,
    scale: f32,
    out: &mut Vec<PaintQuad>,
) {
    for (i, s) in spans.iter().enumerate() {
        let prev = i
            .checked_sub(1)
            .map(|p| spans[p])
            .filter(|p| p.display + 1 == s.display);
        let next = spans
            .get(i + 1)
            .copied()
            .filter(|n| n.display == s.display + 1);
        let r = |covered: bool| if covered { px(0.) } else { radius };
        let corners = Corners {
            top_left: r(prev.is_some_and(|p| p.x0 <= s.x0)),
            top_right: r(prev.is_some_and(|p| p.x1 >= s.x1)),
            bottom_right: r(next.is_some_and(|n| n.x1 >= s.x1)),
            bottom_left: r(next.is_some_and(|n| n.x0 <= s.x0)),
        };
        let y = y_of(s.display);
        out.push(fill(snapped(s.x0, y, s.x1, y + lh, scale), color).corner_radii(corners));
    }
}

impl Editor {
    /// Lays out one frame (prepaint).
    pub(crate) fn layout_frame(
        &mut self,
        bounds: Bounds<Pixels>,
        focused: bool,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Frame {
        let started = Instant::now();
        let theme: Theme = glint_theme::theme(cx).clone();
        let animations = self.animations_enabled(cx);
        let glide = self.glide_enabled(cx);
        let scale = window.scale_factor();
        let now = Instant::now();
        let mut frame = Frame {
            background: theme.editor.background,
            bottom_corner_radius: self.bottom_corner_radius,
            started: Some(started),
            ..Default::default()
        };

        // Fonts and metrics.
        let family = self
            .options
            .font_family
            .clone()
            .unwrap_or_else(|| theme.font.code_family.clone());
        let (font_size, line_height) = (self.options.font_size_px(), self.options.line_height_px());
        if !self.metrics.as_ref().is_some_and(|m| {
            m.matches(&family, font_size, line_height, self.options.font_ligatures)
        }) {
            self.metrics = Some(Metrics::new(
                family.clone(),
                theme.font.fallbacks_of_code(&family),
                font_size,
                line_height,
                self.options.font_ligatures,
                window,
            ));
        }
        let Some(metrics) = self.metrics.clone() else {
            return frame;
        };
        let lh = metrics.line_height;
        let lh_f = f32::from(lh);
        let cw = metrics.cell_width;
        frame.line_height = lh;

        // Fold ranges are only needed for chevrons while hovering the gutter.
        let fold_ranges = (self.options.folding && self.hover.in_gutter)
            .then(|| self.document.update(cx, |d, _| d.folding_ranges()));

        let document = self.document.clone();
        let doc = document.read(cx);
        let rope = doc.text().clone();
        let line_count = rope.line_count();
        let tab_size = doc.tab_size();
        let diagnostics = doc.diagnostics().clone();
        let hunks = doc.diff_hunks().clone();

        // Gutter geometry.
        let digits = line_count.to_string().len().max(3);
        let numbers_w = match self.options.line_numbers {
            LineNumbers::Off => px(0.),
            _ => metrics.gutter_cell_width * digits as f32,
        };
        let left = bounds.left();
        let dot_center_x = left + px(GUTTER_LEFT_PAD + DOT_ZONE / 2.);
        let numbers_right = left + px(GUTTER_LEFT_PAD + DOT_ZONE) + numbers_w;
        let bar_x = numbers_right + px(NUMBERS_GAP);
        let fold_left = bar_x + px(BAR_WIDTH + 2.);
        let text_area_left = fold_left + px(FOLD_ZONE);
        let scrollbar_w = theme.metrics.scrollbar_width;
        frame.text_area =
            Bounds::from_corners(point(text_area_left, bounds.top()), bounds.bottom_right());
        frame.gutter_area =
            Bounds::from_corners(bounds.origin, point(text_area_left, bounds.bottom()));
        frame.text_mask = frame.text_area;
        frame.gutter_mask = frame.gutter_area;
        let viewport_h = f32::from(bounds.size.height);
        let text_width =
            f32::from(bounds.right() - text_area_left - TEXT_PAD_LEFT - scrollbar_w).max(0.);

        // Loading / failure placeholder.
        let state = doc.load_state().clone();
        if state != crate::LoadState::Ready {
            let text: SharedString = match state {
                crate::LoadState::Loading => "Loading…".into(),
                crate::LoadState::Failed(e) => format!("Cannot open file: {e}").into(),
                crate::LoadState::Ready => "".into(),
            };
            let line = shape_plain(
                text,
                &metrics.fonts[0],
                metrics.font_size,
                theme.text.muted,
                window,
            );
            frame.message = Some((
                point(text_area_left + TEXT_PAD_LEFT, bounds.top() + TOP_PAD),
                line,
            ));
            return frame;
        }

        // Soft wrap at this width: a resize, a new font or tab size re-wraps here.
        let wrap = self.wanted_wrap(text_width, cw, tab_size, doc.exceeds_syntax_limit());
        self.rewrap(wrap, &rope, doc.version(), viewport_h);
        let sideways = self.scrolls_sideways();

        // Vertical extent and scroll.
        let display_rows = self.display_row_count(line_count);
        let content_h = display_rows as f32 * lh_f
            + f32::from(TOP_PAD)
            + if self.options.scroll_beyond_last_line {
                (viewport_h - lh_f - f32::from(TOP_PAD)).max(0.)
            } else {
                f32::from(TOP_PAD)
            };
        let max_y = (content_h - viewport_h).max(0.);
        if let Some(animation) = self.scroll.animation {
            let ((x, y), running) = animation.sample(now);
            self.scroll.x = x;
            self.scroll.y = y;
            if running {
                frame.animate = true;
            } else {
                self.scroll.animation = None;
            }
        }
        let resized =
            (viewport_h - self.last_viewport_height).abs() > 0.5 && self.last_viewport_height > 0.0;
        self.last_viewport_height = viewport_h;
        let autoscroll = self
            .autoscroll
            .take()
            .or((resized && self.keep_revealed).then_some(Autoscroll::Fit));
        if autoscroll.is_some() {
            self.keep_revealed = true;
        }
        let newest = self.selections.newest();
        let newest_upstream = self.is_upstream(newest.head);
        if let Some(mode) = autoscroll {
            let display = self.display_of_offset(&rope, newest.head, newest_upstream) as f32;
            let top = display * lh_f;
            let (target_x, current) = self.scroll_target();
            let margin = (self.options.cursor_surrounding_lines as f32 * lh_f)
                .min((viewport_h - lh_f) / 2.)
                .max(0.);
            let visible = top >= current && top + lh_f <= current + viewport_h - f32::from(TOP_PAD);
            let target = if mode == Autoscroll::Center && !visible {
                top - viewport_h / 2. + lh_f / 2.
            } else if top < current + margin {
                top - margin
            } else if top + lh_f + f32::from(TOP_PAD) > current + viewport_h - margin {
                top + lh_f + f32::from(TOP_PAD) * 2. - viewport_h + margin
            } else {
                current
            };
            let target = target.clamp(0., max_y);
            if (target - current).abs() > 0.5 {
                let far = (target - current).abs() > 3. * lh_f;
                let animate = far && self.options.smooth_scrolling && animations;
                if animate {
                    self.scroll.animation = Some(motion::ScrollAnimation {
                        from: (self.scroll.x, self.scroll.y),
                        to: (target_x, target),
                        start: now,
                        duration: theme.motion.smooth_scroll,
                    });
                    frame.animate = true;
                } else {
                    self.scroll.animation = None;
                    self.scroll.y = target;
                }
            }
        }
        self.scroll.y = self.scroll.y.clamp(0., max_y);
        if let Some(a) = &mut self.scroll.animation {
            a.to.1 = a.to.1.clamp(0., max_y);
        }
        // Views that follow this one (a diff's other side) hear about the settled
        // offset once per frame (emitted at the end, once the document is released).
        let scrolled = (self.scroll.x, self.scroll.y) != self.reported_scroll;
        if scrolled {
            self.reported_scroll = (self.scroll.x, self.scroll.y);
        }

        // Visible rows.
        let scroll_y = self.scroll.y;
        let first_display =
            saturate::<usize>(((scroll_y - f32::from(TOP_PAD)) / lh_f).floor().max(0.));
        let count = saturate::<usize>((viewport_h / lh_f).ceil()) + 2;
        // (first display row, buffer row); with wrapping the first row may start above.
        let mut visible: Vec<(usize, usize)> = Vec::with_capacity(count);
        if first_display < display_rows {
            // The buffer row at the top (with wrapping it may start above; on a block's
            // row, the row the block belongs to).
            let (mut row, _) = self.buffer_at(first_display);
            while row < line_count {
                let display = self.display_of(row);
                if display >= first_display + count {
                    break;
                }
                visible.push((display, row));
                row = self.display.folds.next_row(row);
            }
        }
        let shown = first_display..first_display + count;

        // Shape (cached).
        let inputs = RowInputs {
            rope: &rope,
            version: doc.version(),
            generation: doc.syntax_generation(),
            palette: palette_key(&theme),
            colors: &theme.syntax,
            tab_size,
            metrics: &metrics,
            wraps: self
                .display
                .wraps
                .is_active()
                .then_some(&self.display.wraps),
            inlays: &self.display.inlays,
            inlay_color: theme.text.faint,
        };
        self.cache.begin_frame(&inputs);
        // The link under ⌘ takes the link colour; its rows were forgotten by the cache when it
        // changed.
        let active_link = self.active_link();
        let mut highlight = |range: Range<usize>, out: &mut Vec<glint_syntax::HighlightSpan>| {
            doc.highlights_into(range.clone(), out);
            if let Some(active) = &active_link {
                crate::editor::links::paint_active(out, &range, active);
            }
        };
        let rows: Vec<(usize, RowLayout)> = visible
            .iter()
            .map(|&(display, row)| {
                (
                    display,
                    self.cache.row(row, &inputs, &mut highlight, window),
                )
            })
            .collect();
        if let (Some(first), Some(last)) = (visible.first(), visible.last()) {
            self.cache.end_frame(first.1..last.1 + 1);
        }

        // Horizontal extent and scroll (none while wrapping at the view width).
        let widest = rows
            .iter()
            .map(|(_, r)| f32::from(r.extent()))
            .fold(0., f32::max);
        self.widest_line = self.widest_line.max(widest);
        let max_x = if sideways {
            (self.widest_line + f32::from(cw) * 4. - text_width).max(0.)
        } else {
            0.
        };
        if autoscroll.is_some()
            && sideways
            && let Some((_, layout)) = rows.iter().find(|(_, r)| r.row == rope.row_of(newest.head))
        {
            let x = f32::from(layout.position(newest.head, newest_upstream, cw).1);
            let margin = f32::from(cw) * 4.;
            let current = self.scroll.x;
            let target = if x < current + margin {
                (x - margin).max(0.)
            } else if x > current + text_width - margin {
                x - text_width + margin
            } else {
                current
            };
            if (target - current).abs() > 0.5 {
                self.scroll.x = target;
                if let Some(a) = &mut self.scroll.animation {
                    a.to.0 = target;
                    a.from.0 = target;
                }
            }
        }
        self.scroll.x = self.scroll.x.clamp(0., max_x);
        self.max_scroll = (max_x, max_y);
        let scroll_x = self.scroll.x;

        let text_left = text_area_left + TEXT_PAD_LEFT - px(scroll_x);
        let text_top = bounds.top() + TOP_PAD - px(scroll_y);
        let y_of = |display: usize| text_top + lh * display as f32;
        let layout_of = |row: usize| -> Option<&(usize, RowLayout)> {
            rows.binary_search_by_key(&row, |(_, l)| l.row)
                .ok()
                .map(|i| &rows[i])
        };
        let visible_bytes = match (rows.first(), rows.last()) {
            (Some(a), Some(b)) => a.1.line_start..b.1.line_start + b.1.line_len,
            _ => 0..0,
        };
        // Links: the underlined ones in their text's colour, the one under ⌘ in the link colour.
        let link_marks: Vec<(Range<usize>, Hsla)> = self
            .link_underlines()
            .into_iter()
            .filter(|(range, _)| {
                range.start <= visible_bytes.end && range.end >= visible_bytes.start
            })
            .map(|(range, active)| {
                let color = if active {
                    theme.syntax.link
                } else {
                    let mut spans = Vec::new();
                    self.document
                        .read(cx)
                        .highlights_into(range.start..range.start + 1, &mut spans);
                    spans.first().map_or(theme.syntax.text, |span| {
                        crate::layout::syntax_color(&theme.syntax, span.kind)
                    })
                };
                (range, color)
            })
            .collect();
        // x of `offset` on segment `k` of a row (the unwrapped x on unwrapped rows).
        let x_at = |layout: &RowLayout, k: usize, offset: usize| {
            text_left + layout.x_on_segment(k, offset, cw)
        };
        // Bottom of all screen rows of a buffer row.
        let bottom_of =
            |display: usize, layout: &RowLayout| y_of(display) + lh * layout.segment_count() as f32;

        // Row highlights (diff views), under the current line.
        if !self.row_highlights.is_empty() && !rows.is_empty() {
            let last_row = rows.last().map(|(_, l)| l.row).unwrap_or(0);
            for highlight in &self.row_highlights {
                if highlight.rows.start > last_row + 1 {
                    break;
                }
                if highlight.rows.is_empty() {
                    // A marker where the other side has lines this one lacks: at the
                    // top of the row, or below the last row for the end of the text.
                    let y = match layout_of(highlight.rows.start) {
                        Some((display, _)) => Some(y_of(*display)),
                        None if highlight.rows.start == last_row + 1
                            && last_row + 1 == line_count =>
                        {
                            layout_of(last_row).map(|(display, l)| bottom_of(*display, l))
                        }
                        None => None,
                    };
                    if let Some(y) = y {
                        frame.full_width.push(fill(
                            snapped(bounds.left(), y - px(1.), bounds.right(), y + px(1.), scale),
                            highlight.color,
                        ));
                    }
                    continue;
                }
                for (display, layout) in &rows {
                    if highlight.rows.contains(&layout.row) {
                        let y = y_of(*display);
                        let bottom = bottom_of(*display, layout);
                        frame.full_width.push(fill(
                            snapped(bounds.left(), y, bounds.right(), bottom, scale),
                            highlight.color,
                        ));
                    }
                }
            }
        }

        // Current line.
        if self.options.highlight_current_line {
            let color = if focused {
                theme.editor.current_line
            } else {
                theme.editor.current_line.opacity(0.5)
            };
            let mut seen = Vec::new();
            for sel in self.selections.iter().filter(|s| s.is_empty()) {
                let row = rope.row_of(sel.head);
                if seen.contains(&row) {
                    continue;
                }
                seen.push(row);
                if let Some((display, layout)) = layout_of(row) {
                    let y = y_of(*display);
                    let bottom = bottom_of(*display, layout);
                    frame.full_width.push(fill(
                        snapped(bounds.left(), y, bounds.right(), bottom, scale),
                        color,
                    ));
                }
            }
        }

        // Indent guides.
        if self.options.indent_guides && !rows.is_empty() {
            self.push_indent_guides(
                &rows, &rope, tab_size, text_left, &y_of, cw, lh, &theme, scale, &mut frame,
            );
        }

        // Rulers.
        for column in &self.options.rulers {
            let x = text_left + cw * *column as f32;
            frame.under.push(fill(
                snapped(x, bounds.top(), x + px(1.), bounds.bottom(), scale),
                theme.border.divider,
            ));
        }

        // Word / selection occurrences.
        if self.options.occurrences_highlight && !self.find.open && !rows.is_empty() {
            for range in self.occurrences(&rope, visible_bytes.clone(), cx) {
                self.push_range_quads(
                    &range,
                    &rows,
                    &rope,
                    text_left,
                    &y_of,
                    cw,
                    lh,
                    theme.editor.word_highlight,
                    px(3.),
                    scale,
                    &mut frame.under,
                );
            }
        }

        // Text highlights (diff word changes).
        if !self.text_highlights.is_empty() {
            let highlights = self.text_highlights.clone();
            let first = highlights.partition_point(|(r, _)| r.end < visible_bytes.start);
            for (range, color) in highlights.iter().skip(first) {
                if range.start > visible_bytes.end {
                    break;
                }
                if range.is_empty() {
                    continue;
                }
                self.push_range_quads(
                    range,
                    &rows,
                    &rope,
                    text_left,
                    &y_of,
                    cw,
                    lh,
                    *color,
                    px(2.),
                    scale,
                    &mut frame.under,
                );
            }
        }

        // Find matches.
        if self.find.open && !self.find.matches.is_empty() {
            let matches = self.find.matches.clone();
            let first = matches.partition_point(|m| m.end < visible_bytes.start);
            for (i, m) in matches.iter().enumerate().skip(first) {
                if m.start > visible_bytes.end {
                    break;
                }
                let color = if Some(i) == self.find.active {
                    theme.editor.find_match_active
                } else {
                    theme.editor.find_match
                };
                let m = if m.is_empty() {
                    m.start..m.start + 1
                } else {
                    m.clone()
                };
                self.push_range_quads(
                    &m,
                    &rows,
                    &rope,
                    text_left,
                    &y_of,
                    cw,
                    lh,
                    color,
                    px(3.),
                    scale,
                    &mut frame.under,
                );
            }
        }

        // Selections.
        let selection_color = if focused && self.window_active {
            theme.editor.selection
        } else {
            theme.editor.selection_inactive
        };
        for sel in self.selections.iter().filter(|s| !s.is_empty()) {
            let range = sel.range();
            if range.end < visible_bytes.start || range.start > visible_bytes.end {
                continue;
            }
            let mut spans = Vec::new();
            for (display, layout) in &rows {
                let line_end = layout.line_start + layout.line_len;
                if range.end < layout.line_start || range.start > line_end {
                    continue;
                }
                if range.end == layout.line_start && range.start < layout.line_start {
                    // Ends at the start of this row: only the previous newline is selected.
                    continue;
                }
                let last = layout.segment_count() - 1;
                for (k, piece) in layout.segment_ranges(&range) {
                    let mut x0 = x_at(layout, k, piece.start);
                    let mut x1 = x_at(layout, k, piece.end);
                    if k == last && range.end > line_end {
                        // The line break is selected.
                        x1 += cw * 0.6;
                        if let Some(fold) = self.display.folds.fold_at(layout.row)
                            && range.end > fold.hidden_bytes().start
                        {
                            x1 += cw * 3.;
                        }
                    }
                    if x1 <= x0 {
                        x0 = x0.min(x1);
                        x1 = x0 + cw * 0.6;
                    }
                    spans.push(Span {
                        display: *display + k,
                        x0,
                        x1,
                    });
                }
            }
            push_rounded_spans(
                &spans,
                &y_of,
                lh,
                px(4.),
                selection_color,
                scale,
                &mut frame.under,
            );
        }

        // Linked tag names (`editor.linkedEditing`) are filled under their box, as VS Code
        // fills them, so Escape visibly unlinks them. An emptied name is a sliver where
        // the next letter goes.
        self.tags.fills.clear();
        if focused {
            for r in self.linked_fill_ranges(cx) {
                let row = rope.row_of(r.start);
                if let Some((display, layout)) = layout_of(row) {
                    self.tags.fills.push(r.clone());
                    let k = layout.segment_of(r.start, false);
                    let x0 = x_at(layout, k, r.start);
                    let x1 = x_at(layout, k, r.end).max(x0);
                    let y = y_of(*display + k);
                    frame.under.push(quad(
                        snapped(x0 - px(1.), y + px(2.), x1 + px(1.), y + lh - px(2.), scale),
                        px(3.),
                        theme.editor.linked_editing,
                        px(0.),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            }
        }

        // Bracket match boxes, and the same box around both names of the tag pair at the
        // caret (`highlight-matching-tag.enabled`; a bracket at the caret keeps its own).
        let mut boxed: Vec<Range<usize>> = Vec::new();
        if focused && let Some(pair) = self.bracket_pair(cx) {
            boxed.extend([pair.0, pair.1]);
        }
        let brackets = boxed.len();
        self.tags.boxes.clear();
        if focused
            && self.options.highlight_matching_tag
            && self.selections.primary().is_empty()
            && let Some(pair) = self.tag_pair_at_caret(cx)
        {
            boxed.extend([pair.open, pair.close]);
        }
        for (i, r) in boxed.into_iter().enumerate() {
            let row = rope.row_of(r.start);
            if let Some((display, layout)) = layout_of(row) {
                if i >= brackets {
                    self.tags.boxes.push(r.clone());
                }
                let k = layout.segment_of(r.start, false);
                let x0 = x_at(layout, k, r.start);
                let x1 = x_at(layout, k, r.end).max(x0 + cw);
                let y = y_of(*display + k);
                frame.under.push(quad(
                    snapped(x0 - px(1.), y + px(2.), x1 + px(1.), y + lh - px(2.), scale),
                    px(3.),
                    transparent_black(),
                    px(1.),
                    theme.editor.bracket_match,
                    BorderStyle::default(),
                ));
            }
        }

        // Text, fold chips.
        self.chip_bounds.clear();
        for (display, layout) in &rows {
            let n = layout.segment_count();
            for k in 0..n {
                // Only the screen rows in view (a long wrapped row may start far above).
                if !shown.contains(&(display + k)) {
                    continue;
                }
                let (line, x) = layout.segment_line(k);
                frame
                    .lines
                    .push((point(text_left + x, y_of(display + k)), line.clone()));
            }
            let y = y_of(display + n - 1);
            if self.display.folds.fold_at(layout.row).is_some() {
                let label = shape_plain(
                    "⋯",
                    &metrics.fonts[0],
                    metrics.font_size,
                    theme.text.muted,
                    window,
                );
                let x0 = text_left + layout.end_x() + cw * 0.75;
                let w = label.width() + px(12.);
                let chip = snapped(x0, y + px(4.), x0 + w, y + lh - px(4.), scale);
                frame.over.push(quad(
                    chip,
                    px(5.),
                    theme.surface.selected,
                    px(1.),
                    theme.border.subtle,
                    BorderStyle::default(),
                ));
                frame.chip_text.push((point(x0 + px(6.), y), label));
                self.chip_bounds.push((chip, layout.row));
            }
        }

        // Problems after the end of their lines, before any host note on the same row. Drawn, never
        // part of the text.
        let (inline_notes, all_notes) = self.inline_notes_and_all(cx);
        let note_right = bounds.right() - scrollbar_w;
        let mut note_ends: Vec<(usize, Pixels)> = Vec::new();
        let mut inline_bounds = Vec::new();
        for note in &inline_notes {
            let Some((display, layout)) = layout_of(note.row) else {
                continue;
            };
            let (color, icon) = match note.severity {
                Severity::Error => (theme.status.error, Some(&ICON_ERROR)),
                Severity::Warning => (theme.status.warning, Some(&ICON_WARNING)),
                Severity::Info => (theme.status.info, Some(&ICON_INFO)),
                Severity::Hint => (theme.text.faint, None),
            };
            // A faint tint of the row behind an error or a warning, so the eye finds it in
            // a long file.
            if matches!(note.severity, Severity::Error | Severity::Warning) {
                let y = y_of(*display);
                frame.full_width.push(fill(
                    snapped(
                        bounds.left(),
                        y,
                        bounds.right(),
                        bottom_of(*display, layout),
                        scale,
                    ),
                    color.opacity(INLINE_TINT),
                ));
            }
            let last = display + layout.segment_count() - 1;
            if !shown.contains(&last) {
                continue;
            }
            let end = match self.chip_bounds.iter().find(|(_, row)| *row == layout.row) {
                Some((chip, _)) => chip.right(),
                None => text_left + layout.end_x(),
            };
            let x = end + cw * crate::editor::annotations::ANNOTATION_GAP_CELLS;
            let y = y_of(last);
            let side = metrics.font_size.min(lh);
            let text_x = match icon {
                Some(_) => x + side + px(4.),
                None => x,
            };
            // Cut at the editor's edge with "…": a long message never runs under the
            // scrollbar or out of sight. With no room for a word, no note.
            let room = f32::from(note_right - text_x) / f32::from(cw).max(1.);
            let text = fit(&note.text, saturate::<usize>(room.floor().max(0.)));
            if text.is_empty() {
                continue;
            }
            if let Some(&(path, data)) = icon {
                let top = y + (lh - side) / 2.;
                frame.icons.push((
                    Bounds::new(point(x, top), size(side, side)),
                    path,
                    data,
                    color,
                ));
            }
            let line = shape_plain(text, &metrics.fonts[0], metrics.font_size, color, window);
            let right = text_x + line.width();
            inline_bounds.push((
                Bounds::from_corners(point(x, y), point(right, y + lh)),
                note.row,
                note.range.clone(),
            ));
            note_ends.push((note.row, right));
            frame.chip_text.push((point(text_x, y), line));
        }
        self.inline.known = all_notes
            .into_iter()
            .map(|note| (note.row, note.text))
            .collect();
        if inline_bounds != self.inline.bounds {
            self.inline.bounds = inline_bounds;
        }

        // Inlays: faint text on a rounded background.
        for (display, layout) in &rows {
            for range in &layout.inlays {
                let (k, x0) = layout.x_for_display_index(range.start);
                if !shown.contains(&(display + k)) {
                    continue;
                }
                let x1 = x0 + layout.shaped.x_for_index(range.end)
                    - layout.shaped.x_for_index(range.start);
                let y = y_of(display + k);
                frame.under.push(
                    fill(
                        snapped(
                            text_left + x0 - px(1.),
                            y + px(2.),
                            text_left + x1 + px(1.),
                            y + lh - px(2.),
                            scale,
                        ),
                        theme.surface.selected,
                    )
                    .corner_radii(px(3.)),
                );
            }
        }

        // Blocks: their elements are built and placed after this frame.
        let text_right = frame.text_area.right() - scrollbar_w;
        for (start, block) in self.display.blocks.in_display_range(
            &self.display.folds,
            &self.display.wraps,
            shown.clone(),
        ) {
            let top = y_of(start);
            let origin = point(text_area_left + TEXT_PAD_LEFT, top);
            let size = size(
                (text_right - origin.x).max(px(0.)),
                lh * block.height as f32,
            );
            frame
                .blocks
                .push((Bounds::new(origin, size), block.render.clone()));
        }

        // Notes after the end of lines: drawn, never part of the text.
        let right_edge = text_right;
        let mut annotation_bounds = Vec::new();
        self.drawn_notes.clear();
        for annotation in &self.annotations {
            let Some((display, layout)) = layout_of(annotation.row) else {
                continue;
            };
            let last = display + layout.segment_count() - 1;
            if !shown.contains(&last) {
                continue;
            }
            let end = match note_ends.iter().find(|(row, _)| *row == layout.row) {
                Some((_, right)) => *right,
                None => match self.chip_bounds.iter().find(|(_, row)| *row == layout.row) {
                    Some((chip, _)) => chip.right(),
                    None => text_left + layout.end_x(),
                },
            };
            let y = y_of(last);
            let line = shape_plain(
                annotation.text.clone(),
                &metrics.fonts[0],
                metrics.font_size,
                theme.text.faint,
                window,
            );
            // A note takes no room: it is cut at the view's right edge with "…" and never widens
            // the scroll width.
            let gap = f32::from(cw) * crate::editor::annotations::ANNOTATION_GAP_CELLS;
            let Some((x, room)) = crate::display_map::place_note(
                f32::from(end),
                gap,
                f32::from(line.width()),
                f32::from(right_edge),
            ) else {
                continue;
            };
            let x = px(x);
            let line = if room + 0.5 < f32::from(line.width()) {
                let ellipsis = shape_plain(
                    "…",
                    &metrics.fonts[0],
                    metrics.font_size,
                    theme.text.faint,
                    window,
                );
                let keep = (px(room) - ellipsis.width()).max(px(0.));
                let cut = line.index_for_x(keep).unwrap_or(0);
                let text = annotation.text.get(..cut).unwrap_or("");
                shape_plain(
                    format!("{text}…"),
                    &metrics.fonts[0],
                    metrics.font_size,
                    theme.text.faint,
                    window,
                )
            } else {
                line
            };
            annotation_bounds.push((
                annotation.row,
                Bounds::new(point(x, y), size(line.width(), lh)),
            ));
            self.drawn_notes.push(line.text.clone());
            frame.chip_text.push((point(x, y), line));
        }
        if annotation_bounds != self.annotation_bounds {
            self.annotation_bounds = annotation_bounds;
            // The cards over the notes are placed by the next render.
            cx.notify();
        }

        // Whitespace markers.
        if self.options.render_whitespace != RenderWhitespace::None {
            self.push_whitespace(
                &rows, &rope, text_left, &y_of, cw, lh, &theme, scale, &mut frame,
            );
        }

        // Diagnostic squiggles.
        if !diagnostics.is_empty() {
            // Sorted by start only (ends are not monotonic: a long diagnostic can start
            // early and reach into the viewport), so skip by end, stop by start.
            for d in diagnostics.iter() {
                if d.range.start > visible_bytes.end {
                    break;
                }
                if d.range.end < visible_bytes.start {
                    continue;
                }
                let color = match d.severity {
                    Severity::Error => theme.status.error,
                    Severity::Warning => theme.status.warning,
                    Severity::Info => theme.status.info,
                    Severity::Hint => theme.text.faint,
                };
                let range = d.range.clone();
                for (display, layout) in &rows {
                    let line_end = layout.line_start + layout.line_len;
                    if range.end < layout.line_start || range.start > line_end {
                        continue;
                    }
                    let baseline = baseline_offset(&layout.shaped, lh, metrics.font_size);
                    for (k, piece) in layout.segment_ranges(&range) {
                        let x0 = x_at(layout, k, piece.start);
                        let x1 = x_at(layout, k, piece.end).max(x0 + cw);
                        frame.underlines.push((
                            point(x0, y_of(*display + k) + baseline + px(1.5)),
                            x1 - x0,
                            UnderlineStyle {
                                thickness: px(1.),
                                color: Some(color),
                                wavy: d.severity != Severity::Hint,
                            },
                        ));
                    }
                }
            }
        }

        // Link underlines: straight, under the link's text only.
        for (range, color) in &link_marks {
            for (display, layout) in &rows {
                let line_end = layout.line_start + layout.line_len;
                if range.end <= layout.line_start || range.start > line_end {
                    continue;
                }
                let baseline = baseline_offset(&layout.shaped, lh, metrics.font_size);
                for (k, piece) in layout.segment_ranges(range) {
                    let x0 = x_at(layout, k, piece.start);
                    let x1 = x_at(layout, k, piece.end);
                    if x1 <= x0 {
                        continue;
                    }
                    frame.underlines.push((
                        point(x0, y_of(*display + k) + baseline + px(1.5)),
                        x1 - x0,
                        UnderlineStyle {
                            thickness: px(1.),
                            color: Some(*color),
                            wavy: false,
                        },
                    ));
                }
            }
        }

        // IME composition underline (at every caret).
        for marked in self.marked.clone() {
            let Some((display, layout)) = layout_of(rope.row_of(marked.start)) else {
                continue;
            };
            let baseline = baseline_offset(&layout.shaped, lh, metrics.font_size);
            let marked = marked.start..marked.end.min(layout.line_start + layout.line_len);
            for (k, piece) in layout.segment_ranges(&marked) {
                let x0 = x_at(layout, k, piece.start);
                let x1 = x_at(layout, k, piece.end);
                frame.underlines.push((
                    point(x0, y_of(*display + k) + baseline + px(1.)),
                    (x1 - x0).max(px(1.)),
                    UnderlineStyle {
                        thickness: px(1.),
                        color: Some(theme.text.primary),
                        wavy: false,
                    },
                ));
            }
        }

        // Carets.
        if focused && self.window_active {
            self.push_carets(
                &rows, &rope, text_left, text_top, cw, lh, &metrics, &theme, glide, animations,
                now, scale, &mut frame, cx,
            );
        } else {
            self.blink_task = None;
        }

        // Gutter.
        self.push_gutter(
            &rows,
            &rope,
            &y_of,
            &metrics,
            &theme,
            dot_center_x,
            numbers_right,
            bar_x,
            fold_left,
            fold_ranges.as_deref(),
            &diagnostics,
            &hunks,
            scale,
            &mut frame,
            window,
        );

        // Scrollbar.
        let scrollbar = self.push_scrollbar(
            bounds,
            scrollbar_w,
            content_h,
            viewport_h,
            max_y,
            display_rows,
            &rope,
            &diagnostics,
            &hunks,
            &theme,
            scale,
            &mut frame,
            cx,
        );
        frame.scrollbar_area = scrollbar.as_ref().map(|s| s.track);

        self.geometry = Some(Geometry {
            bounds,
            text_left,
            text_top,
            text_area_left,
            line_height: lh,
            cell_width: cw,
            rows,
            display_rows,
            viewport_rows: saturate::<usize>((viewport_h / lh_f).floor().max(1.)),
            fold_zone: fold_left..fold_left + px(FOLD_ZONE),
            scrollbar,
        });
        if scrolled {
            cx.emit(crate::EditorEvent::Scrolled);
        }
        frame
    }

    /// The bracket pair next to the primary caret (syntax-aware when possible).
    fn bracket_pair(&self, cx: &App) -> Option<(Range<usize>, Range<usize>)> {
        let primary = self.selections.primary();
        if !primary.is_empty() || self.selections.len() > 1 {
            return None;
        }
        let doc = self.document.read(cx);
        let head = primary.head;
        if let Some(tree) = doc.syntax_tree() {
            let m = tree.matching_bracket(head)?;
            return Some((m.open, m.close));
        }
        let m = doc.text_editor().matching_bracket()?;
        Some((m.open, m.close))
    }

    /// Occurrences of the word under the caret (or of a short single-line selection) in
    /// `visible`, excluding the selections themselves.
    fn occurrences(
        &self,
        rope: &glint_text::Rope,
        visible: Range<usize>,
        cx: &App,
    ) -> Vec<Range<usize>> {
        let doc = self.document.read(cx);
        let primary = self.selections.primary();
        let (pattern, whole_word) = if primary.is_empty() {
            match doc.text_editor().word_at(primary.head) {
                Some(word) => (rope.text_in(word), true),
                None => return Vec::new(),
            }
        } else {
            let range = primary.range();
            if range.len() > 200 || rope.row_of(range.start) != rope.row_of(range.end) {
                return Vec::new();
            }
            let text = rope.text_in(range);
            if text.trim().is_empty() {
                return Vec::new();
            }
            (text, false)
        };
        let query = SearchQuery {
            pattern,
            is_regex: false,
            case_sensitive: true,
            whole_word,
        };
        let separators = &doc.text_editor().config().word_separators;
        let Ok(searcher) = Searcher::with_word_separators(&query, separators) else {
            return Vec::new();
        };
        let found = searcher.find_all(rope, visible, 1000);
        if found.len() < 2
            && !found.is_empty()
            && self.selections.iter().any(|s| s.range() == found[0])
        {
            return Vec::new();
        }
        found
            .into_iter()
            .filter(|r| !self.selections.iter().any(|s| s.range() == *r))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn push_range_quads(
        &self,
        range: &Range<usize>,
        rows: &[(usize, RowLayout)],
        rope: &glint_text::Rope,
        text_left: Pixels,
        y_of: &dyn Fn(usize) -> Pixels,
        cw: Pixels,
        lh: Pixels,
        color: Hsla,
        radius: Pixels,
        scale: f32,
        out: &mut Vec<PaintQuad>,
    ) {
        let start_row = rope.row_of(range.start);
        let end_row = rope.row_of(range.end);
        let first = rows.partition_point(|(_, l)| l.row < start_row);
        for (display, layout) in rows.iter().skip(first) {
            if layout.row > end_row {
                break;
            }
            let line_end = layout.line_start + layout.line_len;
            let clamped =
                range.start.max(layout.line_start)..range.end.min(line_end).max(layout.line_start);
            for (k, piece) in layout.segment_ranges(&clamped) {
                let x0 = text_left + layout.x_on_segment(k, piece.start, cw);
                let mut x1 = text_left + layout.x_on_segment(k, piece.end, cw);
                if x1 <= x0 {
                    x1 = x0 + cw * 0.5;
                }
                let y = y_of(*display + k);
                out.push(
                    fill(snapped(x0, y + px(1.), x1, y + lh - px(1.), scale), color)
                        .corner_radii(radius),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_indent_guides(
        &self,
        rows: &[(usize, RowLayout)],
        rope: &glint_text::Rope,
        tab: usize,
        text_left: Pixels,
        y_of: &dyn Fn(usize) -> Pixels,
        cw: Pixels,
        lh: Pixels,
        theme: &Theme,
        scale: f32,
        frame: &mut Frame,
    ) {
        let tab = tab.max(1);
        let line_count = rope.line_count();
        const SCAN: usize = 200;
        // Indent of a row; blank rows take the smaller of their neighbors' indents.
        let resolve = |row: usize| -> usize {
            if let Some(i) = indent_columns(rope, row, tab) {
                return i;
            }
            let up = (row.saturating_sub(SCAN)..row)
                .rev()
                .find_map(|r| indent_columns(rope, r, tab))
                .unwrap_or(0);
            let down = (row + 1..(row + SCAN).min(line_count))
                .find_map(|r| indent_columns(rope, r, tab))
                .unwrap_or(0);
            up.min(down)
        };
        let indents: Vec<usize> = rows.iter().map(|(_, l)| resolve(l.row)).collect();

        // The active guide: the block around the primary caret.
        let head_row = rope.row_of(self.selections.primary().head);
        let head_indent = resolve(head_row);
        let next_indent = if head_row + 1 < line_count {
            resolve(head_row + 1)
        } else {
            0
        };
        let active_col = if next_indent > head_indent {
            Some(head_indent)
        } else {
            head_indent.checked_sub(tab).map(|c| c - c % tab)
        };
        let active_rows = active_col.map(|col| {
            let mut start = head_row;
            while start > 0 && head_row - start < 2000 && resolve(start - 1) > col {
                start -= 1;
            }
            if next_indent > head_indent {
                start = head_row + 1;
            }
            let mut end = head_row;
            while end + 1 < line_count && end - head_row < 2000 && resolve(end + 1) > col {
                end += 1;
            }
            (col, start..=end)
        });

        let max_levels = indents.iter().copied().max().unwrap_or(0) / tab;
        for level in 0..max_levels {
            let col = level * tab;
            let x = snap(text_left + cw * col as f32, scale);
            let mut run: Option<(usize, usize, bool)> = None; // (first idx, last idx, active)
            let flush = |run: Option<(usize, usize, bool)>, frame: &mut Frame| {
                if let Some((a, b, active)) = run {
                    let y0 = y_of(rows[a].0);
                    // Through the continuation rows of a wrapped last row too.
                    let y1 = y_of(rows[b].0) + lh * rows[b].1.segment_count() as f32;
                    let color = if active {
                        theme.editor.indent_guide_active
                    } else {
                        theme.editor.indent_guide
                    };
                    frame
                        .under
                        .push(fill(snapped(x, y0, x + px(1.), y1, scale), color));
                }
            };
            for (i, (_, layout)) in rows.iter().enumerate() {
                let has = indents[i] > col;
                let active = active_rows
                    .as_ref()
                    .is_some_and(|(c, r)| *c == col && r.contains(&layout.row));
                match (&mut run, has) {
                    (Some((_, last, a)), true) if *a == active && *last + 1 == i => *last = i,
                    (_, true) => {
                        flush(run.take(), frame);
                        run = Some((i, i, active));
                    }
                    (_, false) => flush(run.take(), frame),
                }
            }
            flush(run, frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_whitespace(
        &self,
        rows: &[(usize, RowLayout)],
        rope: &glint_text::Rope,
        text_left: Pixels,
        y_of: &dyn Fn(usize) -> Pixels,
        cw: Pixels,
        lh: Pixels,
        theme: &Theme,
        scale: f32,
        frame: &mut Frame,
    ) {
        let mode = self.options.render_whitespace;
        let color = theme.editor.whitespace;
        let dot = px(2.);
        for (display, layout) in rows {
            if layout.line_len == 0 {
                continue;
            }
            let row_end = layout.line_start + layout.line_len;
            if mode == RenderWhitespace::Selection
                && !self
                    .selections
                    .iter()
                    .any(|s| !s.is_empty() && s.start() < row_end && s.end() > layout.line_start)
            {
                continue;
            }
            // Only the rendered prefix (a minified file can be one 100 MB line).
            let line = rope.text_in(layout.line_start..layout.line_start + layout.buffer_len);
            let line = line.as_str();
            let trailing_start = line.trim_end_matches([' ', '\t']).len();
            let bytes = line.as_bytes();
            for (i, &b) in bytes.iter().enumerate() {
                if b != b' ' && b != b'\t' {
                    continue;
                }
                let offset = layout.line_start + i;
                let show = match mode {
                    RenderWhitespace::None => false,
                    RenderWhitespace::All => true,
                    RenderWhitespace::Trailing => i >= trailing_start,
                    RenderWhitespace::Selection => self
                        .selections
                        .iter()
                        .any(|s| s.start() <= offset && offset < s.end()),
                    RenderWhitespace::Boundary => {
                        let prev = i.checked_sub(1).map(|p| bytes[p]);
                        let next = bytes.get(i + 1).copied();
                        let single_inner = b == b' '
                            && prev.is_some_and(|p| p != b' ' && p != b'\t')
                            && next.is_some_and(|n| n != b' ' && n != b'\t');
                        !single_inner || i >= trailing_start
                    }
                };
                if !show {
                    continue;
                }
                let (k, x0) = layout.position(offset, false, cw);
                let x0 = text_left + x0;
                let x1 = text_left + layout.x_on_segment(k, offset + 1, cw);
                let cy = y_of(*display + k) + lh / 2.;
                if b == b' ' {
                    let cx = (x0 + x1) / 2.;
                    frame.over.push(
                        fill(
                            snapped(
                                cx - dot / 2.,
                                cy - dot / 2.,
                                cx + dot / 2.,
                                cy + dot / 2.,
                                scale,
                            ),
                            color,
                        )
                        .corner_radii(dot),
                    );
                } else {
                    frame.over.push(fill(
                        snapped(x0 + px(2.), cy, x1 - px(3.), cy + px(1.), scale),
                        color,
                    ));
                    frame.over.push(fill(
                        snapped(x1 - px(4.), cy - px(2.), x1 - px(3.), cy + px(3.), scale),
                        color,
                    ));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_carets(
        &mut self,
        rows: &[(usize, RowLayout)],
        rope: &glint_text::Rope,
        text_left: Pixels,
        text_top: Pixels,
        cw: Pixels,
        lh: Pixels,
        metrics: &Metrics,
        theme: &Theme,
        glide: bool,
        animations: bool,
        now: Instant,
        scale: f32,
        frame: &mut Frame,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let tab = self.document.read(cx).tab_size();
        let upstream = self.upstream_heads();
        // Content positions of every caret (x from the text origin, y from row 0).
        let mut targets = Vec::with_capacity(self.selections.len());
        let mut widths = Vec::with_capacity(self.selections.len());
        for sel in self.selections.iter() {
            let row = rope.row_of(sel.head);
            if self.display.folds.is_hidden(row) {
                continue;
            }
            let up = upstream.contains(&sel.head);
            let display = self.display_of(row);
            let (seg, x, w) = match rows.binary_search_by_key(&row, |(_, l)| l.row) {
                Ok(i) => {
                    let layout = &rows[i].1;
                    let (seg, x) = layout.position(sel.head, up, cw);
                    let next = rope.next_grapheme_boundary(sel.head);
                    let w =
                        if next > sel.head && next <= layout.line_start + layout.segment_end(seg) {
                            (layout.x_on_segment(seg, next, cw) - x).max(px(1.))
                        } else {
                            cw
                        };
                    (seg, x, w)
                }
                Err(_) => {
                    let (_, seg) = self.wrap_position(rope, sel.head, up);
                    let column = self.visual_column(rope, sel.head, up, tab);
                    (seg, cw * column as f32, cw)
                }
            };
            targets.push((f32::from(x), (display + seg) as f32 * f32::from(lh)));
            widths.push(w);
        }
        let max_jump = self.viewport_height().max(f32::from(lh));
        let (shown, gliding) =
            self.glide
                .update(&targets, glide, theme.motion.caret_glide, max_jump, now);
        if gliding {
            frame.animate = true;
        }
        let blink = if animations && self.drag.is_none() {
            motion::blink(
                self.options.cursor_blinking,
                now.saturating_duration_since(self.last_input),
                theme.motion.caret_blink_period,
                theme.motion.caret_blink_delay,
            )
        } else {
            motion::blink(
                crate::options::CursorBlinking::Solid,
                Default::default(),
                theme.motion.caret_blink_period,
                theme.motion.caret_blink_delay,
            )
        };
        match blink.wake {
            Wake::Frame => frame.animate = true,
            Wake::After(delay) => self.schedule_wake(delay, cx),
            Wake::Never => {}
        }
        if blink.opacity <= 0.01 {
            return;
        }
        let color = theme.editor.caret_top.opacity(blink.opacity);
        let caret_h = (lh - px(4.)).min(metrics.font_size * 1.5).max(px(4.)) * blink.scale;
        let inset = (lh - caret_h) / 2.;
        for ((x, y), w) in shown.iter().zip(widths) {
            let left = text_left + px(*x);
            let top = text_top + px(*y);
            let q = match self.options.cursor_style {
                CaretStyle::Line | CaretStyle::LineThin => {
                    let width = if self.options.cursor_style == CaretStyle::LineThin {
                        px(1.)
                    } else {
                        px(self.options.cursor_width.clamp(1., 8.))
                    };
                    let x0 = snap(left - width / 2., scale);
                    fill(
                        snapped(x0, top + inset, x0 + width, top + inset + caret_h, scale),
                        color,
                    )
                    .corner_radii(px(1.))
                }
                CaretStyle::Block => fill(
                    snapped(left, top + inset, left + w, top + inset + caret_h, scale),
                    color.opacity(0.55),
                )
                .corner_radii(px(2.)),
                CaretStyle::BlockOutline => quad(
                    snapped(left, top + inset, left + w, top + inset + caret_h, scale),
                    px(2.),
                    transparent_black(),
                    px(1.),
                    color,
                    BorderStyle::default(),
                ),
                CaretStyle::Underline | CaretStyle::UnderlineThin => {
                    let t = if self.options.cursor_style == CaretStyle::UnderlineThin {
                        px(1.)
                    } else {
                        px(2.)
                    };
                    let bottom = top + inset + caret_h;
                    fill(snapped(left, bottom - t, left + w, bottom, scale), color)
                }
            };
            frame.carets.push(q);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_gutter(
        &mut self,
        rows: &[(usize, RowLayout)],
        rope: &glint_text::Rope,
        y_of: &dyn Fn(usize) -> Pixels,
        metrics: &Metrics,
        theme: &Theme,
        dot_center_x: Pixels,
        numbers_right: Pixels,
        bar_x: Pixels,
        fold_left: Pixels,
        fold_ranges: Option<&[glint_syntax::FoldRange]>,
        diagnostics: &Arc<[crate::Diagnostic]>,
        hunks: &Arc<[crate::GutterHunk]>,
        scale: f32,
        frame: &mut Frame,
        window: &mut Window,
    ) {
        let lh = metrics.line_height;
        // Selections are sorted, so their head rows are too (binary search per row).
        let mut head_rows: Vec<usize> = self
            .selections
            .iter()
            .map(|s| rope.row_of(s.head))
            .collect();
        head_rows.dedup();
        let primary_row = rope.row_of(self.selections.primary().head);
        // Line numbers.
        if self.options.line_numbers != LineNumbers::Off {
            for (display, layout) in rows {
                let active = head_rows.binary_search(&layout.row).is_ok();
                let number = match self.options.line_numbers {
                    LineNumbers::Relative if layout.row != primary_row => {
                        layout.row.abs_diff(primary_row)
                    }
                    _ => layout.row + 1,
                };
                let color = if active {
                    theme.editor.line_number_active
                } else {
                    theme.editor.line_number
                };
                let text = self.numbers.get(number);
                let line = shape_plain(
                    text,
                    &metrics.fonts[0],
                    metrics.gutter_font_size,
                    color,
                    window,
                );
                let x = numbers_right - line.width();
                frame.gutter_lines.push((point(x, y_of(*display)), line));
            }
        }
        // Diagnostic dots (most severe per row).
        if !diagnostics.is_empty() && !rows.is_empty() {
            let first_row = rows[0].1.row;
            let last = &rows[rows.len() - 1].1;
            let (visible_start, visible_end) =
                (rows[0].1.line_start, last.line_start + last.line_len);
            let mut per_row: Vec<(usize, Severity)> = Vec::new();
            // Dots sit on the start row; diagnostics are sorted by start.
            let first = diagnostics.partition_point(|d| d.range.start < visible_start);
            for d in diagnostics[first..].iter() {
                if d.range.start > visible_end {
                    break;
                }
                let row = rope.row_of(d.range.start);
                if row < first_row || row > last.row {
                    continue;
                }
                match per_row.iter_mut().find(|(r, _)| *r == row) {
                    Some((_, s)) => *s = (*s).min(d.severity),
                    None => per_row.push((row, d.severity)),
                }
            }
            for (row, severity) in per_row {
                let Ok(i) = rows.binary_search_by_key(&row, |(_, l)| l.row) else {
                    continue;
                };
                let color = match severity {
                    Severity::Error => theme.status.error,
                    Severity::Warning => theme.status.warning,
                    Severity::Info => theme.status.info,
                    Severity::Hint => theme.text.faint,
                };
                let cy = y_of(rows[i].0) + lh / 2.;
                let r = px(3.);
                frame.gutter_quads.push(
                    fill(
                        snapped(dot_center_x - r, cy - r, dot_center_x + r, cy + r, scale),
                        color,
                    )
                    .corner_radii(r),
                );
            }
        }
        // Git change bars.
        if !hunks.is_empty() && !rows.is_empty() {
            let first_row = rows[0].1.row;
            let last_row = rows[rows.len() - 1].1.row;
            for hunk in hunks.iter() {
                let color = match hunk.kind {
                    HunkKind::Added => theme.git.added,
                    HunkKind::Modified => theme.git.modified,
                    HunkKind::Deleted => theme.git.deleted,
                };
                if hunk.kind == HunkKind::Deleted || hunk.rows.is_empty() {
                    let row = hunk.rows.start;
                    if row < first_row || row > last_row + 1 {
                        continue;
                    }
                    let y = match rows.binary_search_by_key(&row, |(_, l)| l.row) {
                        Ok(i) => y_of(rows[i].0),
                        Err(i) if i > 0 => {
                            y_of(rows[i - 1].0) + lh * rows[i - 1].1.segment_count() as f32
                        }
                        Err(_) => continue,
                    };
                    // A wedge pointing at the gap where lines were removed.
                    let x = snap(bar_x, scale);
                    frame.gutter_paths.push((
                        vec![
                            point(x, y - px(4.5)),
                            point(x + px(5.), y),
                            point(x, y + px(4.5)),
                        ],
                        color,
                    ));
                    continue;
                }
                if hunk.rows.end <= first_row || hunk.rows.start > last_row {
                    continue;
                }
                let mut run: Option<(Pixels, Pixels)> = None;
                for (display, layout) in rows {
                    let inside = hunk.rows.contains(&layout.row);
                    let y = y_of(*display);
                    // The bar covers every screen row of a wrapped line.
                    let bottom = y + lh * layout.segment_count() as f32;
                    match (&mut run, inside) {
                        (Some((_, end)), true) if *end == y => *end = bottom,
                        (_, true) => {
                            if let Some((a, b)) = run.take() {
                                frame.gutter_quads.push(
                                    fill(snapped(bar_x, a, bar_x + px(BAR_WIDTH), b, scale), color)
                                        .corner_radii(px(1.5)),
                                );
                            }
                            run = Some((y, bottom));
                        }
                        (_, false) => {
                            if let Some((a, b)) = run.take() {
                                frame.gutter_quads.push(
                                    fill(snapped(bar_x, a, bar_x + px(BAR_WIDTH), b, scale), color)
                                        .corner_radii(px(1.5)),
                                );
                            }
                        }
                    }
                }
                if let Some((a, b)) = run {
                    frame.gutter_quads.push(
                        fill(snapped(bar_x, a, bar_x + px(BAR_WIDTH), b, scale), color)
                            .corner_radii(px(1.5)),
                    );
                }
            }
        }
        // Fold chevrons: folded headers always, foldable rows while hovering the gutter.
        let chevron = px(CHEVRON_SIZE);
        let chevron_x = fold_left + (px(FOLD_ZONE) - chevron) / 2.;
        for (display, layout) in rows {
            let folded = self.display.folds.fold_at(layout.row).is_some();
            let foldable = fold_ranges.is_some_and(|ranges| {
                ranges
                    .binary_search_by_key(&layout.row, |r| r.start_row)
                    .is_ok()
            });
            if folded || foldable {
                let y = y_of(*display) + (lh - chevron) / 2.;
                let color = if folded {
                    theme.text.muted
                } else {
                    theme.text.faint
                };
                frame.chevrons.push((
                    Bounds::new(
                        point(snap(chevron_x, scale), snap(y, scale)),
                        size(chevron, chevron),
                    ),
                    folded,
                    color,
                ));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_scrollbar(
        &mut self,
        bounds: Bounds<Pixels>,
        width: Pixels,
        content_h: f32,
        viewport_h: f32,
        max_y: f32,
        display_rows: usize,
        rope: &glint_text::Rope,
        diagnostics: &Arc<[crate::Diagnostic]>,
        hunks: &Arc<[crate::GutterHunk]>,
        theme: &Theme,
        scale: f32,
        frame: &mut Frame,
        cx: &App,
    ) -> Option<ScrollbarGeometry> {
        if content_h <= viewport_h + 1. || max_y <= 0. {
            return None;
        }
        let track = Bounds::new(
            point(bounds.right() - width, bounds.top()),
            size(width, bounds.size.height),
        );
        let track_h = f32::from(track.size.height);
        let thumb_h = (viewport_h / content_h * track_h).clamp(MIN_THUMB.min(track_h), track_h);
        let thumb_y = self.scroll.y / max_y * (track_h - thumb_h);
        let hovered = self.hover.over_scrollbar;
        if hovered {
            frame.scrollbar.push(fill(track, theme.surface.hover));
            frame.scrollbar.push(fill(
                snapped(
                    track.left(),
                    track.top(),
                    track.left() + px(1.),
                    track.bottom(),
                    scale,
                ),
                theme.border.divider,
            ));
        }
        // Markers: git hunks, find matches and problems are cached until one of their
        // inputs changes (an idle frame with 20k find matches must stay cheap); caret
        // markers are recomputed every frame.
        let key = MarkerKey {
            version: self.document.read(cx).version(),
            folds: self.display.folds.generation(),
            wraps: self.display.wraps.generation(),
            blocks: self.display.blocks.generation(),
            display_rows,
            track_h: f32::from(track.size.height).to_bits(),
            scale: scale.to_bits(),
            matches: self.find.open.then(|| self.find.matches.clone()),
            diagnostics: diagnostics.clone(),
            hunks: hunks.clone(),
            colors: marker_colors_key(theme),
        };
        let rows = display_rows.max(1) as f32;
        let display_map = &self.display;
        let y_for_row = |row: usize| -> f32 {
            let display = display_map.row_to_display(row) as f32;
            (display / rows * track_h).min(track_h - 2.)
        };
        let cached = match &self.markers {
            Some((k, markers)) if *k == key => markers.clone(),
            _ => {
                let markers = Arc::new(compute_markers(
                    &y_for_row,
                    rope,
                    &self.find,
                    diagnostics,
                    hunks,
                    theme,
                    scale,
                ));
                self.markers = Some((key, markers.clone()));
                markers
            }
        };
        let w = f32::from(width);
        let mut markers = Vec::with_capacity(cached.len() + 16);
        for m in cached.iter() {
            let y = track.top() + px(m.y);
            markers.push(fill(
                snapped(
                    track.left() + px(w * m.lane.0),
                    y,
                    track.left() + px(w * m.lane.1),
                    y + px(m.h),
                    scale,
                ),
                m.color,
            ));
        }
        let mut seen: std::collections::HashSet<i32> = std::collections::HashSet::new();
        for sel in self.selections.iter().take(500) {
            let y = track.top() + px(y_for_row(rope.row_of(sel.head)));
            if seen.insert(saturate::<i32>(f32::from(y) * scale)) {
                markers.push(fill(
                    snapped(
                        track.left() + px(w * 0.1),
                        y,
                        track.left() + px(w * 0.9),
                        y + px(1.),
                        scale,
                    ),
                    theme.text.muted.opacity(0.6),
                ));
            }
        }
        frame.scrollbar.extend(markers);
        let thumb_w = if hovered { px(8.) } else { px(6.) };
        let thumb = Bounds::new(
            point(
                track.left() + (width - thumb_w) / 2.,
                track.top() + px(thumb_y),
            ),
            size(thumb_w, px(thumb_h)),
        );
        let color = if hovered {
            theme.editor.scrollbar_thumb_hover
        } else {
            theme.editor.scrollbar_thumb
        };
        frame.scrollbar.push(
            fill(
                snapped(
                    thumb.left(),
                    thumb.top() + px(2.),
                    thumb.right(),
                    thumb.bottom() - px(2.),
                    scale,
                ),
                color,
            )
            .corner_radii(thumb_w / 2.),
        );
        Some(ScrollbarGeometry {
            track,
            thumb: Bounds::new(
                point(track.left(), track.top() + px(thumb_y)),
                size(width, px(thumb_h)),
            ),
            max_scroll: max_y,
        })
    }
}

/// Everything the cached scrollbar markers depend on. The lists are held (and compared
/// by pointer), so a freed list can never alias a new one.
#[derive(Clone, Debug)]
pub(crate) struct MarkerKey {
    version: u64,
    folds: u64,
    wraps: u64,
    blocks: u64,
    display_rows: usize,
    track_h: u32,
    scale: u32,
    matches: Option<Arc<[Range<usize>]>>,
    diagnostics: Arc<[crate::Diagnostic]>,
    hunks: Arc<[crate::GutterHunk]>,
    colors: u64,
}

impl PartialEq for MarkerKey {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
            && self.folds == other.folds
            && self.wraps == other.wraps
            && self.blocks == other.blocks
            && self.display_rows == other.display_rows
            && self.track_h == other.track_h
            && self.scale == other.scale
            && self.colors == other.colors
            && Arc::ptr_eq(&self.diagnostics, &other.diagnostics)
            && Arc::ptr_eq(&self.hunks, &other.hunks)
            && match (&self.matches, &other.matches) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// One scrollbar marker: lane as fractions of the track width, y and height in pixels
/// from the track top.
#[derive(Clone, Debug)]
pub(crate) struct Marker {
    lane: (f32, f32),
    y: f32,
    h: f32,
    color: Hsla,
}

fn marker_colors_key(theme: &Theme) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in [
        theme.git.added,
        theme.git.modified,
        theme.git.deleted,
        theme.status.warning,
        theme.status.error,
    ] {
        for v in [c.h, c.s, c.l, c.a] {
            v.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

/// Git, find and problem markers, one per device-pixel row and lane (a huge match list
/// stays cheap to paint).
fn compute_markers(
    y_for_row: &dyn Fn(usize) -> f32,
    rope: &glint_text::Rope,
    find: &crate::editor::FindState,
    diagnostics: &[crate::Diagnostic],
    hunks: &[crate::GutterHunk],
    theme: &Theme,
    scale: f32,
) -> Vec<Marker> {
    let mut seen: std::collections::HashSet<(u8, i32)> = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut mark = |lane_id: u8, lane: (f32, f32), y: f32, h: f32, color: Hsla| {
        if seen.insert((lane_id, saturate::<i32>(y * scale))) {
            out.push(Marker { lane, y, h, color });
        }
    };
    for hunk in hunks {
        let color = match hunk.kind {
            HunkKind::Added => theme.git.added,
            HunkKind::Modified => theme.git.modified,
            HunkKind::Deleted => theme.git.deleted,
        };
        let y0 = y_for_row(hunk.rows.start);
        let y1 = if hunk.rows.is_empty() {
            y0 + 2.
        } else {
            y_for_row(hunk.rows.end.saturating_sub(1)) + 2.
        };
        mark(0, (0.15, 0.4), y0, (y1 - y0).max(2.), color);
    }
    if find.open {
        let step = (find.matches.len() / 4000).max(1);
        let color = theme.status.warning.opacity(0.8);
        for m in find.matches.iter().step_by(step) {
            mark(1, (0.3, 0.75), y_for_row(rope.row_of(m.start)), 2., color);
        }
    }
    for d in diagnostics {
        let color = match d.severity {
            Severity::Error => theme.status.error,
            Severity::Warning => theme.status.warning,
            _ => continue,
        };
        mark(
            2,
            (0.6, 0.85),
            y_for_row(rope.row_of(d.range.start)),
            2.,
            color,
        );
    }
    merge_markers(out, 1. / scale.max(1.))
}

/// Merges markers of one lane and color that touch vertically into a single quad, so a
/// file full of matches paints a handful of bars instead of thousands of quads.
fn merge_markers(mut markers: Vec<Marker>, gap: f32) -> Vec<Marker> {
    let lane_key = |m: &Marker| (m.lane.0.to_bits(), m.lane.1.to_bits());
    markers.sort_by(|a, b| lane_key(a).cmp(&lane_key(b)).then(a.y.total_cmp(&b.y)));
    let mut out: Vec<Marker> = Vec::with_capacity(markers.len());
    for m in markers {
        if let Some(last) = out.last_mut()
            && lane_key(last) == lane_key(&m)
            && last.color == m.color
            && m.y <= last.y + last.h + gap
        {
            last.h = last.h.max(m.y + m.h - last.y);
            continue;
        }
        out.push(m);
    }
    out
}

/// Distance from a row's top to its text baseline.
fn baseline_offset(line: &ShapedLine, line_height: Pixels, font_size: Pixels) -> Pixels {
    let (ascent, descent) = if line.ascent > px(0.) {
        (line.ascent, line.descent)
    } else {
        (font_size * 0.8, font_size * 0.2)
    };
    (line_height - ascent - descent) / 2. + ascent
}

/// The element of an [`Editor`]; created by its `render`.
pub(crate) struct EditorElement {
    editor: Entity<Editor>,
    focus: FocusHandle,
}

impl EditorElement {
    pub(crate) fn new(editor: Entity<Editor>, focus: FocusHandle) -> Self {
        Self { editor, focus }
    }
}

/// State carried from prepaint to paint.
pub(crate) struct Prepainted {
    hitbox: Hitbox,
    text_hitbox: Hitbox,
    scrollbar_hitbox: Option<Hitbox>,
    frame: Frame,
    /// The elements of the blocks in view, placed.
    blocks: Vec<AnyElement>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.flex_grow = 1.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let focused = self.focus.is_focused(window);
        let frame = self.editor.update(cx, |editor, cx| {
            editor.layout_frame(bounds, focused, window, cx)
        });
        let text_hitbox = window.insert_hitbox(frame.text_area, HitboxBehavior::Normal);
        // Blocks go over the text's hitbox, so they get the pointer over them.
        let mut frame = frame;
        let blocks = frame
            .blocks
            .drain(..)
            .map(|(bounds, render)| {
                let mut element = render(window, cx);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: frame.text_mask,
                    }),
                    |window| {
                        element.prepaint_as_root(
                            bounds.origin,
                            bounds.size.map(AvailableSpace::Definite),
                            window,
                            cx,
                        );
                    },
                );
                element
            })
            .collect();
        let scrollbar_hitbox = frame
            .scrollbar_area
            .map(|area| window.insert_hitbox(area, HitboxBehavior::Normal));
        Prepainted {
            hitbox,
            text_hitbox,
            scrollbar_hitbox,
            frame,
            blocks,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let frame = &mut state.frame;
        let lh = frame.line_height;
        window.paint_quad(fill(bounds, frame.background).corner_radii(Corners {
            bottom_left: frame.bottom_corner_radius,
            bottom_right: frame.bottom_corner_radius,
            ..Corners::default()
        }));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in frame.full_width.drain(..) {
                window.paint_quad(q);
            }
            window.with_content_mask(
                Some(ContentMask {
                    bounds: frame.text_mask,
                }),
                |window| {
                    for q in frame.under.drain(..) {
                        window.paint_quad(q);
                    }
                    for (origin, line) in &frame.lines {
                        if let Err(e) = line.paint(*origin, lh, TextAlign::Left, None, window, cx) {
                            log::debug!("editor line paint failed: {e}");
                        }
                    }
                    for q in frame.over.drain(..) {
                        window.paint_quad(q);
                    }
                    for (origin, line) in &frame.chip_text {
                        line.paint(*origin, lh, TextAlign::Left, None, window, cx)
                            .ok();
                    }
                    for (b, path, data, color) in &frame.icons {
                        window
                            .paint_svg(
                                *b,
                                (*path).into(),
                                Some(*data),
                                TransformationMatrix::unit(),
                                *color,
                                cx,
                            )
                            .ok();
                    }
                    for (origin, width, style) in &frame.underlines {
                        window.paint_underline(*origin, *width, style);
                    }
                    for q in frame.carets.drain(..) {
                        window.paint_quad(q);
                    }
                    for block in &mut state.blocks {
                        block.paint(window, cx);
                    }
                    if let Some((origin, line)) = &frame.message {
                        line.paint(*origin, lh, TextAlign::Left, None, window, cx)
                            .ok();
                    }
                },
            );
            window.with_content_mask(
                Some(ContentMask {
                    bounds: frame.gutter_mask,
                }),
                |window| {
                    for q in frame.gutter_quads.drain(..) {
                        window.paint_quad(q);
                    }
                    for (points, color) in frame.gutter_paths.drain(..) {
                        let mut builder = PathBuilder::fill();
                        builder.add_polygon(&points, true);
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, color);
                        }
                    }
                    for (origin, line) in &frame.gutter_lines {
                        line.paint(*origin, lh, TextAlign::Left, None, window, cx)
                            .ok();
                    }
                    for (b, folded, color) in &frame.chevrons {
                        let (path, data) = if *folded {
                            ("glint-editor/chevron-right.svg", CHEVRON_RIGHT)
                        } else {
                            ("glint-editor/chevron-down.svg", CHEVRON_DOWN)
                        };
                        window
                            .paint_svg(
                                *b,
                                path.into(),
                                Some(data),
                                TransformationMatrix::unit(),
                                *color,
                                cx,
                            )
                            .ok();
                    }
                },
            );
            for q in frame.scrollbar.drain(..) {
                window.paint_quad(q);
            }
        });

        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        // A hand while ⌘ is held over a link.
        let cursor = if self.editor.read(cx).shows_hand() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        window.set_cursor_style(cursor, &state.text_hitbox);
        if let Some(scrollbar) = &state.scrollbar_hitbox {
            window.set_cursor_style(CursorStyle::Arrow, scrollbar);
        }

        let hitbox = state.hitbox.clone();
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                editor.update(cx, |e, cx| e.mouse_down(event, window, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, cx| e.mouse_move(event, window, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, cx| e.mouse_up(event, cx));
            }
        });
        let hitbox = state.hitbox.clone();
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                editor.update(cx, |e, cx| e.scroll_wheel(event, cx));
            }
        });

        if frame.animate {
            window.request_animation_frame();
        }
        if let Some(started) = frame.started {
            let elapsed = started.elapsed();
            self.editor.update(cx, |e, _| e.last_frame_time = elapsed);
        }
    }
}
