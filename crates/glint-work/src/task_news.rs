//! What Work tells the person of a task while they look elsewhere.

/// What a task waits for, as its notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskNews {
    /// Its plan waits for approval.
    PlanReady,
    /// Its work waits for review.
    Review,
    /// Taking it failed: why.
    Failed(String),
    /// A template's gate failed and paused its schedule: why.
    ScheduleFailed(String),
    /// Its loop stopped by itself: why.
    LoopStopped(String),
    /// Its loop's check passed, after this many rounds; the reviewer looks next.
    LoopPassed(u32),
}
