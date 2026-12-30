//! [`TerminalView`]: the GPUI entity that owns a [`Terminal`] and turns input into bytes.

use std::io;
use std::ops::Range;
use std::time::{Duration, Instant};

use glint_platform::num::saturate;
use gpui_kit::{
    App, AsyncApp, Bounds, ClipboardItem, Context, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, Modifiers, ModifiersChangedEvent,
    MouseButton as GpuiButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, ScrollDelta, ScrollEvent, SharedString, Styled, Subscription, Task, TouchPhase,
    UTF16Selection, WeakEntity, Window, div, point, px, size,
};

use crate::actions::{
    Clear, CopySelection, KEY_CONTEXT, Paste, ScrollLineDown, ScrollLineUp, ScrollPageDown,
    ScrollPageUp, ScrollToBottom, ScrollToTop, SelectAll,
};
use crate::element::TerminalElement;
use crate::input::{
    KeyInput, KeyModifiers, MouseAction, MouseButton, MouseModifiers, encode_key, encode_mouse,
    encode_paste,
};
use crate::model::{
    CursorShape, Scroll, SelectionKind, Side, SpawnOptions, Terminal, TerminalEvent,
};
use crate::palette::Palette;

/// Look and behavior knobs (the IDE maps `terminal.integrated.*` settings onto these).
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalStyle {
    /// Font family; `None` uses the theme's code font (`glint_theme::Theme::font.code_family`).
    pub font_family: Option<SharedString>,
    /// Font size in logical pixels.
    pub font_size: Pixels,
    /// Line height as a multiple of the font size (rounded to whole pixels).
    pub line_height: f32,
    /// Horizontal padding inside the view.
    pub padding_x: Pixels,
    /// Vertical padding inside the view.
    pub padding_y: Pixels,
    /// Use Option / Alt as Meta (`ESC` prefix) instead of composing characters.
    pub option_as_meta: bool,
    /// Option-Left / Right move by word (the macOS convention); otherwise they are
    /// xterm's Alt+arrow sequences.
    pub option_arrows_move_by_word: bool,
    /// Overrides the cursor shape programs request.
    pub cursor_shape: Option<CursorShape>,
    /// Let the cursor blink when the program asks for it.
    pub cursor_blink: bool,
    /// Copy the selection to the clipboard when a mouse selection ends.
    pub copy_on_select: bool,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: px(13.),
            line_height: 1.45,
            padding_x: px(14.),
            padding_y: px(6.),
            option_as_meta: false,
            option_arrows_move_by_word: true,
            cursor_shape: None,
            cursor_blink: true,
            copy_on_select: false,
        }
    }
}

/// Whether the modifier that makes a click open a link is held: ⌘ on macOS,
/// Ctrl elsewhere (VS Code's terminal does the same).
fn link_modifier(modifiers: &gpui_kit::Modifiers, cx: &gpui_kit::App) -> bool {
    if glint_theme::platform(cx).is_mac() {
        modifiers.platform
    } else {
        modifiers.control
    }
}

impl TerminalStyle {
    /// The default style with `platform`'s keyboard conventions. macOS (also
    /// [`Default`]): Option composes characters and Option-arrows move by word.
    /// Windows and Linux: Alt is Meta, as in every terminal there.
    pub fn for_platform(platform: glint_theme::Platform) -> Self {
        Self {
            option_as_meta: !platform.is_mac(),
            option_arrows_move_by_word: platform.is_mac(),
            ..Self::default()
        }
    }
}

/// Events for the host (tab title, bell indicator, closing the tab).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// The program changed the title; read it with [`TerminalView::title`].
    TitleChanged,
    /// The program rang the bell.
    Bell,
    /// The program printed something (once for every batch of output the view took in): a terminal
    /// chat counts it as working.
    Output,
    /// The process exited (exit code when it exited normally).
    Exited(Option<i32>),
    /// The person typed Ctrl+C into the program (an interrupt, `0x03`): a program that ends now was
    /// stopped, not crashed (a dev server's tab).
    Interrupted,
    /// ⌘-click on a link: open its target (`https://…`, `file://…`; see
    /// [`crate::links`]).
    OpenLink {
        /// The link's target.
        target: String,
        /// For a file: the 1-based line and column the text named.
        position: Option<(u32, u32)>,
    },
}

/// Where the grid was painted last frame; maps pointer positions to cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub bounds: Bounds<Pixels>,
    pub origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
    pub cols: usize,
    pub rows: usize,
}

/// A pointer position in cell terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub row: usize,
    pub col: usize,
    pub side: Side,
    /// Negative above the grid, positive below, zero inside (in rows).
    pub overflow: i32,
}

impl Geometry {
    pub fn hit(&self, position: Point<Pixels>) -> Hit {
        let x = f32::from(position.x - self.origin.x) / f32::from(self.cell_width).max(1.);
        let y = f32::from(position.y - self.origin.y) / f32::from(self.line_height).max(1.);
        let max_col = self.cols.saturating_sub(1);
        let max_row = self.rows.saturating_sub(1);
        let col_f = x.max(0.);
        let col = saturate::<usize>(col_f.floor()).min(max_col);
        let side = if x >= self.cols as f32 || col_f.fract() >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        let row_i: i64 = saturate(y.floor());
        let last_row: i64 = saturate(max_row);
        let overflow = if row_i < 0 {
            saturate(row_i)
        } else if row_i > last_row {
            saturate(row_i - last_row)
        } else {
            0
        };
        Hit {
            row: saturate::<usize>(row_i).min(max_row),
            col,
            side,
            overflow,
        }
    }

    /// Bounds of a cell (for IME candidate windows).
    pub fn cell_bounds(&self, row: usize, col: usize, cells: usize) -> Bounds<Pixels> {
        Bounds::new(
            point(
                self.origin.x + self.cell_width * col as f32,
                self.origin.y + self.line_height * row as f32,
            ),
            size(self.cell_width * cells.max(1) as f32, self.line_height),
        )
    }
}

/// A terminal view: focusable, paints the grid, forwards keys/paste/mouse to the program.
///
/// ```ignore
/// let terminal = Terminal::spawn(SpawnOptions { cwd: Some(root), ..Default::default() })?;
/// let view = cx.new(|cx| TerminalView::new(terminal, window, cx));
/// cx.subscribe(&view, |_, _, event: &TerminalViewEvent, _| { /* title, bell, exit */ }).detach();
/// ```
pub struct TerminalView {
    pub(crate) terminal: Terminal,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) style: TerminalStyle,
    pub(crate) palette: Option<Palette>,
    pub(crate) metrics: Option<crate::element::Metrics>,
    pub(crate) geometry: Option<Geometry>,
    /// IME composition text (drawn at the cursor, not yet sent).
    pub(crate) marked_text: Option<String>,
    pub(crate) blink_visible: bool,
    /// The window is the key window. Starts true and follows activation changes, so an
    /// inactive app shows a hollow cursor like other macOS terminals.
    pub(crate) window_active: bool,
    selecting: bool,
    /// Pointer position of the current selection drag (window coordinates).
    drag_position: Option<Point<Pixels>>,
    /// An auto-scroll loop is running (the drag left the grid vertically).
    autoscrolling: bool,
    /// Button held while the program receives mouse reports.
    reporting_button: Option<MouseButton>,
    last_report_cell: Option<(usize, usize)>,
    /// Where the pointer rests over the grid (window coordinates), if it does.
    pointer: Option<Point<Pixels>>,
    /// The link modifier (⌘, Ctrl off macOS) is held: a click on a link opens it.
    pub(crate) link_modifier: bool,
    /// The link under the pointer (underlined).
    pub(crate) hovered_link: Option<crate::links::Link>,
    /// Finds the file a printed path names (see [`TerminalView::set_path_resolver`]).
    path_resolver: Option<crate::links::PathResolver>,
    scroll_remainder: f32,
    blink_pause_until: Option<Instant>,
    blink_delay: Duration,
    blink_task: Option<Task<()>>,
    _pump: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    /// Wraps a terminal (PTY-backed or display-only).
    pub fn new(terminal: Terminal, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let signal = terminal.signal();
        let pump = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                signal.wait().await;
                if this.update(cx, |view, cx| view.process_events(cx)).is_err() {
                    break;
                }
            }
        });
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |view, _, cx| {
                view.focus_changed(true, cx)
            }),
            cx.on_blur(&focus_handle, window, |view, _, cx| {
                view.focus_changed(false, cx)
            }),
            cx.observe_window_activation(window, |view, window, cx| {
                view.window_active = window.is_window_active();
                let focused = view.window_active && view.focus_handle.is_focused(window);
                view.focus_changed(focused, cx);
            }),
        ];
        Self {
            terminal,
            focus_handle,
            style: TerminalStyle::default(),
            palette: None,
            metrics: None,
            geometry: None,
            marked_text: None,
            blink_visible: true,
            pointer: None,
            link_modifier: false,
            hovered_link: None,
            path_resolver: None,
            window_active: true,
            selecting: false,
            drag_position: None,
            autoscrolling: false,
            reporting_button: None,
            last_report_cell: None,
            scroll_remainder: 0.,
            blink_pause_until: None,
            blink_delay: Duration::from_millis(550),
            blink_task: None,
            _pump: pump,
            _subscriptions: subscriptions,
        }
    }

    /// Spawns the user's shell and wraps it. Must run on the main thread (GPUI's `cx.new`
    /// closures do).
    pub fn spawn(
        options: SpawnOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Self> {
        Ok(Self::new(Terminal::spawn(options)?, window, cx))
    }

    /// The model.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// The model, mutably. Call `cx.notify()` after changing what is visible.
    pub fn terminal_mut(&mut self) -> &mut Terminal {
        &mut self.terminal
    }

    /// Current style.
    pub fn style(&self) -> &TerminalStyle {
        &self.style
    }

    /// Replaces the style (font, padding, behavior).
    pub fn set_style(&mut self, style: TerminalStyle, cx: &mut Context<Self>) {
        if self.style != style {
            self.style = style;
            self.metrics = None;
            cx.notify();
        }
    }

    /// The title set by the program, if any.
    pub fn title(&self) -> Option<&str> {
        self.terminal.title()
    }

    /// Shows program output (for display-only terminals, e.g. a task's output streamed from a
    /// pipe) and schedules a repaint. Titles, bells and OSC 52 copies in `bytes` are delivered
    /// as usual.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.terminal.feed(bytes);
        if !bytes.is_empty() {
            cx.emit(TerminalViewEvent::Output);
        }
        cx.notify();
    }

    /// Pastes text as if it came from the clipboard.
    pub fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let bytes = encode_paste(text, &self.terminal.modes());
        self.user_input(bytes, cx);
    }

    /// Runs `command` as if it was typed and entered: pasted (so a script of
    /// several lines arrives whole where the shell takes bracketed pastes),
    /// then Return.
    pub fn run_command(&mut self, command: &str, cx: &mut Context<Self>) {
        let command = command.trim_end_matches(['\n', '\r']);
        if command.trim().is_empty() {
            return;
        }
        self.paste_text(command, cx);
        self.user_input(b"\r".to_vec(), cx);
    }

    /// Copies the selection; returns whether there was one.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        match self.terminal.selection_text() {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                true
            }
            None => false,
        }
    }

    fn process_events(&mut self, cx: &mut Context<Self>) {
        for event in self.terminal.pump_events() {
            match event {
                TerminalEvent::Wakeup => cx.emit(TerminalViewEvent::Output),
                TerminalEvent::TitleChanged => cx.emit(TerminalViewEvent::TitleChanged),
                TerminalEvent::Bell => cx.emit(TerminalViewEvent::Bell),
                TerminalEvent::ClipboardStore(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text))
                }
                TerminalEvent::CursorBlinkingChanged => self.blink_visible = true,
                TerminalEvent::Exited(code) => cx.emit(TerminalViewEvent::Exited(code)),
            }
        }
        cx.notify();
    }

    fn focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        self.terminal.set_focused(focused);
        self.blink_visible = true;
        if !focused {
            self.marked_text = None;
        }
        cx.notify();
    }

    /// Sends input typed by the user.
    fn user_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.contains(&0x03) {
            cx.emit(TerminalViewEvent::Interrupted);
        }
        self.terminal.input(bytes);
        self.pause_blink();
        cx.notify();
    }

    // ---- caret blink ------------------------------------------------------------------------

    fn pause_blink(&mut self) {
        self.blink_visible = true;
        self.blink_pause_until = Some(Instant::now() + self.blink_delay);
    }

    fn wants_blink(&self, window: &Window, cx: &App) -> bool {
        let animations = cx
            .try_global::<glint_theme::Theme>()
            .is_none_or(|t| t.motion.animations);
        self.style.cursor_blink
            && animations
            && self.terminal.snapshot().cursor.blinking
            && self.focus_handle.is_focused(window)
    }

    /// Starts or stops the blink timer to match the current state.
    fn update_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        let wanted = self.wants_blink(window, cx);
        if !wanted {
            self.blink_task = None;
            self.blink_visible = true;
            return;
        }
        if self.blink_task.is_some() {
            return;
        }
        let (half, delay) = cx.try_global::<glint_theme::Theme>().map_or(
            (Duration::from_millis(550), Duration::from_millis(550)),
            |t| (t.motion.caret_blink_period / 2, t.motion.caret_blink_delay),
        );
        self.blink_delay = delay;
        self.blink_task = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(half).await;
                    let alive = this.update(cx, |view, cx| {
                        let paused = view
                            .blink_pause_until
                            .is_some_and(|until| Instant::now() < until);
                        let next = paused || !view.blink_visible;
                        if next != view.blink_visible {
                            view.blink_visible = next;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
        );
    }

    // ---- keyboard ---------------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if event.prefer_character_input && keystroke.key_char.is_some() {
            return;
        }
        let input = KeyInput {
            key: &keystroke.key,
            mods: key_modifiers(&keystroke.modifiers),
        };
        let encoded = encode_key(
            &input,
            &self.terminal.modes(),
            self.style.option_as_meta,
            self.style.option_arrows_move_by_word,
        );
        if let Some(bytes) = encoded {
            self.marked_text = None;
            self.user_input(bytes, cx);
            cx.stop_propagation();
        }
    }

    fn copy(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        if !self.copy_selection(cx) {
            cx.propagate();
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(&text, cx);
        }
    }

    fn clear(&mut self, _: &Clear, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal.clear();
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal.select_all();
        cx.notify();
    }

    fn scroll_by(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        self.terminal.scroll(scroll);
        cx.notify();
    }

    fn scroll_line_up(&mut self, _: &ScrollLineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::Lines(1), cx);
    }

    fn scroll_line_down(&mut self, _: &ScrollLineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::Lines(-1), cx);
    }

    fn scroll_page_up(&mut self, _: &ScrollPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::PageUp, cx);
    }

    fn scroll_page_down(&mut self, _: &ScrollPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::PageDown, cx);
    }

    fn scroll_to_top(&mut self, _: &ScrollToTop, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::Top, cx);
    }

    fn scroll_to_bottom(&mut self, _: &ScrollToBottom, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(Scroll::Bottom, cx);
    }

    // ---- mouse ------------------------------------------------------------------------------

    /// Whether mouse events go to the program (it enabled tracking and Shift is not held).
    fn reports_mouse(&self, modifiers: &Modifiers) -> bool {
        !modifiers.shift && self.terminal.modes().mouse_mode()
    }

    fn report(&mut self, action: MouseAction, hit: Hit, modifiers: &Modifiers) -> bool {
        let mods = MouseModifiers {
            shift: modifiers.shift,
            alt: modifiers.alt,
            ctrl: modifiers.control,
        };
        match encode_mouse(action, hit.col, hit.row, mods, &self.terminal.modes()) {
            Some(bytes) => {
                self.terminal.write(bytes);
                true
            }
            None => false,
        }
    }

    pub(crate) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(geometry) = self.geometry else {
            return;
        };
        let hit = geometry.hit(event.position);

        // ⌘-click (Ctrl-click off macOS) on a link opens it, also over a
        // program that reads the mouse: its reports carry no such modifier.
        if link_modifier(&event.modifiers, cx)
            && event.button == GpuiButton::Left
            && hit.overflow == 0
            && let Some(link) = crate::links::link_at(
                self.terminal.snapshot(),
                hit.row,
                hit.col,
                self.path_resolver.as_ref(),
            )
        {
            cx.emit(TerminalViewEvent::OpenLink {
                target: link.target,
                position: link.position,
            });
            cx.stop_propagation();
            return;
        }

        if self.reports_mouse(&event.modifiers) {
            if let Some(button) = mouse_button(event.button) {
                self.report(MouseAction::Press(button), hit, &event.modifiers);
                self.reporting_button = Some(button);
                self.last_report_cell = Some((hit.row, hit.col));
            }
            cx.stop_propagation();
            return;
        }
        if event.button != GpuiButton::Left {
            return;
        }

        let point = self.terminal.viewport_to_grid(hit.row, hit.col);
        if event.modifiers.shift && self.terminal.has_selection() {
            self.terminal.update_selection(point, hit.side);
        } else {
            let kind = match event.click_count {
                2 => SelectionKind::Word,
                n if n >= 3 => SelectionKind::Line,
                _ if event.modifiers.alt => SelectionKind::Block,
                _ => SelectionKind::Simple,
            };
            self.terminal.start_selection(point, hit.side, kind);
        }
        self.selecting = true;
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(geometry) = self.geometry else {
            return;
        };
        let hit = geometry.hit(event.position);

        // The link under the pointer (none while a selection is dragged).
        self.pointer = (hovered && !self.selecting && hit.overflow == 0).then_some(event.position);
        let held = link_modifier(&event.modifiers, cx);
        let modifier_changed = self.link_modifier != held;
        self.link_modifier = held;
        let before = self.hovered_link.clone();
        self.refresh_hovered_link();
        if self.hovered_link != before || (modifier_changed && self.hovered_link.is_some()) {
            cx.notify();
        }

        if self.selecting {
            if event.pressed_button != Some(GpuiButton::Left) {
                self.selecting = false;
                self.drag_position = None;
                return;
            }
            self.drag_position = Some(event.position);
            let point = self.terminal.viewport_to_grid(hit.row, hit.col);
            self.terminal.update_selection(point, hit.side);
            if hit.overflow != 0 {
                // Dragging above/below the grid scrolls the history, also while the pointer
                // rests there.
                self.start_autoscroll(cx);
            }
            cx.notify();
            return;
        }

        if (hovered || self.reporting_button.is_some())
            && self.reports_mouse(&event.modifiers)
            && self.last_report_cell != Some((hit.row, hit.col))
        {
            let button = self.reporting_button;
            if self.report(MouseAction::Motion(button), hit, &event.modifiers) {
                self.last_report_cell = Some((hit.row, hit.col));
            }
        }
    }

    /// Reads the link under the resting pointer again from the current text.
    pub(crate) fn refresh_hovered_link(&mut self) {
        self.hovered_link = match (self.pointer, self.geometry) {
            (Some(position), Some(geometry)) => {
                let hit = geometry.hit(position);
                crate::links::link_at(
                    self.terminal.snapshot(),
                    hit.row,
                    hit.col,
                    self.path_resolver.as_ref(),
                )
            }
            _ => None,
        };
    }

    /// ⌘ (Ctrl off macOS) pressed or released over a link: the pointer shows
    /// whether a click opens it.
    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = link_modifier(&event.modifiers, cx);
        if self.link_modifier != held {
            self.link_modifier = held;
            if self.hovered_link.is_some() {
                cx.notify();
            }
        }
    }

    /// Makes file paths in the text links: `resolver` turns a path as a
    /// program printed it into the file it names, when that file exists (the
    /// host knows the folders a path may be relative to).
    pub fn set_path_resolver(&mut self, resolver: crate::links::PathResolver) {
        self.path_resolver = Some(resolver);
    }

    /// The link under the pointer, if any (tests).
    pub fn hovered_link(&self) -> Option<&crate::links::Link> {
        self.hovered_link.as_ref()
    }

    /// Where the cell at viewport `row`, `col` was drawn last frame: its
    /// center, in window coordinates (screenshots, tests).
    pub fn cell_center(&self, row: usize, col: usize) -> Option<Point<Pixels>> {
        self.geometry
            .map(|geometry| geometry.cell_bounds(row, col, 1).center())
    }

    pub(crate) fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(button) = self.reporting_button.take() {
            if let Some(geometry) = self.geometry {
                let hit = geometry.hit(event.position);
                self.report(MouseAction::Release(button), hit, &event.modifiers);
            }
            self.last_report_cell = None;
            return;
        }
        if self.selecting && event.button == GpuiButton::Left {
            self.selecting = false;
            self.drag_position = None;
            if self.style.copy_on_select {
                self.copy_selection(cx);
            }
            cx.notify();
        }
    }

    /// Interval of the drag auto-scroll loop.
    const AUTOSCROLL_TICK: Duration = Duration::from_millis(40);

    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.autoscrolling {
            return;
        }
        self.autoscrolling = true;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(Self::AUTOSCROLL_TICK).await;
                let keep = this
                    .update(cx, |view, cx| view.autoscroll_tick(cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// One auto-scroll step: faster the further the pointer is outside the grid. Returns
    /// whether to keep going.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let hit = match (self.selecting, self.geometry, self.drag_position) {
            (true, Some(geometry), Some(position)) => geometry.hit(position),
            _ => {
                self.autoscrolling = false;
                return false;
            }
        };
        if hit.overflow == 0 {
            self.autoscrolling = false;
            return false;
        }
        self.terminal
            .scroll(Scroll::Lines(-hit.overflow.clamp(-10, 10)));
        let point = self.terminal.viewport_to_grid(hit.row, hit.col);
        self.terminal.update_selection(point, hit.side);
        cx.notify();
        true
    }

    pub(crate) fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(geometry) = self.geometry else {
            return;
        };
        if event.touch_phase == TouchPhase::Started {
            self.scroll_remainder = 0.;
        }
        let line_height = f32::from(geometry.line_height).max(1.);
        let dy = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y * line_height,
        };
        self.scroll_remainder += dy;
        let lines = (self.scroll_remainder / line_height).trunc();
        if lines == 0. {
            return;
        }
        self.scroll_remainder -= lines * line_height;
        let lines: i32 = saturate(lines);
        let modes = self.terminal.modes();
        let hit = geometry.hit(event.position);

        if self.reports_mouse(&event.modifiers) {
            let action = if lines > 0 {
                MouseAction::WheelUp
            } else {
                MouseAction::WheelDown
            };
            for _ in 0..lines.unsigned_abs().min(100) {
                self.report(action, hit, &event.modifiers);
            }
        } else if modes.alt_screen && modes.alternate_scroll && !event.modifiers.shift {
            // Full-screen programs without mouse support scroll with arrow keys.
            let key: &[u8] = match (lines > 0, modes.app_cursor) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let count = lines.unsigned_abs().min(100) as usize;
            self.terminal.write(key.repeat(count));
        } else {
            self.terminal.scroll(Scroll::Lines(lines));
            cx.notify();
        }
    }
}

fn key_modifiers(m: &Modifiers) -> KeyModifiers {
    KeyModifiers {
        ctrl: m.control,
        alt: m.alt,
        shift: m.shift,
        cmd: m.platform,
        function: m.function,
    }
}

fn mouse_button(button: GpuiButton) -> Option<MouseButton> {
    match button {
        GpuiButton::Left => Some(MouseButton::Left),
        GpuiButton::Middle => Some(MouseButton::Middle),
        GpuiButton::Right => Some(MouseButton::Right),
        GpuiButton::Navigate(_) => None,
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= offset {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.marked_text.as_deref()?;
        let start = utf16_to_byte(text, range.start);
        let end = utf16_to_byte(text, range.end.max(range.start));
        *adjusted_range = Some(utf16_len(&text[..start])..utf16_len(&text[..end]));
        Some(text[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.marked_text.as_deref().map_or(0, utf16_len);
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_text.as_deref().map(|t| 0..utf16_len(t))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_text = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = None;
        if text.is_empty() {
            cx.notify();
            return;
        }
        self.user_input(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = (!new_text.is_empty()).then(|| new_text.to_owned());
        self.pause_blink();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let geometry = self.geometry?;
        let cursor = self.terminal.snapshot().cursor;
        Some(geometry.cell_bounds(cursor.row, cursor.col, 1))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_blink(window, cx);
        let mut context = gpui_kit::KeyContext::default();
        context.add(KEY_CONTEXT);
        if self.terminal.has_selection() {
            // Windows binds Ctrl+C to copy only while text is selected.
            context.add(crate::actions::SELECTION_CONTEXT);
        }
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .size_full()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::scroll_line_up))
            .on_action(cx.listener(Self::scroll_line_down))
            .on_action(cx.listener(Self::scroll_page_up))
            .on_action(cx.listener(Self::scroll_page_down))
            .on_action(cx.listener(Self::scroll_to_top))
            .on_action(cx.listener(Self::scroll_to_bottom))
            .child(TerminalElement::new(cx.entity(), self.focus_handle.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry() -> Geometry {
        Geometry {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.))),
            origin: point(px(10.), px(5.)),
            cell_width: px(8.),
            line_height: px(20.),
            cols: 10,
            rows: 4,
        }
    }

    #[test]
    fn a_pointer_position_is_a_cell_and_back() {
        let hit = |row, col, side, overflow| Hit {
            row,
            col,
            side,
            overflow,
        };
        let geometry = geometry();
        for ((x, y), wanted) in [
            ((10., 5.), hit(0, 0, Side::Left, 0)),
            ((35., 48.), hit(2, 3, Side::Left, 0)),
            ((40., 6.), hit(0, 3, Side::Right, 0)),
            ((89., 84.), hit(3, 9, Side::Right, 0)),
            // Outside the grid it is the nearest cell, and how many rows away it is.
            ((0., -30.), hit(0, 0, Side::Left, -2)),
            ((500., 48.), hit(2, 9, Side::Right, 0)),
            ((500., 130.), hit(3, 9, Side::Right, 3)),
        ] {
            assert_eq!(geometry.hit(point(px(x), px(y))), wanted, "{x}, {y}");
        }
        let cells = geometry.cell_bounds(1, 2, 2);
        let wanted = Bounds::new(point(px(26.), px(25.)), size(px(16.), px(20.)));
        assert_eq!(cells, wanted);
    }

    #[test]
    fn utf16_offsets() {
        assert_eq!(utf16_to_byte("aé😀b", 0), 0);
        assert_eq!(utf16_to_byte("aé😀b", 2), 3);
        assert_eq!(utf16_to_byte("aé😀b", 4), 7);
        assert_eq!(utf16_to_byte("aé😀b", 99), 8);
        assert_eq!(utf16_len("aé😀b"), 5);
    }
}
