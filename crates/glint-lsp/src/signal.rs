//! Handing what the servers say from their threads to whoever shows it.
//!
//! [`Events`] is a queue that any thread pushes to; its [`Signal`] wakes one
//! waiting task (the app's UI loop awaits [`Signal::wait`], then drains the
//! queue). Several pushes before the task runs wake it once.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

/// Locks `mutex`, also after a thread panicked with it held (the data is
/// plain state that stays usable).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A coalescing wake-up flag.
#[derive(Default)]
pub struct Signal {
    state: Mutex<SignalState>,
}

#[derive(Default)]
struct SignalState {
    pending: bool,
    waker: Option<Waker>,
}

impl Signal {
    /// A new signal.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Marks the signal pending and wakes the waiting task, if any.
    pub fn notify(&self) {
        let waker = {
            let mut state = lock(&self.state);
            state.pending = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Resolves once the signal was notified since the last completed wait.
    pub fn wait(self: &Arc<Self>) -> Wait {
        Wait(self.clone())
    }
}

/// The future of [`Signal::wait`].
pub struct Wait(Arc<Signal>);

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = lock(&self.0.state);
        if std::mem::take(&mut state.pending) {
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

/// `future`'s output, or `None` when `deadline` comes first (a request
/// with a time limit, awaited without blocking a thread).
pub async fn within<F: Future>(future: F, deadline: impl Future<Output = ()>) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    let mut deadline = std::pin::pin!(deadline);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(output) = future.as_mut().poll(cx) {
            return Poll::Ready(Some(output));
        }
        if deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

/// A queue of `T` with a [`Signal`].
pub struct Events<T> {
    queue: Mutex<VecDeque<T>>,
    signal: Arc<Signal>,
}

impl<T> Events<T> {
    /// A queue that notifies `signal`.
    pub fn new(signal: Arc<Signal>) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            signal,
        })
    }

    /// Adds `event` and wakes the reader.
    pub fn push(&self, event: T) {
        lock(&self.queue).push_back(event);
        self.signal.notify();
    }

    /// Everything pushed since the last call.
    pub fn drain(&self) -> Vec<T> {
        lock(&self.queue).drain(..).collect()
    }

    /// The signal pushes notify.
    pub fn signal(&self) -> &Arc<Signal> {
        &self.signal
    }
}
