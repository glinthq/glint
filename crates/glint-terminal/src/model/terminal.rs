//! [`Terminal`]: the emulator (alacritty `Term`), its PTY and I/O thread, behind local types.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use alacritty_terminal::event::{Event as AlacEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, State as LoopState};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::{Selection, SelectionRange};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Handler, Processor};
use glint_platform::num::saturate;

use super::convert;
use super::drain::DrainOnExit;
use super::selection_text;
use super::signal::Signal;
use super::snapshot::{COLOR_SLOTS, CursorState, SelectionSpan, Snapshot};
use super::types::{DefaultColors, GridPoint, GridSize, Scroll, SelectionKind, Side, TermModes};

/// Default number of scrollback lines.
pub const DEFAULT_SCROLLBACK: usize = 10_000;
/// Upper bound for the scrollback setting.
pub const MAX_SCROLLBACK: usize = 100_000;

/// A program to run instead of the user's login shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCommand {
    /// Executable (absolute path or a name looked up in `PATH`).
    pub program: String,
    /// Arguments.
    pub args: Vec<String>,
}

impl ShellCommand {
    /// Creates a command.
    pub fn new(
        program: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }
}

/// How to start a PTY-backed terminal.
#[derive(Clone, Debug)]
pub struct SpawnOptions {
    /// `None` runs the user's login shell (on macOS through `/usr/bin/login`, so `PATH` and
    /// friends are set up exactly like in Terminal.app). A custom command is executed directly
    /// and is only a login shell if you pass `-l` yourself.
    pub shell: Option<ShellCommand>,
    /// Starting directory; `None` inherits the IDE's working directory.
    pub cwd: Option<PathBuf>,
    /// Extra environment variables. They override the defaults from [`default_env`].
    pub env: HashMap<String, String>,
    /// Initial grid size.
    pub size: GridSize,
    /// Scrollback lines (clamped to [`MAX_SCROLLBACK`]).
    pub scrollback: usize,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            shell: None,
            cwd: None,
            env: HashMap::new(),
            size: GridSize::default(),
            scrollback: DEFAULT_SCROLLBACK,
        }
    }
}

/// Environment every terminal child gets (on top of the IDE's own environment):
/// `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=glint`,
/// `TERM_PROGRAM_VERSION`, `SHLVL=0` (the shell starts at level 1 even when the IDE was
/// launched from a shell) and `LANG=en_US.UTF-8` when no locale is set (apps started from
/// Finder have none, which breaks UTF-8 in many programs).
pub fn default_env() -> HashMap<String, String> {
    let mut env = HashMap::new();
    env.insert("TERM".to_owned(), "xterm-256color".to_owned());
    env.insert("COLORTERM".to_owned(), "truecolor".to_owned());
    env.insert("TERM_PROGRAM".to_owned(), "glint".to_owned());
    env.insert(
        "TERM_PROGRAM_VERSION".to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    env.insert("SHLVL".to_owned(), "0".to_owned());
    let has_locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|key| std::env::var(key).is_ok_and(|v| !v.is_empty()));
    if !has_locale {
        env.insert("LANG".to_owned(), "en_US.UTF-8".to_owned());
    }
    env
}

/// Something the UI should react to. Replies to the program (cursor position reports, color
/// queries, ...) are handled inside [`Terminal::pump_events`] and never surface here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// New output was parsed; repaint.
    Wakeup,
    /// The title changed; read it with [`Terminal::title`].
    TitleChanged,
    /// The program rang the bell.
    Bell,
    /// The program asked to copy text to the clipboard (OSC 52).
    ClipboardStore(String),
    /// The program switched cursor blinking on or off.
    CursorBlinkingChanged,
    /// The child process exited (exit code, if it exited normally).
    Exited(Option<i32>),
}

/// Forwards emulator events to the UI thread and wakes it.
#[derive(Clone)]
struct Listener {
    tx: Sender<AlacEvent>,
    signal: Arc<Signal>,
    /// Set (under the emulator lock) whenever the I/O thread parsed output.
    changed: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        match event {
            AlacEvent::MouseCursorDirty => return,
            AlacEvent::Wakeup => self.changed.store(true, Ordering::Release),
            _ => {}
        }
        // The receiver lives as long as the `Terminal`; a send error only happens during
        // teardown and is safe to ignore.
        self.tx.send(event).ok();
        self.signal.notify();
    }
}

/// The emulator's event plumbing: listener for the `Term`, receiving end for the UI.
struct Channel {
    listener: Listener,
    events: Receiver<AlacEvent>,
}

impl Channel {
    fn new() -> Self {
        let (tx, events) = mpsc::channel();
        Self {
            listener: Listener {
                tx,
                signal: Signal::new(),
                changed: Arc::new(AtomicBool::new(true)),
            },
            events,
        }
    }
}

#[derive(Clone, Copy)]
struct Dims {
    cols: usize,
    rows: usize,
}

impl From<GridSize> for Dims {
    fn from(size: GridSize) -> Self {
        Self {
            cols: size.cols as usize,
            rows: size.rows as usize,
        }
    }
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Pulls the viewport's offset back within the history.
///
/// alacritty 0.26 raises the display offset whenever a scroll region scrolls while the
/// view is scrolled back (to keep the view still), also for a region that does not
/// start at the top, where no line goes into the history. The offset then exceeds the
/// history and reading the view indexes past the grid's storage. `Delta(0)` makes
/// alacritty clamp it to the history size.
fn clamp_display_offset(term: &mut Term<Listener>) {
    let grid = term.grid_mut();
    if grid.display_offset() > grid.history_size() {
        grid.scroll_display(alacritty_terminal::grid::Scroll::Delta(0));
    }
}

fn window_size(size: GridSize) -> WindowSize {
    WindowSize {
        num_lines: size.rows,
        num_cols: size.cols,
        cell_width: size.cell_width,
        cell_height: size.cell_height,
    }
}

type IoThread = JoinHandle<(EventLoop<DrainOnExit<tty::Pty>, Listener>, LoopState)>;

enum Backend {
    Pty {
        sender: EventLoopSender,
        pid: u32,
        /// The I/O thread. On drop its handle goes to a thread of its own (see
        /// `Drop for Terminal`), so the PTY's teardown (SIGHUP, then a wait for the
        /// child) never runs on the UI thread. `None` once handed over.
        io_thread: Option<IoThread>,
    },
    Display {
        outbox: Vec<u8>,
    },
}

/// A terminal emulator: either attached to a shell through a PTY ([`Terminal::spawn`]) or
/// display-only, fed with bytes ([`Terminal::display_only`]).
///
/// All methods are cheap and non-blocking; output is parsed on a background thread and
/// announced through [`Terminal::signal`].
pub struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    backend: Backend,
    parser: Processor,
    events: Receiver<AlacEvent>,
    signal: Arc<Signal>,
    /// The I/O thread changed the emulator since the last sync.
    changed: Arc<AtomicBool>,
    /// A local operation (feed, scroll, selection, resize) changed it.
    dirty: bool,
    size: GridSize,
    title: Option<String>,
    exited: bool,
    exit_code: Option<i32>,
    default_colors: DefaultColors,
    snapshot: Snapshot,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("size", &self.size)
            .field("pid", &self.child_pid())
            .field("title", &self.title)
            .field("exited", &self.exited)
            .finish_non_exhaustive()
    }
}

/// The program as it goes into a Windows command line. alacritty's Windows backend
/// joins the program and its arguments with spaces and quotes only the arguments,
/// so `C:\Program Files\Git\bin\bash.exe` would be cut at its space: it is quoted
/// here. Elsewhere the program is passed as it is.
fn command_line_program(program: String, windows: bool) -> String {
    if windows && program.contains(' ') && !program.starts_with('"') {
        format!("\"{program}\"")
    } else {
        program
    }
}

fn term_config(scrollback: usize) -> Config {
    Config {
        scrolling_history: scrollback.min(MAX_SCROLLBACK),
        ..Config::default()
    }
}

impl Terminal {
    /// Starts a shell in a new PTY.
    ///
    /// **Call this on the main thread** (or a `std::thread` spawned from it): the child
    /// inherits the calling thread's signal mask, and executor threads block terminal
    /// signals, which would make Ctrl-C ineffective in the shell.
    pub fn spawn(options: SpawnOptions) -> io::Result<Self> {
        let size = options.size.clamped();
        let channel = Channel::new();
        let term = Term::new(
            term_config(options.scrollback),
            &Dims::from(size),
            channel.listener.clone(),
        );
        let term = Arc::new(FairMutex::new(term));

        let mut env = default_env();
        env.extend(options.env);
        #[allow(clippy::needless_update)]
        let pty_options = tty::Options {
            shell: options.shell.map(|cmd| {
                tty::Shell::new(command_line_program(cmd.program, cfg!(windows)), cmd.args)
            }),
            working_directory: options.cwd,
            drain_on_exit: true,
            env,
            // Windows starts a shell from one command line: arguments with spaces
            // have to be quoted into it.
            #[cfg(windows)]
            escape_args: true,
            ..tty::Options::default()
        };
        // A long-lived shell must not take along the pipes of a program another
        // thread is starting (and its start must not lend it its own).
        let pty =
            glint_platform::process::start_alone(|| tty::new(&pty_options, window_size(size), 0))?;
        // The two PTY backends name the shell's process differently.
        #[cfg(not(windows))]
        let pid = pty.child().id();
        #[cfg(windows)]
        let pid = pty
            .child_watcher()
            .pid()
            .map_or(0, std::num::NonZeroU32::get);
        // The wrapper reads the output to its end when the child exits (see `drain.rs`).
        let event_loop = EventLoop::new(
            Arc::clone(&term),
            channel.listener.clone(),
            DrainOnExit::new(pty),
            true,
            false,
        )?;
        let sender = event_loop.channel();
        let io_thread = event_loop.spawn();

        Ok(Self::from_parts(
            term,
            Backend::Pty {
                sender,
                pid,
                io_thread: Some(io_thread),
            },
            channel,
            size,
        ))
    }

    /// A terminal without a process. Feed it output with [`Terminal::feed`]; anything that
    /// would be written to a program (keys, replies) is collected in an outbox, see
    /// [`Terminal::take_written`]. Used for tests, screenshots and task output.
    pub fn display_only(size: GridSize, scrollback: usize) -> Self {
        let size = size.clamped();
        let channel = Channel::new();
        let term = Term::new(
            term_config(scrollback),
            &Dims::from(size),
            channel.listener.clone(),
        );
        Self::from_parts(
            Arc::new(FairMutex::new(term)),
            Backend::Display { outbox: Vec::new() },
            channel,
            size,
        )
    }

    fn from_parts(
        term: Arc<FairMutex<Term<Listener>>>,
        backend: Backend,
        channel: Channel,
        size: GridSize,
    ) -> Self {
        let mut this = Self {
            term,
            backend,
            parser: Processor::new(),
            events: channel.events,
            signal: channel.listener.signal,
            changed: channel.listener.changed,
            dirty: true,
            size,
            title: None,
            exited: false,
            exit_code: None,
            default_colors: DefaultColors::default(),
            snapshot: Snapshot::default(),
        };
        this.sync();
        this
    }

    /// Whether this terminal has no process attached.
    pub fn is_display_only(&self) -> bool {
        matches!(self.backend, Backend::Display { .. })
    }

    /// Process id of the child (the shell, or `login` on macOS).
    pub fn child_pid(&self) -> Option<u32> {
        match &self.backend {
            Backend::Pty { pid, .. } => Some(*pid),
            Backend::Display { .. } => None,
        }
    }

    /// The wake-up signal: notified whenever events are waiting in [`Terminal::pump_events`].
    pub fn signal(&self) -> Arc<Signal> {
        Arc::clone(&self.signal)
    }

    /// Parses `bytes` as if the program had printed them (on the calling thread).
    ///
    /// Bare `\n` only moves down; send `\r\n` for a new line.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut term = self.term.lock();
        self.parser.advance(&mut *term, bytes);
        clamp_display_offset(&mut term);
        self.dirty = true;
    }

    /// Writes bytes to the program (to the outbox for display-only terminals).
    pub fn write(&mut self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // An empty write would make alacritty's I/O loop spin.
        if bytes.is_empty() {
            return;
        }
        match &mut self.backend {
            Backend::Pty { sender, .. } => {
                if let Err(err) = sender.send(Msg::Input(bytes)) {
                    log::debug!("terminal write after exit: {err}");
                }
            }
            Backend::Display { outbox } => outbox.extend_from_slice(&bytes),
        }
    }

    /// Writes user input: like [`Terminal::write`], but first scrolls back to the live screen.
    pub fn input(&mut self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return;
        }
        if self.snapshot.display_offset != 0 || self.term.lock_unfair().grid().display_offset() != 0
        {
            self.scroll(Scroll::Bottom);
        }
        self.write(bytes);
    }

    /// Bytes written to a display-only terminal since the last call (always empty for PTYs).
    pub fn take_written(&mut self) -> Vec<u8> {
        match &mut self.backend {
            Backend::Display { outbox } => std::mem::take(outbox),
            Backend::Pty { .. } => Vec::new(),
        }
    }

    /// Current grid size.
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Resizes the grid and the PTY. Returns `false` when nothing changed.
    pub fn resize(&mut self, size: GridSize) -> bool {
        let size = size.clamped();
        if size == self.size {
            return false;
        }
        self.size = size;
        self.dirty = true;
        if let Backend::Pty { sender, .. } = &self.backend {
            sender.send(Msg::Resize(window_size(size))).ok();
        }
        self.term.lock().resize(Dims::from(size));
        true
    }

    /// Scrolls the viewport through the history.
    pub fn scroll(&mut self, scroll: Scroll) {
        // alacritty adds the delta to the offset as `i32` without overflow checks; no
        // history is longer than `MAX_SCROLLBACK`, so clamping loses nothing.
        let limit = saturate::<i32>(MAX_SCROLLBACK);
        let scroll = match scroll {
            Scroll::Lines(n) => Scroll::Lines(n.clamp(-limit, limit)),
            other => other,
        };
        self.term
            .lock_unfair()
            .scroll_display(convert::scroll(scroll));
        self.dirty = true;
    }

    /// Lines the viewport is scrolled up (`0` = live screen).
    pub fn display_offset(&self) -> usize {
        let term = self.term.lock_unfair();
        let grid = term.grid();
        grid.display_offset().min(grid.history_size())
    }

    /// Lines in the scrollback history.
    pub fn history_size(&self) -> usize {
        self.term.lock_unfair().grid().history_size()
    }

    /// Converts a visible cell to grid coordinates (taking the scroll position into account).
    pub fn viewport_to_grid(&self, row: usize, col: usize) -> GridPoint {
        let offset = saturate::<i32>(self.display_offset());
        GridPoint::new(
            saturate::<i32>(row) - offset,
            col.min(self.size.cols.saturating_sub(1) as usize),
        )
    }

    fn clamp_point(term: &Term<Listener>, point: GridPoint) -> Point {
        let top = -saturate::<i32>(term.grid().history_size());
        let bottom = saturate::<i32>(term.screen_lines()) - 1;
        let last_col = term.columns().saturating_sub(1);
        Point::new(
            Line(point.line.clamp(top, bottom)),
            Column(point.column.min(last_col)),
        )
    }

    /// Starts a selection at `point`.
    pub fn start_selection(&mut self, point: GridPoint, side: Side, kind: SelectionKind) {
        self.dirty = true;
        let mut term = self.term.lock_unfair();
        let point = Self::clamp_point(&term, point);
        term.selection = Some(Selection::new(
            convert::selection_type(kind),
            point,
            convert::side(side),
        ));
    }

    /// Moves the end of the current selection.
    pub fn update_selection(&mut self, point: GridPoint, side: Side) {
        self.dirty = true;
        let mut term = self.term.lock_unfair();
        let point = Self::clamp_point(&term, point);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, convert::side(side));
        }
    }

    /// Selects the whole history and screen.
    pub fn select_all(&mut self) {
        self.dirty = true;
        let mut term = self.term.lock_unfair();
        let top = Point::new(
            Line(-saturate::<i32>(term.grid().history_size())),
            Column(0),
        );
        let bottom = Point::new(
            Line(saturate::<i32>(term.screen_lines()) - 1),
            Column(term.columns().saturating_sub(1)),
        );
        let mut selection = Selection::new(
            convert::selection_type(SelectionKind::Simple),
            top,
            convert::side(Side::Left),
        );
        selection.update(bottom, convert::side(Side::Right));
        term.selection = Some(selection);
    }

    /// Removes the selection.
    pub fn clear_selection(&mut self) {
        self.term.lock_unfair().selection = None;
        self.dirty = true;
    }

    /// The current selection as a valid, non-empty range.
    ///
    /// alacritty 0.26 can produce an out-of-bounds block range (a block that starts on the
    /// right half of the last column), and `selection_to_string` then indexes past the row.
    /// Such ranges select nothing, so they are dropped here before anything reads them.
    fn selection_range(term: &Term<Listener>) -> Option<SelectionRange> {
        let selection = term.selection.as_ref().filter(|s| !s.is_empty())?;
        let range = selection.to_range(term)?;
        let last = term.columns().saturating_sub(1);
        let valid = if range.is_block {
            range.start.column <= range.end.column && range.end.column.0 <= last
        } else {
            range.start <= range.end && range.start.column.0 <= last && range.end.column.0 <= last
        };
        valid.then_some(range)
    }

    /// Whether a non-empty selection exists.
    pub fn has_selection(&self) -> bool {
        Self::selection_range(&self.term.lock_unfair()).is_some()
    }

    /// The selected text (soft-wrapped lines are joined, trailing blanks trimmed).
    pub fn selection_text(&self) -> Option<String> {
        let term = self.term.lock_unfair();
        let range = Self::selection_range(&term)?;
        let ty = term.selection.as_ref()?.ty;
        Some(selection_text::selection_to_string(&term, range, ty)).filter(|s| !s.is_empty())
    }

    /// Clears the scrollback and the screen above the cursor; the cursor's line moves to the
    /// top (like VS Code's "Clear Terminal"). Full-screen programs are left alone.
    pub fn clear(&mut self) {
        self.dirty = true;
        let mut term = self.term.lock();
        if !term.mode().contains(TermMode::ALT_SCREEN) {
            let cursor_line = saturate::<usize>(term.grid().cursor.point.line.0.max(0));
            if cursor_line > 0 {
                term.scroll_up(cursor_line);
                term.move_up(cursor_line);
            }
            term.grid_mut().clear_history();
        }
        term.selection = None;
    }

    /// The title set by the program (OSC 0/2), if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Active terminal modes.
    pub fn modes(&self) -> TermModes {
        convert::modes(*self.term.lock_unfair().mode())
    }

    /// Whether the child process has exited.
    pub fn has_exited(&self) -> bool {
        self.exited
    }

    /// Exit code of the child, once it exited normally.
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// Tells the emulator whether the view is focused and sends a focus report (`ESC[I` /
    /// `ESC[O`) when the program asked for them.
    pub fn set_focused(&mut self, focused: bool) {
        let report = {
            let mut term = self.term.lock_unfair();
            let changed = term.is_focused != focused;
            term.is_focused = focused;
            changed && term.mode().contains(TermMode::FOCUS_IN_OUT)
        };
        if report {
            self.write(if focused {
                &b"\x1b[I"[..]
            } else {
                &b"\x1b[O"[..]
            });
        }
    }

    /// Colors reported to programs that query the palette.
    pub fn set_default_colors(&mut self, colors: DefaultColors) {
        self.default_colors = colors;
    }

    /// Drains pending emulator events: answers queries from the program in arrival order and
    /// returns what the UI needs to know.
    pub fn pump_events(&mut self) -> Vec<TerminalEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            match event {
                AlacEvent::Wakeup => {
                    if !out.contains(&TerminalEvent::Wakeup) {
                        out.push(TerminalEvent::Wakeup);
                    }
                }
                AlacEvent::Title(title) => {
                    self.title = (!title.is_empty()).then_some(title);
                    out.push(TerminalEvent::TitleChanged);
                }
                AlacEvent::ResetTitle => {
                    self.title = None;
                    out.push(TerminalEvent::TitleChanged);
                }
                AlacEvent::ClipboardStore(_, text) => out.push(TerminalEvent::ClipboardStore(text)),
                // OSC 52 reads are disabled in the config (clipboard exfiltration risk).
                AlacEvent::ClipboardLoad(..) => {}
                AlacEvent::ColorRequest(index, format) => {
                    let custom = (index < COLOR_SLOTS)
                        .then(|| self.term.lock_unfair().colors()[index])
                        .flatten();
                    let rgb = custom
                        .map(convert::rgb)
                        .unwrap_or_else(|| self.default_colors.for_index(index));
                    let reply = format(convert::alac_rgb(rgb));
                    self.write(reply.into_bytes());
                }
                AlacEvent::PtyWrite(text) => self.write(text.into_bytes()),
                AlacEvent::TextAreaSizeRequest(format) => {
                    let reply = format(window_size(self.size));
                    self.write(reply.into_bytes());
                }
                AlacEvent::CursorBlinkingChange => out.push(TerminalEvent::CursorBlinkingChanged),
                AlacEvent::Bell => out.push(TerminalEvent::Bell),
                AlacEvent::ChildExit(status) => self.exit_code = status.code(),
                AlacEvent::Exit => {
                    self.exited = true;
                    out.push(TerminalEvent::Exited(self.exit_code));
                }
                AlacEvent::MouseCursorDirty => {}
            }
        }
        out
    }

    /// The last snapshot taken by [`Terminal::sync`].
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Copies the visible state out of the emulator and returns it. The lock is held only
    /// while copying, and nothing is copied when nothing changed since the last sync (idle
    /// frames, caret blinks).
    pub fn sync(&mut self) -> &Snapshot {
        self.sync_at(Instant::now())
    }

    /// [`Terminal::sync`] at `now`: an update that the program should have ended by then
    /// (mode 2026) is shown as it is.
    pub(super) fn sync_at(&mut self, now: Instant) -> &Snapshot {
        let mut term = self.term.lock_unfair();

        // A display-only parser has no I/O loop to end an expired synchronized update.
        let sync_expired = self
            .parser
            .sync_timeout()
            .sync_timeout()
            .is_some_and(|deadline| deadline <= now);
        if sync_expired {
            self.parser.stop_sync(&mut *term);
        }
        let changed = self.changed.swap(false, Ordering::AcqRel);
        if !(changed || sync_expired || std::mem::take(&mut self.dirty)) {
            return &self.snapshot;
        }

        // Output parsed on the PTY thread may have pushed the offset past the history.
        clamp_display_offset(&mut term);
        let snapshot = &mut self.snapshot;
        let grid = term.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let size = GridSize {
            cols: saturate::<u16>(cols),
            rows: saturate::<u16>(rows),
            ..self.size
        };
        snapshot.ensure_size(size);
        let offset = grid.display_offset();

        for row in 0..rows {
            let line = Line(saturate::<i32>(row) - saturate::<i32>(offset));
            let src = &grid[line];
            for col in 0..cols {
                let dst = &mut snapshot.cells[row * cols + col];
                convert::store_cell(dst, &src[Column(col)]);
            }
        }

        let content = term.renderable_content();
        let cursor_row = content.cursor.point.line.0 + saturate::<i32>(offset);
        let cursor_visible = (0..saturate::<i32>(rows)).contains(&cursor_row);
        let wide = grid[content.cursor.point].flags.contains(Flags::WIDE_CHAR);
        snapshot.cursor = CursorState {
            row: saturate(cursor_row),
            col: content.cursor.point.column.0,
            shape: convert::cursor_shape(content.cursor.shape),
            blinking: term.cursor_style().blinking,
            wide,
            visible: cursor_visible,
        };
        snapshot.selection = Self::selection_range(&term).map(|range| SelectionSpan {
            start: GridPoint::new(range.start.line.0, range.start.column.0),
            end: GridPoint::new(range.end.line.0, range.end.column.0),
            is_block: range.is_block,
        });
        snapshot.display_offset = offset;
        snapshot.history_size = grid.history_size();
        snapshot.modes = convert::modes(content.mode);
        for (slot, color) in snapshot.colors.iter_mut().enumerate() {
            *color = content.colors[slot].map(convert::rgb);
        }
        drop(term);
        &self.snapshot
    }

    /// The visible text (trailing blanks trimmed), after a [`Terminal::sync`].
    pub fn visible_text(&mut self) -> String {
        self.sync().text()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Backend::Pty {
            sender, io_thread, ..
        } = &mut self.backend
        {
            sender.send(Msg::Shutdown).ok();
            // Whoever drops the handle of an I/O thread that has already ended also
            // drops what the thread returned, the PTY with it, and the PTY's drop
            // sends SIGHUP and waits for the child. On Linux the thread can end
            // between `Shutdown` and this drop, and a child that ignores SIGHUP would
            // then hold the UI thread until it exits. A thread of its own takes the
            // handle: it waits if the I/O thread has ended, and only detaches it if
            // not.
            if let Some(handle) = io_thread.take()
                && let Err(error) = std::thread::Builder::new()
                    .name("terminal-teardown".into())
                    .spawn(move || drop(handle))
            {
                log::warn!("could not start a thread: {error}");
            }
        }
    }
}

#[cfg(test)]
mod command_line_tests {
    use super::command_line_program;

    #[test]
    fn a_windows_program_path_with_a_space_is_quoted() {
        let git_bash = r"C:\Program Files\Git\bin\bash.exe".to_string();
        assert_eq!(
            command_line_program(git_bash.clone(), true),
            format!("\"{git_bash}\"")
        );
        // Already quoted, or nothing to protect.
        assert_eq!(
            command_line_program(format!("\"{git_bash}\""), true),
            format!("\"{git_bash}\"")
        );
        assert_eq!(command_line_program("pwsh.exe".into(), true), "pwsh.exe");
        // Unix passes the program to `exec` as it is.
        assert_eq!(
            command_line_program("/Applications/My Shell/sh".into(), false),
            "/Applications/My Shell/sh"
        );
    }
}

/// Teardown when the I/O thread has already ended, the order a quick `Shutdown` can
/// take on Linux. The PTY's drop sends SIGHUP and waits for the child; that must not
/// happen on the thread that drops the terminal (the UI thread).
#[cfg(test)]
#[cfg(unix)]
mod teardown_tests {
    use glint_platform::timing::HANG_GUARD;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn dropping_after_the_io_thread_ended_does_not_wait_for_the_child() {
        let mut term = Terminal::spawn(SpawnOptions {
            shell: Some(ShellCommand::new(
                "/bin/sh",
                ["-c", "trap '' HUP; echo armed; sleep 3"],
            )),
            size: GridSize::new(80, 24),
            ..SpawnOptions::default()
        })
        .expect("spawn");
        let deadline = Instant::now() + HANG_GUARD;
        while !term.visible_text().contains("armed") {
            term.pump_events();
            assert!(Instant::now() < deadline, "the shell never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The I/O thread ends before the terminal is dropped.
        if let Backend::Pty {
            sender,
            io_thread: Some(io_thread),
            ..
        } = &term.backend
        {
            sender.send(Msg::Shutdown).ok();
            while !io_thread.is_finished() {
                assert!(Instant::now() < deadline, "the I/O thread never ended");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let started = Instant::now();
        drop(term);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "drop blocked for {:?}",
            started.elapsed()
        );
    }
}
