//! The performance log: where Glint spends its time in the real app.
//!
//! With `GLINT_TIMING=1`, or for 60 s after **Help: Record Performance**
//! (`glint.perf.record`), every frame that takes longer than [`SLOW_FRAME`] is written to
//! `<data>/perf/<time>.log` with its render, layout, prepaint and paint times and the
//! views that took time in it. Each minute (and when the recording stops) a line says how
//! many frames were drawn, which programs were started through
//! [`glint_platform::process::Spawn`], by name, and which main-thread tasks ran over
//! [`LONG_TASK`] at once, by the place that spawned them (GPUI's profiler times them).
//!
//! A frame is measured by [`frame`], which wraps the workspace's element tree, and
//! [`frame_started`], which the workspace calls first thing in its render. A view's share
//! is measured by [`view`], which wraps the element of a tab's view where a pane shows
//! it: its time includes the view's render and the layout its elements ask for.
//!
//! While nothing is recorded the wrappers are not built: a frame costs one atomic load
//! per wrapped view more. The file is written on a thread of its own; the main thread
//! only waits for it to open the file and, at the stop, to write the last lines.
//!
//! The log stays on the machine: nothing is sent anywhere.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Sender, unbounded};
use glint_platform::date;
use glint_tools::errors::saying;
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

/// A frame that takes longer than this is written down: one frame at 60 Hz.
pub const SLOW_FRAME: Duration = Duration::from_millis(16);

/// How long **Record Performance** records.
pub const RECORD_FOR: Duration = Duration::from_secs(60);

/// A view under this share of a slow frame is left out of its line.
const VIEW_FLOOR: Duration = Duration::from_micros(500);

/// At most this many views are listed for a frame, the slowest first.
const MAX_VIEWS: usize = 12;

/// A main-thread task that runs longer than this at once is named in the minute's line
/// by the place that spawned it: half a frame.
pub const LONG_TASK: Duration = Duration::from_millis(8);

/// At most this many spawn sites of long tasks are named in a minute's line.
const MAX_TASK_SITES: usize = 10;

/// How often a running recording collects the main thread's long tasks (see [`tick`]):
/// GPUI keeps every task's timing while it traces, so its buffers are emptied this often.
pub const TICK: Duration = Duration::from_secs(10);

/// Whether a recording is on. Read on every frame, so it is an atomic of its own.
static ON: AtomicBool = AtomicBool::new(false);

/// Tells one recording from the next, so a timer of an earlier one stops nothing.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The recording in progress.
static RECORDING: Mutex<Option<Recording>> = Mutex::new(None);

/// Who started a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// `GLINT_TIMING` is set: the recording runs until Glint quits.
    Environment,
    /// **Record Performance**: it stops by itself after [`RECORD_FOR`].
    Command,
}

/// A recording in progress: where it writes, and the counts of the minute so far.
struct Recording {
    path: PathBuf,
    trigger: Trigger,
    generation: u64,
    started: Instant,
    minute_started: Instant,
    frames: u64,
    slow_frames: u64,
    /// Long main-thread tasks this minute, by spawn site: how many and the longest.
    tasks: HashMap<String, (u64, Duration)>,
    lines: Sender<String>,
    writer: std::thread::JoinHandle<std::io::Result<()>>,
}

/// What a running recording is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    /// The log file.
    pub path: PathBuf,
    /// Who started it.
    pub trigger: Trigger,
    /// Tells it from later recordings (see [`stop_if`]).
    pub generation: u64,
}

/// A recording is on.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The recording in progress, if any.
pub fn running() -> Option<Running> {
    let recording = RECORDING.lock().unwrap_or_else(PoisonError::into_inner);
    recording.as_ref().map(|r| Running {
        path: r.path.clone(),
        trigger: r.trigger,
        generation: r.generation,
    })
}

/// The folder the logs go to: `<data>/perf`.
pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("perf")
}

/// Why a recording did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// A recording is already on: this one.
    Already(Running),
    /// The log file could not be made: the reason, with its path.
    Failed(String),
}

/// How long [`start`] waits for the writer thread to open the file.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// Starts recording into a new file in `folder`, named by the time (UTC). A recording
/// already on is kept and given back; a file that cannot be made starts nothing.
pub fn start(folder: &Path, trigger: Trigger) -> Result<Running, NotStarted> {
    let mut recording = RECORDING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = recording.as_ref() {
        return Err(NotStarted::Already(Running {
            path: r.path.clone(),
            trigger: r.trigger,
            generation: r.generation,
        }));
    }
    let now = SystemTime::now();
    let path = folder.join(format!("{}.log", date::utc(now, "-", "")));
    let (lines, receiver) = unbounded::<String>();
    let (opened, opened_receiver) = crossbeam_channel::bounded::<std::io::Result<()>>(1);
    let target = path.clone();
    let writer = std::thread::Builder::new()
        .name("glint-perf-log".into())
        .spawn(move || -> std::io::Result<()> {
            let file = target
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::File::create(&target));
            let file = match file {
                Ok(file) => {
                    opened.send(Ok(())).ok();
                    file
                }
                Err(error) => {
                    // The one who asked says why; there is nothing to write.
                    opened.send(Err(error)).ok();
                    return Ok(());
                }
            };
            let mut file = std::io::BufWriter::new(file);
            // Written as it comes, so a log of a Glint that hangs or crashes still
            // holds what came before.
            for line in receiver {
                file.write_all(line.as_bytes())?;
                file.flush()?;
            }
            Ok(())
        });
    let writer = match writer {
        Ok(writer) => writer,
        Err(error) => {
            return Err(NotStarted::Failed(format!(
                "{}: no thread to write it: {error}",
                path.display()
            )));
        }
    };
    match opened_receiver.recv_timeout(OPEN_WAIT) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            return Err(NotStarted::Failed(format!("{}: {error}", path.display())));
        }
        Err(_) => {
            return Err(NotStarted::Failed(format!(
                "{}: the file did not open",
                path.display()
            )));
        }
    }
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let started = Instant::now();
    lines
        .send(format!(
            "Glint {} performance log, started {} UTC ({})\n\
             Frames over {} ms: total = render + layout + prepaint + paint. render: the \
             workspace renders and its elements ask for their layout; layout: the window's \
             layout is computed; prepaint: elements are placed, and a tab whose view changed \
             renders here (tabs are cached). Under a frame, the tabs that took time in it: \
             their render and layout, wherever GPUI ran it, and their paint.\n\n",
            env!("CARGO_PKG_VERSION"),
            date::utc(now, " ", ":"),
            match trigger {
                Trigger::Environment => "GLINT_TIMING".to_string(),
                Trigger::Command => format!("Record Performance, {} s", RECORD_FOR.as_secs()),
            },
            SLOW_FRAME.as_millis(),
        ))
        .ok();
    glint_platform::process::count_starts(true);
    // GPUI times the tasks it runs, with their spawn sites, while it traces.
    gpui_kit::profiler::set_trace_enabled(true);
    *recording = Some(Recording {
        path: path.clone(),
        trigger,
        generation,
        started,
        minute_started: started,
        frames: 0,
        slow_frames: 0,
        tasks: HashMap::new(),
        lines,
        writer,
    });
    ON.store(true, Ordering::Relaxed);
    Ok(Running {
        path,
        trigger,
        generation,
    })
}

/// Stops the recording in progress, writes the counts of its last minute and waits
/// for the file to be written. Gives the file, or why it could not be written.
pub fn stop() -> Option<anyhow::Result<PathBuf>> {
    stop_matching(|_| true)
}

/// Stops the recording `generation` if it is still the one in progress (a timer of an
/// earlier recording stops nothing). See [`stop`].
pub fn stop_if(generation: u64) -> Option<anyhow::Result<PathBuf>> {
    stop_matching(|r| r.generation == generation)
}

fn stop_matching(matches: impl FnOnce(&Recording) -> bool) -> Option<anyhow::Result<PathBuf>> {
    let mut recording = {
        let mut slot = RECORDING.lock().unwrap_or_else(PoisonError::into_inner);
        if !slot.as_ref().is_some_and(matches) {
            return None;
        }
        ON.store(false, Ordering::Relaxed);
        slot.take()?
    };
    collect_long_tasks(&mut recording);
    write_counts(&mut recording, Instant::now());
    glint_platform::process::count_starts(false);
    gpui_kit::profiler::set_trace_enabled(false);
    let Recording {
        path,
        lines,
        writer,
        ..
    } = recording;
    drop(lines);
    Some(match writer.join() {
        Ok(Ok(())) => Ok(path),
        Ok(Err(error)) => Err(saying(error, |error| {
            format!("{}: {error}", path.display())
        })),
        Err(_) => Err(anyhow::anyhow!("{}: the writer stopped", path.display())),
    })
}

/// Collects the main thread's long tasks, and writes the counts of the minute so far
/// if a minute has passed. Called on the main thread every [`TICK`] while a recording
/// runs, so a minute with no frames is written too.
pub fn tick() {
    let mut recording = RECORDING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = recording.as_mut() {
        collect_long_tasks(r);
        let now = Instant::now();
        if now.duration_since(r.minute_started) >= Duration::from_secs(60) {
            write_counts(r, now);
        }
    }
}

/// Takes the tasks GPUI timed on this thread (the main thread: [`tick`] and [`stop`] run
/// there) and keeps those over [`LONG_TASK`] by spawn site. GPUI's buffers are emptied
/// after each look, so a long recording does not grow them.
fn collect_long_tasks(recording: &mut Recording) {
    let timings =
        gpui_kit::profiler::get_current_thread_timings(gpui_kit::TasksIncluded::OnlyCompleted);
    for timing in timings.timings {
        let took = timing.end.0.saturating_duration_since(timing.start);
        if took <= LONG_TASK {
            continue;
        }
        let site = format!("{}:{}", timing.location.file(), timing.location.line());
        let entry = recording.tasks.entry(site).or_default();
        entry.0 += 1;
        entry.1 = entry.1.max(took);
    }
    // Turning tracing off and on again empties every thread's buffer of timings.
    gpui_kit::profiler::set_trace_enabled(false);
    gpui_kit::profiler::set_trace_enabled(true);
}

/// Writes the frames, program starts and long main-thread tasks counted since the last
/// such line.
fn write_counts(recording: &mut Recording, now: Instant) {
    let starts = glint_platform::process::take_start_counts();
    // The stop right after a minute's line has nothing new to say.
    if recording.frames == 0
        && starts.is_empty()
        && recording.tasks.is_empty()
        && now.duration_since(recording.minute_started) < Duration::from_secs(1)
    {
        return;
    }
    let from = recording.minute_started.duration_since(recording.started);
    let to = now.duration_since(recording.started);
    let mut line = format!(
        "== {}–{}: {} frames drawn, {} over {} ms",
        clock(from),
        clock(to),
        recording.frames,
        recording.slow_frames,
        SLOW_FRAME.as_millis(),
    );
    if starts.is_empty() {
        line.push_str("; no programs started\n");
    } else {
        line.push_str("; programs started: ");
        let names: Vec<String> = starts
            .iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        line.push_str(&names.join(", "));
        line.push('\n');
    }
    let mut tasks: Vec<(String, (u64, Duration))> = recording.tasks.drain().collect();
    tasks.sort_by(|a, b| b.1.1.cmp(&a.1.1).then_with(|| a.0.cmp(&b.0)));
    for (site, (count, longest)) in tasks.iter().take(MAX_TASK_SITES) {
        writeln!(
            line,
            "    main-thread task over {} ms: {site} ×{count}, longest {}",
            LONG_TASK.as_millis(),
            ms(*longest),
        )
        .ok();
    }
    if tasks.len() > MAX_TASK_SITES {
        writeln!(line, "    … and {} more", tasks.len() - MAX_TASK_SITES).ok();
    }
    recording.lines.send(line).ok();
    recording.minute_started = now;
    recording.frames = 0;
    recording.slow_frames = 0;
}

/// `mm:ss` of a time since the recording started.
fn clock(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// The frame being drawn on this thread.
struct Frame {
    started: Instant,
    /// When the wrapped tree began asking for its layout: the workspace's own render
    /// is the time before it.
    tree_started: Option<Instant>,
    render: Duration,
    layout: Duration,
    prepaint: Duration,
    paint: Duration,
    views: Vec<ViewTime>,
}

/// One view's share of a frame.
struct ViewTime {
    name: &'static str,
    render: Duration,
    prepaint: Duration,
    paint: Duration,
}

impl ViewTime {
    fn total(&self) -> Duration {
        self.render + self.prepaint + self.paint
    }
}

thread_local! {
    static FRAME: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

/// Marks the start of a frame. The workspace calls it first thing in its render.
pub fn frame_started() {
    if !is_on() {
        return;
    }
    FRAME.with_borrow_mut(|frame| {
        *frame = Some(Frame {
            started: Instant::now(),
            tree_started: None,
            render: Duration::ZERO,
            layout: Duration::ZERO,
            prepaint: Duration::ZERO,
            paint: Duration::ZERO,
            views: Vec::new(),
        });
    });
}

/// The workspace's element tree, measured while a recording is on.
pub fn frame(element: impl IntoElement) -> AnyElement {
    let element = element.into_any_element();
    if is_on() {
        FrameProbe { child: element }.into_any_element()
    } else {
        element
    }
}

/// A view's element, its time measured while a recording is on. `name` is the view's
/// type (the last part of its path is kept).
pub fn view(name: &'static str, element: impl IntoElement) -> AnyElement {
    let element = element.into_any_element();
    if is_on() {
        ViewProbe {
            name: short_name(name),
            child: element,
        }
        .into_any_element()
    } else {
        element
    }
}

/// `glint_tools::chats::ChatView<…>` → `ChatView`.
fn short_name(name: &'static str) -> &'static str {
    let plain = name.split('<').next().unwrap_or(name);
    plain.rsplit("::").next().unwrap_or(plain)
}

/// Measures the frame around the workspace's element tree.
struct FrameProbe {
    child: AnyElement,
}

/// Measures one view inside a frame.
struct ViewProbe {
    name: &'static str,
    child: AnyElement,
}

/// When the wrapped tree finished asking for its layout.
pub struct AfterLayout(Option<Instant>);

impl Element for FrameProbe {
    type RequestLayoutState = AfterLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let start = Instant::now();
        FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame.as_mut() {
                frame.tree_started = Some(start);
            }
        });
        let layout = self.child.request_layout(window, cx);
        let end = Instant::now();
        FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame.as_mut() {
                frame.render = end.duration_since(frame.started);
                // The workspace's own render: before its tree asked for its layout.
                let own = start.duration_since(frame.started);
                frame.views.push(ViewTime {
                    name: "Workspace",
                    render: own,
                    prepaint: Duration::ZERO,
                    paint: Duration::ZERO,
                });
            }
        });
        (layout, AfterLayout(Some(end)))
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        after_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let start = Instant::now();
        self.child.prepaint(window, cx);
        let end = Instant::now();
        FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame.as_mut() {
                // Between the tree's layout request and its prepaint GPUI computes the
                // layout of the whole window.
                frame.layout = after_layout
                    .0
                    .map(|at| start.duration_since(at))
                    .unwrap_or_default();
                frame.prepaint = end.duration_since(start);
            }
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _after_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let start = Instant::now();
        self.child.paint(window, cx);
        let end = Instant::now();
        let Some(mut frame) = FRAME.with_borrow_mut(Option::take) else {
            return;
        };
        frame.paint = end.duration_since(start);
        frame_finished(frame, end);
    }
}

impl Element for ViewProbe {
    /// Where this view's entry is in the frame's list, for its prepaint and paint.
    type RequestLayoutState = Option<usize>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let start = Instant::now();
        let layout = self.child.request_layout(window, cx);
        let render = start.elapsed();
        let index = FRAME.with_borrow_mut(|frame| {
            let frame = frame.as_mut()?;
            frame.views.push(ViewTime {
                name: self.name,
                render,
                prepaint: Duration::ZERO,
                paint: Duration::ZERO,
            });
            Some(frame.views.len() - 1)
        });
        (layout, index)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        index: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let start = Instant::now();
        self.child.prepaint(window, cx);
        let took = start.elapsed();
        add_to_view(*index, |view| view.prepaint += took);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        index: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let start = Instant::now();
        self.child.paint(window, cx);
        let took = start.elapsed();
        add_to_view(*index, |view| view.paint += took);
    }
}

/// Adds to the view entry at `index` in the frame being drawn: two tabs of one type
/// each keep their own time.
fn add_to_view(index: Option<usize>, add: impl FnOnce(&mut ViewTime)) {
    FRAME.with_borrow_mut(|frame| {
        if let Some(view) = index.and_then(|index| frame.as_mut()?.views.get_mut(index)) {
            add(view);
        }
    });
}

/// Counts a finished frame and writes it down if it was slow.
fn frame_finished(mut frame: Frame, end: Instant) {
    let total = end.duration_since(frame.started);
    let mut recording = RECORDING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(recording) = recording.as_mut() else {
        return;
    };
    recording.frames += 1;
    if total <= SLOW_FRAME {
        return;
    }
    recording.slow_frames += 1;
    frame.views.sort_by_key(|v| std::cmp::Reverse(v.total()));
    let mut line = format!(
        "{} frame {} = render {} + layout {} + prepaint {} + paint {}\n",
        clock_ms(frame.started.duration_since(recording.started)),
        ms(total),
        ms(frame.render),
        ms(frame.layout),
        ms(frame.prepaint),
        ms(frame.paint),
    );
    for view in frame
        .views
        .iter()
        .filter(|v| v.total() >= VIEW_FLOOR)
        .take(MAX_VIEWS)
    {
        writeln!(
            line,
            "    {} {}: render and layout {}, paint {}",
            view.name,
            ms(view.total()),
            ms(view.render + view.prepaint),
            ms(view.paint),
        )
        .ok();
    }
    recording.lines.send(line).ok();
}

/// `12.3 ms`.
fn ms(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1000.)
}

/// `01:02.345`: minutes, seconds and milliseconds since the recording started.
fn clock_ms(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    format!(
        "{:02}:{:02}.{:03}",
        secs / 60,
        secs % 60,
        elapsed.subsec_millis()
    )
}
