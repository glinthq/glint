//! The custom GPUI element that paints the terminal grid.
//!
//! Per frame: sync a snapshot from the emulator, lay it out (merged backgrounds, batched text
//! runs, box glyphs), shape each segment once with `shape_line` on a fixed cell advance, and
//! paint. Shaping hits GPUI's line-layout cache whenever a row's text did not change.

use glint_platform::num::saturate;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Corners, CursorStyle, DispatchPhase, Edges, Element,
    ElementId, ElementInputHandler, Entity, FocusHandle, Font, FontFallbacks, FontFeatures,
    FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    LayoutId, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ScrollEvent,
    ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle,
    Window, fill, point, px, quad, relative, size, transparent_black,
};

use crate::boxdraw::BoxShape;
use crate::layout::{FrameLayout, GlyphStyle, LayoutOptions, Segment, layout_frame};
use crate::model::{CursorShape, GridSize, TermColor};
use crate::palette::Palette;
use crate::view::{Geometry, TerminalView};

/// Fonts and cell metrics for the current family and size.
#[derive(Clone, Debug)]
pub(crate) struct Metrics {
    family: SharedString,
    font_size: Pixels,
    line_height_ratio: f32,
    /// Regular, bold, italic, bold italic.
    fonts: [Font; 4],
    pub cell_width: Pixels,
    pub line_height: Pixels,
    /// Height of block/beam cursors: the glyph box, not the whole (taller) line.
    pub cursor_height: Pixels,
}

impl Metrics {
    fn font(&self, style: &GlyphStyle) -> &Font {
        &self.fonts[style.bold as usize + 2 * style.italic as usize]
    }
}

fn snap(value: Pixels, scale: f32) -> Pixels {
    px((f32::from(value) * scale).round() / scale)
}

fn snapped_bounds(x0: Pixels, y0: Pixels, x1: Pixels, y1: Pixels, scale: f32) -> Bounds<Pixels> {
    let (x0, y0) = (snap(x0, scale), snap(y0, scale));
    let (x1, y1) = (snap(x1, scale), snap(y1, scale));
    Bounds::new(point(x0, y0), size(x1 - x0, y1 - y0))
}

/// Everything `paint` needs, computed in `prepaint`.
pub(crate) struct PaintFrame {
    background: Hsla,
    /// Cell backgrounds, selection, filled cursor.
    under: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    /// Box glyphs and outline cursors.
    over: Vec<PaintQuad>,
    /// IME composition: cover quad, origin, text.
    marked: Option<(PaintQuad, Point<Pixels>, ShapedLine)>,
    line_height: Pixels,
    mouse_mode: bool,
    /// The pointer is on a link and ⌘ is held: a click opens it.
    on_link: bool,
}

impl TerminalView {
    fn ensure_metrics(
        &mut self,
        family: SharedString,
        fallbacks: Option<FontFallbacks>,
        window: &mut Window,
    ) -> Metrics {
        let font_size = self.style.font_size;
        let ratio = self.style.line_height;
        if let Some(m) = &self.metrics
            && m.family == family
            && m.font_size == font_size
            && m.line_height_ratio == ratio
        {
            return m.clone();
        }
        let base = Font {
            family: family.clone(),
            features: FontFeatures::disable_ligatures(),
            fallbacks,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let bold = Font {
            weight: FontWeight::BOLD,
            ..base.clone()
        };
        let italic = Font {
            style: FontStyle::Italic,
            ..base.clone()
        };
        let bold_italic = Font {
            weight: FontWeight::BOLD,
            style: FontStyle::Italic,
            ..base.clone()
        };
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&base);
        let cell_width = text_system
            .advance(font_id, font_size, 'M')
            .map(|advance| advance.width)
            .ok()
            .filter(|w| f32::from(*w) > 0.)
            .unwrap_or(font_size * 0.6);
        let line_height = px((f32::from(font_size) * ratio.max(1.)).round());
        let cursor_height = px((f32::from(font_size) * 1.2).round()).min(line_height);
        let metrics = Metrics {
            family,
            font_size,
            line_height_ratio: ratio,
            fonts: [base, bold, italic, bold_italic],
            cell_width,
            line_height,
            cursor_height,
        };
        self.metrics = Some(metrics.clone());
        metrics
    }

    /// Resizes the terminal to the bounds, syncs, and builds the paint frame.
    pub(crate) fn layout_for_paint(
        &mut self,
        bounds: Bounds<Pixels>,
        focused: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> PaintFrame {
        let own_family = self.style.font_family.clone();
        let look = |theme: &glint_theme::Theme| {
            let family = own_family.unwrap_or_else(|| theme.font.code_family.clone());
            let fallbacks = theme.font.fallbacks_of_code(&family);
            (Palette::for_theme(theme), family, fallbacks)
        };
        let (palette, family, fallbacks) = match cx.try_global::<glint_theme::Theme>() {
            Some(theme) => look(theme),
            None => look(&glint_theme::Theme::dark()),
        };
        if self.palette.as_ref() != Some(&palette) {
            self.terminal.set_default_colors(palette.default_colors());
            self.palette = Some(palette.clone());
        }
        let metrics = self.ensure_metrics(family, fallbacks, window);
        let scale = window.scale_factor();

        // Grid placement.
        let pad_x = self.style.padding_x;
        let pad_y = self.style.padding_y;
        let origin = point(
            snap(bounds.origin.x + pad_x, scale),
            snap(bounds.origin.y + pad_y, scale),
        );
        let avail_w = (bounds.size.width - pad_x * 2.).max(px(0.));
        let avail_h = (bounds.size.height - pad_y * 2.).max(px(0.));
        let cw = metrics.cell_width;
        let lh = metrics.line_height;
        let fit_cols = (f32::from(avail_w) / f32::from(cw)).floor();
        let fit_rows = (f32::from(avail_h) / f32::from(lh)).floor();
        // A collapsed or animating island can be laid out at (almost) zero size for a frame.
        // Shrinking the PTY to the 2x1 minimum would make the shell reflow and redraw its
        // prompt, so keep the last size and let the content mask clip instead.
        if fit_cols >= f32::from(GridSize::MIN_COLS) && fit_rows >= f32::from(GridSize::MIN_ROWS) {
            let grid = GridSize::new(saturate(fit_cols), saturate(fit_rows)).with_cell_size(
                saturate::<u16>(f32::from(cw).round().max(1.)),
                saturate::<u16>(f32::from(lh).round().max(1.)),
            );
            self.terminal.resize(grid);
        }

        let blink_visible = self.blink_visible;
        let marked_text = self.marked_text.clone();
        self.terminal.sync();
        // The text under a resting pointer may have changed (output, a scroll).
        self.refresh_hovered_link();
        let snapshot = self.terminal.snapshot();
        let cols = snapshot.cols();
        let rows = snapshot.rows();
        self.geometry = Some(Geometry {
            bounds,
            origin,
            cell_width: cw,
            line_height: lh,
            cols,
            rows,
        });

        // Cursor.
        let cursor = snapshot.cursor;
        let cursor_color = palette.resolve(TermColor::Cursor, snapshot);
        let shape = match self.style.cursor_shape {
            Some(shape) if cursor.shape != CursorShape::Hidden => shape,
            _ => cursor.shape,
        };
        let shape = if !focused && shape != CursorShape::Hidden {
            CursorShape::HollowBlock
        } else {
            shape
        };
        let show_cursor = cursor.visible
            && shape != CursorShape::Hidden
            && (blink_visible || !focused)
            && marked_text.is_none();
        let cursor_glyph = (show_cursor && shape == CursorShape::Block).then(|| {
            (
                cursor.row,
                cursor.col,
                palette.resolve(TermColor::Background, snapshot),
            )
        });

        let frame = layout_frame(
            snapshot,
            &LayoutOptions {
                palette: &palette,
                cursor_glyph,
                link: self.hovered_link.as_ref(),
            },
        );
        let background = frame.background.unwrap_or(palette.background);
        let mouse_mode = snapshot.modes.mouse_mode();

        let x_at = |col: usize| origin.x + cw * col as f32;
        let y_at = |row: usize| origin.y + lh * row as f32;

        let mut under = Vec::with_capacity(frame.backgrounds.len() + frame.selections.len() + 1);
        push_backgrounds(&frame, &mut under, &x_at, &y_at, scale);
        let selection = if focused {
            palette.selection
        } else {
            palette.selection_inactive
        };
        for (row, cols) in &frame.selections {
            under.push(fill(
                snapped_bounds(
                    x_at(cols.start),
                    y_at(*row),
                    x_at(cols.end),
                    y_at(row + 1),
                    scale,
                ),
                selection,
            ));
        }

        let mut over = Vec::new();
        for glyph in &frame.boxes {
            let cell = Bounds::new(point(x_at(glyph.col), y_at(glyph.row)), size(cw, lh));
            push_box_glyph(glyph.shape, cell, glyph.color, scale, &mut over);
        }

        if show_cursor {
            let cells = if cursor.wide { 2. } else { 1. };
            let top = y_at(cursor.row) + (lh - metrics.cursor_height) / 2.;
            let left = x_at(cursor.col);
            let width = cw * cells;
            let height = metrics.cursor_height;
            let thickness = px(2.);
            match shape {
                CursorShape::Block => under.push(fill(
                    snapped_bounds(left, top, left + width, top + height, scale),
                    cursor_color,
                )),
                CursorShape::Beam => over.push(fill(
                    snapped_bounds(left, top, left + thickness, top + height, scale),
                    cursor_color,
                )),
                CursorShape::Underline => over.push(fill(
                    snapped_bounds(
                        left,
                        top + height - thickness,
                        left + width,
                        top + height,
                        scale,
                    ),
                    cursor_color,
                )),
                CursorShape::HollowBlock => over.push(quad(
                    snapped_bounds(left, top, left + width, top + height, scale),
                    px(0.),
                    transparent_black(),
                    px(1.),
                    cursor_color,
                    BorderStyle::default(),
                )),
                CursorShape::Hidden => {}
            }
        }

        let text_system = window.text_system().clone();
        let font_size = metrics.font_size;
        let lines = frame
            .segments
            .iter()
            .map(|segment| {
                let line = shape_segment(&text_system, segment, &metrics, font_size);
                (point(x_at(segment.col), y_at(segment.row)), line)
            })
            .collect();

        let marked = marked_text.filter(|_| cursor.visible).map(|text| {
            let style = GlyphStyle {
                color: palette.foreground,
                bold: false,
                italic: false,
                underline: Some(crate::layout::Underline {
                    color: palette.foreground,
                    wavy: false,
                }),
                strikethrough: None,
            };
            let segment = Segment {
                row: cursor.row,
                col: cursor.col,
                cells: 0,
                runs: vec![crate::layout::Run {
                    len: text.len(),
                    style,
                }],
                text,
                grid_aligned: false,
            };
            let line = shape_segment(&text_system, &segment, &metrics, font_size);
            let origin = point(x_at(cursor.col), y_at(cursor.row));
            let cover = fill(
                snapped_bounds(
                    origin.x,
                    origin.y,
                    origin.x + line.width() + px(2.),
                    origin.y + lh,
                    scale,
                ),
                background,
            );
            (cover, origin, line)
        });

        PaintFrame {
            background,
            under,
            lines,
            over,
            marked,
            line_height: lh,
            mouse_mode,
            on_link: self.hovered_link.is_some() && self.link_modifier,
        }
    }
}

fn push_backgrounds(
    frame: &FrameLayout,
    out: &mut Vec<PaintQuad>,
    x_at: &dyn Fn(usize) -> Pixels,
    y_at: &dyn Fn(usize) -> Pixels,
    scale: f32,
) {
    for rect in &frame.backgrounds {
        out.push(fill(
            snapped_bounds(
                x_at(rect.cols.start),
                y_at(rect.rows.start),
                x_at(rect.cols.end),
                y_at(rect.rows.end),
                scale,
            ),
            rect.color,
        ));
    }
}

fn shape_segment(
    text_system: &gpui_kit::WindowTextSystem,
    segment: &Segment,
    metrics: &Metrics,
    font_size: Pixels,
) -> ShapedLine {
    let runs: Vec<TextRun> = segment
        .runs
        .iter()
        .map(|run| TextRun {
            len: run.len,
            font: metrics.font(&run.style).clone(),
            color: run.style.color,
            background_color: None,
            underline: run.style.underline.map(|u| UnderlineStyle {
                thickness: px(1.),
                color: Some(u.color),
                wavy: u.wavy,
            }),
            strikethrough: run.style.strikethrough.map(|color| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        })
        .collect();
    let force = segment.grid_aligned.then_some(metrics.cell_width);
    text_system.shape_line(
        SharedString::from(segment.text.clone()),
        font_size,
        &runs,
        force,
    )
}

/// Quads for a box-drawing or block character filling `cell`.
fn push_box_glyph(
    shape: BoxShape,
    cell: Bounds<Pixels>,
    color: Hsla,
    scale: f32,
    out: &mut Vec<PaintQuad>,
) {
    let left = cell.origin.x;
    let top = cell.origin.y;
    let right = cell.origin.x + cell.size.width;
    let bottom = cell.origin.y + cell.size.height;
    let device_px = px(1. / scale.max(1.));
    let light = px(1.).max(device_px);
    let center = |thickness: Pixels| {
        let x0 = snap(left + (cell.size.width - thickness) / 2., scale);
        let y0 = snap(top + (cell.size.height - thickness) / 2., scale);
        (x0, x0 + thickness, y0, y0 + thickness)
    };
    match shape {
        BoxShape::Lines { arms, heavy } => {
            let t = if heavy { light * 2. } else { light };
            let (x0, x1, y0, y1) = center(t);
            let mut bar = |a: Pixels, b: Pixels, c: Pixels, d: Pixels| {
                out.push(fill(snapped_bounds(a, b, c, d, scale), color));
            };
            if arms.left {
                bar(left, y0, x1, y1);
            }
            if arms.right {
                bar(x0, y0, right, y1);
            }
            if arms.up {
                bar(x0, top, x1, y1);
            }
            if arms.down {
                bar(x0, y0, x1, bottom);
            }
        }
        BoxShape::RoundCorner { arms } => {
            let t = light;
            let (x0, x1, y0, y1) = center(t);
            let radius = (cell.size.width / 2.).min(cell.size.height / 2.);
            let zero = px(0.);
            let (bounds, widths, radii) = match (arms.right, arms.down) {
                // ╭
                (true, true) => (
                    snapped_bounds(x0, y0, right, bottom, scale),
                    Edges {
                        top: t,
                        right: zero,
                        bottom: zero,
                        left: t,
                    },
                    Corners {
                        top_left: radius,
                        top_right: zero,
                        bottom_right: zero,
                        bottom_left: zero,
                    },
                ),
                // ╮
                (false, true) => (
                    snapped_bounds(left, y0, x1, bottom, scale),
                    Edges {
                        top: t,
                        right: t,
                        bottom: zero,
                        left: zero,
                    },
                    Corners {
                        top_left: zero,
                        top_right: radius,
                        bottom_right: zero,
                        bottom_left: zero,
                    },
                ),
                // ╰
                (true, false) => (
                    snapped_bounds(x0, top, right, y1, scale),
                    Edges {
                        top: zero,
                        right: zero,
                        bottom: t,
                        left: t,
                    },
                    Corners {
                        top_left: zero,
                        top_right: zero,
                        bottom_right: zero,
                        bottom_left: radius,
                    },
                ),
                // ╯
                (false, false) => (
                    snapped_bounds(left, top, x1, y1, scale),
                    Edges {
                        top: zero,
                        right: t,
                        bottom: t,
                        left: zero,
                    },
                    Corners {
                        top_left: zero,
                        top_right: zero,
                        bottom_right: radius,
                        bottom_left: zero,
                    },
                ),
            };
            out.push(quad(
                bounds,
                radii,
                transparent_black(),
                widths,
                color,
                BorderStyle::default(),
            ));
        }
        BoxShape::Rects {
            rects,
            count,
            alpha,
        } => {
            let w = cell.size.width;
            let h = cell.size.height;
            for (fx0, fy0, fx1, fy1) in rects.iter().take(count as usize) {
                out.push(fill(
                    snapped_bounds(
                        left + w * *fx0,
                        top + h * *fy0,
                        left + w * *fx1,
                        top + h * *fy1,
                        scale,
                    ),
                    color.opacity(alpha),
                ));
            }
        }
    }
}

/// The element; created by [`TerminalView`]'s render.
pub(crate) struct TerminalElement {
    view: Entity<TerminalView>,
    focus: FocusHandle,
}

impl TerminalElement {
    pub(crate) fn new(view: Entity<TerminalView>, focus: FocusHandle) -> Self {
        Self { view, focus }
    }
}

/// State carried from prepaint to paint.
pub(crate) struct Prepainted {
    hitbox: Hitbox,
    frame: PaintFrame,
}

impl Element for TerminalElement {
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
        let focused = self.focus.is_focused(window) && self.view.read(cx).window_active;
        let started = std::time::Instant::now();
        let frame = self.view.update(cx, |view, cx| {
            view.layout_for_paint(bounds, focused, window, cx)
        });
        log::trace!("terminal prepaint {:?}", started.elapsed());
        Prepainted { hitbox, frame }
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
        // A terminal fills its island's body down to the island's rounded bottom: a square
        // fill would cover the island's corners (the owner, 2026-12-18). The island's border
        // is 1px inside its radius.
        let radius = glint_theme::theme(cx).radius.panel - px(1.);
        window.paint_quad(fill(bounds, frame.background).corner_radii(Corners {
            bottom_left: radius,
            bottom_right: radius,
            ..Corners::default()
        }));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in frame.under.drain(..) {
                window.paint_quad(q);
            }
            let line_height = frame.line_height;
            for (origin, line) in &frame.lines {
                if let Err(err) =
                    line.paint(*origin, line_height, TextAlign::Left, None, window, cx)
                {
                    log::debug!("terminal line paint failed: {err}");
                }
            }
            for q in frame.over.drain(..) {
                window.paint_quad(q);
            }
            if let Some((cover, origin, line)) = frame.marked.take() {
                window.paint_quad(cover);
                if let Err(err) = line.paint(origin, line_height, TextAlign::Left, None, window, cx)
                {
                    log::debug!("terminal preedit paint failed: {err}");
                }
            }
        });

        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        let cursor_style = if frame.on_link {
            CursorStyle::PointingHand
        } else if frame.mouse_mode {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        };
        window.set_cursor_style(cursor_style, &state.hitbox);

        let hitbox = state.hitbox.clone();
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                view.update(cx, |view, cx| view.mouse_down(event, window, cx));
            }
        });
        let hitbox = state.hitbox.clone();
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let hovered = hitbox.is_hovered(window);
                view.update(cx, |view, cx| view.mouse_move(event, hovered, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |view, cx| view.mouse_up(event, cx));
            }
        });
        let hitbox = state.hitbox.clone();
        let view = self.view.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                view.update(cx, |view, cx| view.scroll_wheel(event, cx));
            }
        });
    }
}
