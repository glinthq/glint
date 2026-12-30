//! A tiny cross-thread wake-up primitive.
//!
//! The PTY reader thread calls [`Signal::notify`] after it parsed new output; the UI awaits
//! [`Signal::wait`] on its own executor. Notifications coalesce: many `notify` calls before
//! the waiter runs produce a single wake-up. No async runtime is required.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

#[derive(Default)]
struct State {
    pending: bool,
    waker: Option<Waker>,
}

/// Coalescing wake-up flag shared between the emulator thread and the UI.
#[derive(Default)]
pub struct Signal {
    state: Mutex<State>,
}

impl std::fmt::Debug for Signal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signal")
            .field("pending", &self.lock().pending)
            .finish()
    }
}

impl Signal {
    /// A new, not yet signalled flag.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the signal as pending and wakes the waiting task, if any.
    pub fn notify(&self) {
        let waker = {
            let mut state = self.lock();
            state.pending = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Resolves once the signal has been notified since the last completed wait.
    pub fn wait(self: &Arc<Self>) -> Wait {
        Wait {
            signal: Arc::clone(self),
        }
    }
}

/// Future returned by [`Signal::wait`].
#[must_use = "futures do nothing unless awaited"]
pub struct Wait {
    signal: Arc<Signal>,
}

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.signal.lock();
        if state.pending {
            state.pending = false;
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    struct CountingWaker(AtomicUsize);

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn wait_resolves_after_notify_and_coalesces() {
        let signal = Signal::new();
        let counter = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(counter.clone());
        let mut cx = Context::from_waker(&waker);

        let mut wait = signal.wait();
        assert!(Pin::new(&mut wait).poll(&mut cx).is_pending());

        signal.notify();
        signal.notify();
        assert_eq!(
            counter.0.load(Ordering::SeqCst),
            1,
            "only the parked waker is woken"
        );
        assert!(Pin::new(&mut wait).poll(&mut cx).is_ready());

        // Both notifications were coalesced into the single wake-up above.
        let mut again = signal.wait();
        assert!(Pin::new(&mut again).poll(&mut cx).is_pending());
    }
}
