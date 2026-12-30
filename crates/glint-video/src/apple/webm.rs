//! WebM / Matroska backend: our demuxer, VideoToolbox for video, AudioToolbox
//! for audio, and `AVSampleBufferRenderSynchronizer` as the clock.
//!
//! A worker thread demuxes and decodes ahead into a small queue of frames and
//! feeds an `AVSampleBufferAudioRenderer`. The main thread owns the clock: it
//! starts it once the worker reports the queue is primed, and `frame()` picks
//! the newest frame whose time has come.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_platform::num::saturate;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_av_foundation::{
    AVQueuedSampleBufferRendering, AVSampleBufferAudioRenderer, AVSampleBufferRenderSynchronizer,
};

use super::util::{cmtime_from_duration, duration_from_cmtime};
use crate::{Error, Frame, Info, State};

mod audio;
mod video;
mod worker;

/// Frames whose time is at most this far in the future count as due, so a
/// frame is not shown one refresh late because of clock jitter.
const DUE_TOLERANCE: i64 = 4_000_000;

/// A frame that can cross to the main thread.
pub(crate) struct SendFrame(pub Frame);

// SAFETY: CVPixelBuffers are thread-safe, reference-counted CF objects; the
// decoder never touches a buffer after handing it out.
unsafe impl Send for SendFrame {}

/// The audio renderer, shared between the main thread (volume) and the worker
/// (enqueueing).
pub(crate) struct Renderer(pub Retained<AVSampleBufferAudioRenderer>);

// SAFETY: AVSampleBufferAudioRenderer is designed to be fed from a background
// queue while it is controlled elsewhere.
unsafe impl Send for Renderer {}
// SAFETY: for the same reason, the two threads may hold it at once. While the worker enqueues,
// flushes and asks for readiness, the main thread only sets the volume and mute; it flushes only
// after it has joined the worker (`WebmPlayer`'s `Drop`).
unsafe impl Sync for Renderer {}

pub(crate) enum Status {
    Loading,
    Ready(Info),
    Failed(String),
}

/// State shared with the worker. `generation` counts seeks; the worker tags
/// its output with the generation it was produced for.
pub(crate) struct SharedState {
    pub status: Status,
    pub generation: u64,
    /// A seek the worker has not started yet (target in ns).
    pub seek: Option<i64>,
    /// Decoded frames of the current generation, by time.
    pub frames: VecDeque<(i64, SendFrame)>,
    /// The current generation has its first frame and enough audio queued.
    pub primed: bool,
    /// The worker delivered everything up to the end of the file.
    pub finished: bool,
    pub stop: bool,
}

pub(crate) struct Shared {
    pub state: Mutex<SharedState>,
    pub wake: Condvar,
}

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) struct WebmPlayer {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    synchronizer: Retained<AVSampleBufferRenderSynchronizer>,
    renderer: Arc<Renderer>,
    info: RefCell<Option<Info>>,
    failed: RefCell<Option<String>>,
    generation: Cell<u64>,
    /// The user wants playback to run.
    playing: Cell<bool>,
    /// The clock is running (playing and primed).
    running: Cell<bool>,
    ended: Cell<bool>,
    looping: Cell<bool>,
    volume: Cell<f32>,
    muted: Cell<bool>,
    /// Where the clock stands while it is stopped (ns).
    position: Cell<i64>,
    /// Show the next queued frame whatever its time (after opening or seeking).
    show_next: Cell<bool>,
    last_frame: Option<Frame>,
}

impl WebmPlayer {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        // SAFETY: plain object construction and configuration.
        let (synchronizer, renderer) = unsafe {
            let synchronizer = AVSampleBufferRenderSynchronizer::new();
            let renderer = AVSampleBufferAudioRenderer::new();
            synchronizer.addRenderer(ProtocolObject::from_ref(&*renderer));
            // We gate starts ourselves (see `primed`).
            synchronizer.setDelaysRateChangeUntilHasSufficientMediaData(false);
            synchronizer.setRate_time(0.0, cmtime_from_duration(Duration::ZERO));
            (synchronizer, renderer)
        };
        let renderer = Arc::new(Renderer(renderer));
        let shared = Arc::new(Shared {
            state: Mutex::new(SharedState {
                status: Status::Loading,
                generation: 0,
                seek: None,
                frames: VecDeque::new(),
                primed: false,
                finished: false,
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let worker = {
            let shared = shared.clone();
            let renderer = renderer.clone();
            let path = path.to_owned();
            std::thread::Builder::new()
                .name("glint-video-webm".to_owned())
                .spawn(move || {
                    let run =
                        std::panic::AssertUnwindSafe(|| worker::run(&path, &shared, &renderer));
                    if std::panic::catch_unwind(run).is_err() {
                        // Never leave the UI waiting on a dead worker.
                        let mut state = shared.lock();
                        state.status =
                            Status::Failed("The video decoder stopped unexpectedly".to_owned());
                    }
                })
                .map_err(|err| Error::new(format!("Cannot start the video decoder: {err}")))?
        };
        Ok(Self {
            shared,
            worker: Some(worker),
            synchronizer,
            renderer,
            info: RefCell::new(None),
            failed: RefCell::new(None),
            generation: Cell::new(0),
            playing: Cell::new(false),
            running: Cell::new(false),
            ended: Cell::new(false),
            looping: Cell::new(false),
            volume: Cell::new(1.0),
            muted: Cell::new(false),
            position: Cell::new(0),
            show_next: Cell::new(true),
            last_frame: None,
        })
    }

    fn clock_now(&self) -> i64 {
        if self.running.get() {
            // SAFETY: plain property read.
            let now = unsafe { self.synchronizer.currentTime() };
            saturate::<i64>(duration_from_cmtime(now).as_nanos())
        } else {
            self.position.get()
        }
    }

    fn set_clock(&self, rate: f32, time: i64) {
        let time = Duration::from_nanos(saturate::<u64>(time.max(0)));
        // SAFETY: plain method call.
        unsafe {
            self.synchronizer
                .setRate_time(rate, cmtime_from_duration(time))
        };
    }

    fn duration_ns(&self) -> Option<i64> {
        self.info
            .borrow()
            .as_ref()
            .map(|info| saturate::<i64>(info.duration.as_nanos()))
    }

    /// Advances the state machine: loading, starting the clock once primed,
    /// end of playback.
    fn poll(&self) {
        let state = self.shared.lock();
        if self.info.borrow().is_none() && self.failed.borrow().is_none() {
            match &state.status {
                Status::Loading => return,
                Status::Ready(info) => *self.info.borrow_mut() = Some(info.clone()),
                Status::Failed(message) => {
                    *self.failed.borrow_mut() = Some(message.clone());
                    self.playing.set(false);
                    return;
                }
            }
        }
        if let Status::Failed(message) = &state.status
            && self.failed.borrow().is_none()
        {
            *self.failed.borrow_mut() = Some(message.clone());
            self.stop_clock();
            self.playing.set(false);
            return;
        }
        let Some(duration) = self.duration_ns() else {
            return;
        };
        if !self.playing.get() {
            return;
        }
        if !self.running.get() {
            if state.primed {
                self.set_clock(1.0, self.position.get());
                self.running.set(true);
            }
            return;
        }
        if state.finished && state.frames.is_empty() && self.clock_now() >= duration {
            if self.looping.get() {
                drop(state);
                self.seek_to(0);
            } else {
                drop(state);
                self.stop_clock();
                self.position.set(duration);
                self.playing.set(false);
                self.ended.set(true);
            }
        }
    }

    fn stop_clock(&self) {
        if self.running.get() {
            self.position.set(self.clock_now());
            self.running.set(false);
        }
        self.set_clock(0.0, self.position.get());
    }

    fn seek_to(&self, target: i64) {
        let target = match self.duration_ns() {
            Some(duration) => target.clamp(0, duration),
            None => target.max(0),
        };
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        {
            let mut state = self.shared.lock();
            state.generation = generation;
            state.seek = Some(target);
            state.frames.clear();
            state.primed = false;
            state.finished = false;
        }
        self.shared.wake.notify_all();
        self.running.set(false);
        self.position.set(target);
        self.set_clock(0.0, target);
        self.show_next.set(true);
        self.ended.set(false);
    }

    pub(crate) fn state(&self) -> State {
        self.poll();
        if let Some(message) = &*self.failed.borrow() {
            return State::Failed(message.clone());
        }
        if self.info.borrow().is_some() {
            State::Ready
        } else {
            State::Loading
        }
    }

    pub(crate) fn info(&self) -> Option<Info> {
        self.poll();
        if self.failed.borrow().is_some() {
            return None;
        }
        self.info.borrow().clone()
    }

    pub(crate) fn play(&self) {
        self.poll();
        if self.failed.borrow().is_some() || self.playing.get() {
            return;
        }
        let at_end = self
            .duration_ns()
            .is_some_and(|duration| self.position.get() >= duration);
        if self.ended.get() || at_end {
            self.seek_to(0);
        }
        self.ended.set(false);
        self.playing.set(true);
        self.poll();
    }

    pub(crate) fn pause(&self) {
        self.playing.set(false);
        self.stop_clock();
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.poll();
        self.playing.get()
    }

    pub(crate) fn ended(&self) -> bool {
        self.poll();
        self.ended.get()
    }

    pub(crate) fn seek(&self, to: Duration) {
        self.seek_to(i64::try_from(to.as_nanos()).unwrap_or(i64::MAX));
    }

    pub(crate) fn position(&self) -> Duration {
        let now = self.clock_now().max(0);
        let now = self.duration_ns().map_or(now, |duration| now.min(duration));
        Duration::from_nanos(saturate::<u64>(now))
    }

    pub(crate) fn set_volume(&self, volume: f32) {
        self.volume.set(volume);
        // SAFETY: plain property write.
        unsafe { self.renderer.0.setVolume(volume) };
    }

    pub(crate) fn volume(&self) -> f32 {
        self.volume.get()
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        // SAFETY: plain property write.
        unsafe { self.renderer.0.setMuted(muted) };
    }

    pub(crate) fn muted(&self) -> bool {
        self.muted.get()
    }

    pub(crate) fn set_looping(&self, looping: bool) {
        self.looping.set(looping);
    }

    pub(crate) fn looping(&self) -> bool {
        self.looping.get()
    }

    pub(crate) fn frame(&mut self) -> Option<Frame> {
        self.poll();
        let now = self.clock_now();
        let mut taken = None;
        {
            let mut state = self.shared.lock();
            if self.show_next.get()
                && let Some(first) = state.frames.pop_front()
            {
                taken = Some(first);
                self.show_next.set(false);
            }
            while state
                .frames
                .front()
                .is_some_and(|(time, _)| *time <= now + DUE_TOLERANCE)
            {
                taken = state.frames.pop_front();
            }
        }
        if let Some((_, frame)) = taken {
            self.last_frame = Some(frame.0);
            // Room in the queue: let the worker decode on.
            self.shared.wake.notify_all();
        }
        self.last_frame.clone()
    }
}

impl Drop for WebmPlayer {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            worker.join().ok();
        }
        // SAFETY: plain method calls on objects we own.
        unsafe {
            self.synchronizer.setRate(0.0);
            self.renderer.0.flush();
        }
    }
}
