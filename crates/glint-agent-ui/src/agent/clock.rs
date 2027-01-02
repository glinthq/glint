//! The times a chat shows while its agent works: "Working 12s", how long a workflow has run and
//! each of its agents. They go by the second, so the chat is drawn by the second for them.

use std::time::{Duration, Instant};

use glint_ui::Clock;
use gpui_kit::Context;

use super::AgentView;

const SECOND: Duration = Duration::from_secs(1);

/// How long until the whole seconds of `elapsed` change.
fn until_next_second(elapsed: Duration) -> Duration {
    SECOND.saturating_sub(Duration::from_nanos(u64::from(elapsed.subsec_nanos())))
}

impl AgentView {
    /// While a turn or a workflow runs, has the chat drawn again once the second it shows is over.
    /// Not with the next frame of the screen: the whole chat would be drawn up to 120 times a
    /// second for a number that changes once in it.
    pub(super) fn wake_at_second(&mut self, cx: &mut Context<Self>) {
        let thread = self.session.thread();
        if !thread.is_running() && !thread.has_running_workflow() {
            self.clock.stop();
            return;
        }
        let now = Instant::now();
        // The turn's time is in front of the person; without a turn, a workflow's. The others
        // change with it.
        let elapsed = thread.elapsed(now).or_else(|| {
            thread
                .running_workflows()
                .find_map(|(_, run)| run.elapsed(now))
        });
        let left = elapsed.map_or(SECOND, until_next_second);
        Clock::wake(self, |chat| &mut chat.clock, left, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_for_the_next_whole_second() {
        for (elapsed, left) in [(0, 1000), (1, 999), (999, 1), (1000, 1000), (72_250, 750)] {
            let (elapsed, left) = (Duration::from_millis(elapsed), Duration::from_millis(left));
            assert_eq!(until_next_second(elapsed), left, "{elapsed:?}");
        }
    }
}
