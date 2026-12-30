//! [`DrainOnExit`]: the PTY as alacritty's I/O loop sees it, so that what a program writes
//! just before it exits reaches the screen.
//!
//! When the child exits, alacritty's loop reads the PTY once more (`drain_on_exit`) and
//! stops. That one read gives up after 64 KiB (`MAX_LOCKED_READ` in `event_loop.rs`), and a
//! Linux PTY holds more than that when the loop has fallen behind a program that floods it (a
//! build on a busy machine): the end of the output, often the lines that matter, never
//! reached the screen. A read that fails drops the bytes the loop has read but not parsed
//! yet (it waits for the emulator's lock between reads), and on Linux a read fails with `EIO`
//! once the program's side of the PTY is closed and its output has been read.
//!
//! The wrapper changes reading and writing only:
//! - once the child has exited, one read returns everything the PTY still holds, as far as
//!   the loop's buffer (1 MiB) goes, and the end of the output reads as the end, never as an
//!   error;
//! - before that, a hang-up (`EIO`) reads and writes as "not now", the way the loop already
//!   treats it after a failed read, so the bytes it holds are parsed and the child's exit,
//!   which follows, ends the terminal.

use std::io::{self, Read, Write};
use std::sync::Arc;

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite};
use polling::{Event, PollMode, Poller};

/// A PTY whose output is read to the end when its child exits.
pub(super) struct DrainOnExit<P> {
    pty: P,
    /// The child has exited: reads take everything the PTY still holds.
    exited: bool,
}

impl<P> DrainOnExit<P> {
    pub(super) fn new(pty: P) -> Self {
        Self { pty, exited: false }
    }
}

/// `EIO`, which a Linux PTY returns once the program's side is closed. The same number on
/// every Unix; on Windows 5 is another system's error (access denied), so the check is
/// Unix's only.
#[cfg(unix)]
const EIO: i32 = 5;

fn is_hang_up(err: &io::Error) -> bool {
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(EIO)
    }
    #[cfg(not(unix))]
    {
        let _ = err;
        false
    }
}

/// A hang-up becomes "would block": the loop goes on and waits for the child's exit.
fn hang_up_waits(err: io::Error) -> io::Error {
    if is_hang_up(&err) {
        io::ErrorKind::WouldBlock.into()
    } else {
        err
    }
}

impl<P: EventedReadWrite> Read for DrainOnExit<P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.exited {
            return self.pty.reader().read(buf).map_err(hang_up_waits);
        }
        let mut filled = 0;
        while filled < buf.len() {
            match self.pty.reader().read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                // Nothing is left (it would block) or nothing will come (a hang-up): the
                // child has exited, so either way its output has ended.
                Err(_) => break,
            }
        }
        Ok(filled)
    }
}

impl<P: EventedReadWrite> Write for DrainOnExit<P> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pty.writer().write(buf).map_err(hang_up_waits)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pty.writer().flush().map_err(hang_up_waits)
    }
}

impl<P: EventedReadWrite> EventedReadWrite for DrainOnExit<P> {
    type Reader = Self;
    type Writer = Self;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        // SAFETY: the sources are the wrapped PTY's; they live as long as it does, and it
        // lives as long as the wrapper.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self {
        self
    }
}

impl<P: EventedPty> EventedPty for DrainOnExit<P> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        let event = self.pty.next_child_event();
        if matches!(event, Some(ChildEvent::Exited(_))) {
            self.exited = true;
        }
        event
    }
}

impl<P: OnResize> OnResize for DrainOnExit<P> {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

// The child is a `/bin/sh` script, as in `tests/pty.rs`.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use glint_platform::num::saturate;
    use glint_platform::timing::HANG_GUARD;
    use std::collections::VecDeque;
    use std::sync::mpsc;

    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::event_loop::EventLoop;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::sync::FairMutex;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::tty;

    use super::*;

    /// A child that writes to its PTY and exits. The child and its PTY are real (so
    /// alacritty's loop registers them and learns of the exit as it does in Glint); the output
    /// comes from memory, in reads of at most 4 KiB, then `EIO`, as a Linux PTY reads once its
    /// program has gone, because no PTY of macOS holds a flood (one takes 1 KiB) or says `EIO`.
    struct Flood {
        pty: tty::Pty,
        output: VecDeque<u8>,
        /// Nothing can be read until the exit is known: a loop that fell behind the flood.
        after_the_exit: bool,
        exited: bool,
        /// Told each time a read says `EIO`.
        hang_ups: Option<mpsc::Sender<()>>,
    }

    impl Read for Flood {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.after_the_exit && !self.exited {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if self.output.is_empty() {
                if let Some(hang_ups) = &self.hang_ups {
                    hang_ups.send(()).ok();
                }
                return Err(io::Error::from_raw_os_error(EIO));
            }
            let n = buf.len().min(4096).min(self.output.len());
            for (to, from) in buf.iter_mut().zip(self.output.drain(..n)) {
                *to = from;
            }
            Ok(n)
        }
    }

    impl EventedReadWrite for Flood {
        type Reader = Self;
        type Writer = <tty::Pty as EventedReadWrite>::Writer;

        unsafe fn register(&mut self, p: &Arc<Poller>, i: Event, m: PollMode) -> io::Result<()> {
            // SAFETY: the PTY lives as long as `self`.
            unsafe { self.pty.register(p, i, m) }
        }

        fn reregister(&mut self, p: &Arc<Poller>, i: Event, m: PollMode) -> io::Result<()> {
            self.pty.reregister(p, i, m)
        }

        fn deregister(&mut self, p: &Arc<Poller>) -> io::Result<()> {
            self.pty.deregister(p)
        }

        fn reader(&mut self) -> &mut Self {
            self
        }

        fn writer(&mut self) -> &mut Self::Writer {
            self.pty.writer()
        }
    }

    impl EventedPty for Flood {
        fn next_child_event(&mut self) -> Option<ChildEvent> {
            let event = self.pty.next_child_event();
            self.exited |= matches!(event, Some(ChildEvent::Exited(_)));
            event
        }
    }

    impl OnResize for Flood {
        fn on_resize(&mut self, size: WindowSize) {
            self.pty.on_resize(size);
        }
    }

    fn window() -> WindowSize {
        WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 16,
        }
    }

    /// A PTY whose child exits at once, with `lines` lines and then `done` waiting in it.
    fn flood(lines: usize, after_the_exit: bool, hang_ups: Option<mpsc::Sender<()>>) -> Flood {
        let options = tty::Options {
            shell: Some(tty::Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), "exit 0".into()],
            )),
            ..tty::Options::default()
        };
        let pty = glint_platform::process::start_alone(|| tty::new(&options, window(), 0))
            .expect("a PTY");
        let mut text = String::new();
        for line in 1..=lines {
            text.push_str(&format!("{line}\r\n"));
        }
        text.push_str("done");
        Flood {
            pty,
            output: text.into_bytes().into(),
            after_the_exit,
            exited: false,
            hang_ups,
        }
    }

    /// The emulator's bottom line once alacritty's loop has run until the child's exit. With
    /// `hang_up`, the test holds the emulator's lock, as the UI thread does while it copies
    /// the screen, until the loop has read `EIO`.
    fn last_line<P>(pty: P, hang_up: Option<mpsc::Receiver<()>>) -> String
    where
        P: EventedPty + OnResize + Send + 'static,
    {
        let size = TermSize::new(80, 24);
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &size,
            VoidListener,
        )));
        let event_loop =
            EventLoop::new(Arc::clone(&term), VoidListener, pty, true, false).expect("a loop");
        let held = hang_up.is_some().then(|| term.lock());
        let io = event_loop.spawn();
        if let Some(hang_up) = hang_up {
            hang_up
                .recv_timeout(HANG_GUARD)
                .expect("the loop read the hang-up");
        }
        drop(held);
        // The loop ends by itself once it has seen the exit.
        if io.join().is_err() {
            log::warn!("a background thread panicked");
        }
        let term = term.lock();
        let grid = term.grid();
        let bottom = Line(saturate::<i32>(grid.screen_lines()) - 1);
        (0..grid.columns())
            .map(|col| grid[bottom][Column(col)].c)
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn everything_written_before_the_exit_reaches_the_screen() {
        // 100,000 lines: 690 KB, far past the 64 KiB that alacritty's last read takes.
        let flood = flood(100_000, true, None);
        assert_eq!(last_line(DrainOnExit::new(flood), None), "done");
    }

    /// The CI failure of `heavy_output_is_parsed_and_bounded`: only the last line was lost.
    /// alacritty's loop reads, finds the emulator locked by the UI thread, reads again to wait,
    /// gets `EIO` because the program has gone, and drops what it had read.
    #[test]
    fn bytes_read_before_a_hang_up_reach_the_screen() {
        let (hang_ups, hang_up) = mpsc::channel();
        let flood = flood(30, false, Some(hang_ups));
        assert_eq!(last_line(DrainOnExit::new(flood), Some(hang_up)), "done");
    }

    #[test]
    fn a_hang_up_is_not_an_error_while_the_child_runs() {
        let err = hang_up_waits(io::Error::from_raw_os_error(EIO));
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        let other = hang_up_waits(io::Error::from(io::ErrorKind::BrokenPipe));
        assert_eq!(other.kind(), io::ErrorKind::BrokenPipe);
    }
}
