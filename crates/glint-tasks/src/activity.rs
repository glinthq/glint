//! What happened to each task, with its time, on this machine.
//!
//! Nothing in `task.md` says when a role started or when the reviewer sent a task back, and a
//! commit's time says when the agent committed, not when Glint saw it. So Glint watches its
//! tasks and writes down each change it sees as an [`Event`]: a stage reached, a role's new
//! chat, a plan ready, a round sent back, a review passed, a start that failed, a stop.
//!
//! The events are kept beside the machine's links ([`crate::Links`]), in
//! `<data dir>/work/<key>.activity.json`, for the same reason: they are this machine's. With
//! each task the file also keeps the [`Seen`] state the events were taken from, so a task
//! seen for the first time gives no events (it did not just change), and two windows of one
//! repository that see the same change write it once: each reads the file again first.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Role, Stage};

/// How many events a task keeps: the oldest go first.
pub const KEPT: usize = 60;

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Kind {
    /// The task reached `stage` (its `stage:` key changed to it).
    Stage {
        /// The stage, as `task.md` writes it.
        stage: String,
    },
    /// A new chat of `role` started, with `agent` (its id in Glint).
    Started {
        /// `planner`, `builder` or `reviewer`.
        role: String,
        /// The agent's id: `claude`.
        agent: String,
    },
    /// The plan was set ready for the owner (`ready: true`).
    PlanReady,
    /// The reviewer sent the task back to its builder: round `round`.
    SentBack {
        /// The round, from 1.
        round: u32,
    },
    /// The reviewer found nothing open (`reviewed: true`).
    Reviewed,
    /// Starting it failed, and why.
    Failed {
        /// What failed, as the runner said it.
        why: String,
    },
    /// Stop Task stopped it.
    Stopped,
    /// A fixer (or the person, through `Glint task retry`) asked for the failed step again.
    Retry,
    /// Glint ran the failed step again.
    Retried,
    /// The task began to work in rounds until its check passes.
    LoopStarted,
    /// Its loop stopped, and why. The person's own Stop is [`Kind::Stopped`].
    LoopStopped {
        /// Why.
        why: crate::rounds::Why,
    },
    /// The loop's check passed.
    LoopPassed {
        /// After how many rounds.
        rounds: u32,
    },
    /// On another machine an agent moved the task on, after the owner had moved it here: the
    /// owner's stage stays.
    Late {
        /// The machine's name.
        machine: String,
        /// What the agent asked for: a stage as the task writes it, `ready` or `reviewed`.
        set: String,
        /// When, in seconds since the Unix epoch.
        when: u64,
        /// The stage the task had here.
        stage: String,
    },
    /// An agent on another machine marked a step that is no longer in the task.
    StepGone {
        /// The machine's name.
        machine: String,
        /// The step's text.
        step: String,
    },
    /// A command from another machine that could not be read or that the task refused.
    Skipped {
        /// The machine's name.
        machine: String,
        /// Its number in the journal there.
        entry: u64,
        /// Why.
        why: String,
    },
    /// A document changed on both machines in the same lines: this machine's stays, the other one
    /// is beside it.
    KeptBoth {
        /// The machine's name.
        machine: String,
        /// The document.
        file: String,
        /// Where the other machine's version is, in the task's folder.
        beside: String,
    },
    /// The task's branch on another machine began at `base`, which lacks commits this machine has.
    StartedFrom {
        /// `origin/main`.
        base: String,
        /// How many commits are only here.
        commits: u32,
    },
    /// A task edit with its details retained in the original JSON event.
    #[serde(other)]
    Updated,
}

/// One thing that happened to a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// The task's number.
    pub task: u32,
    /// Who requested the edit, if the task recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// When Glint saw it, in seconds since the Unix epoch.
    pub at: u64,
    /// What happened.
    #[serde(flatten)]
    pub kind: Kind,
}

impl Event {
    /// When it happened.
    pub fn time(&self) -> SystemTime {
        UNIX_EPOCH + std::time::Duration::from_secs(self.at)
    }
}

/// What Glint knows about a task at one moment: the state events are taken from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Its stage, as `task.md` writes it.
    pub stage: String,
    /// `ready: true`.
    #[serde(default)]
    pub ready: bool,
    /// `reviewed: true`.
    #[serde(default)]
    pub reviewed: bool,
    /// The latest chat of the planner, the builder and the reviewer, as `agent/session`.
    #[serde(default)]
    pub chats: [Option<String>; 3],
    /// Review rounds that sent it back.
    #[serde(default)]
    pub sent_back: u32,
    /// Why starting it failed, while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// Stop Task stopped it.
    #[serde(default)]
    pub stopped: bool,
}

impl Seen {
    /// The state of a task in `stage`.
    pub fn new(stage: Stage) -> Seen {
        Seen {
            stage: stage.as_str().to_owned(),
            ..Seen::default()
        }
    }

    /// Records `agent`'s chat `session` as `role`'s latest.
    pub fn set_chat(&mut self, role: Role, agent: &str, session: &str) {
        self.chats[index(role)] = Some(format!("{agent}/{session}"));
    }
}

fn index(role: Role) -> usize {
    match role {
        Role::Plan => 0,
        Role::Build => 1,
        Role::Review => 2,
    }
}

/// What happened between `before` and `now`, in the order a task goes: its stage first, then
/// a new chat, then what the roles did.
pub fn changes(before: &Seen, now: &Seen) -> Vec<Kind> {
    let mut kinds = Vec::new();
    if now.stage != before.stage {
        kinds.push(Kind::Stage {
            stage: now.stage.clone(),
        });
    }
    for role in Role::ALL {
        let i = index(role);
        if let Some(chat) = &now.chats[i]
            && before.chats[i].as_ref() != Some(chat)
        {
            let agent = chat.split('/').next().unwrap_or(chat).to_owned();
            kinds.push(Kind::Started {
                role: role.key().to_owned(),
                agent,
            });
        }
    }
    if now.ready && !before.ready {
        kinds.push(Kind::PlanReady);
    }
    if now.sent_back > before.sent_back {
        kinds.push(Kind::SentBack {
            round: now.sent_back,
        });
    }
    if now.reviewed && !before.reviewed {
        kinds.push(Kind::Reviewed);
    }
    if let Some(why) = &now.failed
        && before.failed.as_ref() != Some(why)
    {
        kinds.push(Kind::Failed { why: why.clone() });
    }
    if now.stopped && !before.stopped {
        kinds.push(Kind::Stopped);
    }
    kinds
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    seen: Vec<(u32, Seen)>,
    #[serde(default)]
    events: Vec<Event>,
}

/// The events of one repository's tasks on this machine.
#[derive(Debug)]
pub struct Activity {
    path: PathBuf,
    seen: Vec<(u32, Seen)>,
    events: Vec<Event>,
}

impl Activity {
    /// The events kept beside the links file `links` ([`crate::Links::path`]).
    pub fn beside(links: &Path) -> Activity {
        Activity::at(links.with_extension("activity.json"))
    }

    /// The events kept in the file `path`. A file that cannot be read holds none, and is
    /// written again at the next change.
    pub fn at(path: PathBuf) -> Activity {
        let stored = read(&path);
        Activity {
            path,
            seen: stored.seen,
            events: stored.events,
        }
    }

    /// The file the events are kept in.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The events of `task`, oldest first.
    pub fn of(&self, task: u32) -> Vec<Event> {
        self.events
            .iter()
            .filter(|e| e.task == task)
            .cloned()
            .collect()
    }

    /// Takes in what each task of the repository is now (`tasks`, every task the window
    /// reads), at `at` (seconds since the Unix epoch): the file is read again, each change
    /// since a task was last seen becomes an event, and the file is written when anything
    /// changed. A task seen for the first time gives no events. A task no longer in `tasks`
    /// is forgotten with its events, so a later task given its number starts afresh. Whether
    /// anything was written.
    ///
    /// A failure is known only to the window whose runner had it: a `failed` of `None` keeps
    /// the one last seen, or a window without the runner would clear it and the runner's
    /// window would write it again.
    pub fn observe(&mut self, tasks: &[(u32, Seen)], at: u64) -> std::io::Result<bool> {
        // Two windows of a repository see a change at once: each reads, changes and writes
        // the file alone, or one would write over what the other just added.
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _alone = WRITING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stored = read(&self.path);
        self.seen = stored.seen;
        self.events = stored.events;
        let mut changed = false;
        if !tasks.is_empty() {
            let gone = |n: &u32| !tasks.iter().any(|(t, _)| t == n);
            let before = (self.seen.len(), self.events.len());
            self.seen.retain(|(n, _)| !gone(n));
            self.events.retain(|e| !gone(&e.task));
            changed = before != (self.seen.len(), self.events.len());
        }
        for (task, now) in tasks {
            match self.seen.iter_mut().find(|(n, _)| n == task) {
                Some((_, before)) => {
                    let mut now = now.clone();
                    if now.failed.is_none() {
                        now.failed.clone_from(&before.failed);
                    }
                    if *before == now {
                        continue;
                    }
                    for kind in changes(before, &now) {
                        self.events.push(Event {
                            actor: None,
                            task: *task,
                            at,
                            kind,
                        });
                    }
                    *before = now;
                }
                None => self.seen.push((*task, now.clone())),
            }
            changed = true;
        }
        if !changed {
            return Ok(false);
        }
        self.trim();
        self.save()?;
        Ok(true)
    }

    /// Keeps the newest [`KEPT`] events of each task.
    fn trim(&mut self) {
        let mut counts: Vec<(u32, usize)> = Vec::new();
        for event in self.events.iter().rev() {
            match counts.iter_mut().find(|(n, _)| *n == event.task) {
                Some((_, count)) => *count += 1,
                None => counts.push((event.task, 1)),
            }
        }
        for (task, count) in counts {
            if count > KEPT {
                let mut drop = count - KEPT;
                self.events.retain(|e| {
                    if e.task == task && drop > 0 {
                        drop -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
        }
    }

    fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string(&StoredRef {
            seen: &self.seen,
            events: &self.events,
        })
        .map_err(std::io::Error::other)?;
        // A name of this process's own: another Glint writing the same file at once must
        // not move this one's half-written file into place.
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(format!(".{}.tmp", std::process::id()));
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &self.path)
    }
}

#[derive(Serialize)]
struct StoredRef<'a> {
    seen: &'a [(u32, Seen)],
    events: &'a [Event],
}

/// What the file at `path` holds; a missing or unreadable file holds nothing.
fn read(path: &Path) -> Stored {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Seconds since the Unix epoch, now.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-tasks-activity-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// Two windows of a repository look at a task one after the other: what changed between two
    /// looks is one event, written by the window that saw it first. The first look at a task is
    /// no change, and only the runner's window knows of a failure.
    #[test]
    fn changes_become_events_once() {
        let path = temp("changes").join("a.activity.json");
        let mut windows = [Activity::at(path.clone()), Activity::at(path.clone())];
        let plan = Seen::new(Stage::Plan);
        let ready = Seen {
            ready: true,
            ..plan.clone()
        };
        let mut build = Seen::new(Stage::InProgress);
        build.set_chat(Role::Build, "codex", "s1");
        let mut review = build.clone();
        review.stage = "review".into();
        review.set_chat(Role::Review, "claude", "r1");
        review.sent_back = 1;
        let failed = Seen {
            failed: Some("no worktree".into()),
            ..review.clone()
        };
        let stopped = Seen {
            reviewed: true,
            stopped: true,
            ..review.clone()
        };
        for (window, at, now, written) in [
            (0, 10, &plan, true),
            (1, 11, &plan, false),
            (1, 12, &ready, true),
            (0, 20, &build, true),
            (1, 21, &build, false),
            (1, 30, &review, true),
            (0, 40, &failed, true),
            (1, 41, &review, false),
            (0, 42, &failed, false),
            (1, 50, &stopped, true),
        ] {
            let wrote = windows[window].observe(&[(1, now.clone())], at);
            assert_eq!(wrote.expect("write"), written, "at {at}");
        }

        let stage = |stage: &str| Kind::Stage {
            stage: stage.into(),
        };
        let started = |role: &str, agent: &str| Kind::Started {
            role: role.into(),
            agent: agent.into(),
        };
        let events = Activity::at(path).of(1);
        let events: Vec<(u64, Kind)> = events.into_iter().map(|e| (e.at, e.kind)).collect();
        assert_eq!(
            events,
            [
                (12, Kind::PlanReady),
                (20, stage("in-progress")),
                (20, started("builder", "codex")),
                (30, stage("review")),
                (30, started("reviewer", "claude")),
                (30, Kind::SentBack { round: 1 }),
                (
                    40,
                    Kind::Failed {
                        why: "no worktree".into()
                    }
                ),
                (50, Kind::Reviewed),
                (50, Kind::Stopped),
            ]
        );
    }

    #[test]
    fn a_gone_task_is_forgotten() {
        let dir = temp("gone");
        let mut activity = Activity::at(dir.join("a.activity.json"));
        activity
            .observe(
                &[(1, Seen::new(Stage::Plan)), (2, Seen::new(Stage::Plan))],
                1,
            )
            .expect("write");
        activity
            .observe(
                &[(1, Seen::new(Stage::Plan)), (2, Seen::new(Stage::Review))],
                2,
            )
            .expect("write");
        assert_eq!(activity.of(2).len(), 1);
        // Task 2 is deleted; a new task 2 later is seen for the first time.
        activity
            .observe(&[(1, Seen::new(Stage::Plan))], 3)
            .expect("write");
        activity
            .observe(
                &[(1, Seen::new(Stage::Plan)), (2, Seen::new(Stage::Inbox))],
                4,
            )
            .expect("write");
        assert!(activity.of(2).is_empty());
    }

    #[test]
    fn only_the_newest_are_kept() {
        let dir = temp("kept");
        let mut activity = Activity::at(dir.join("a.activity.json"));
        let mut seen = Seen::new(Stage::InProgress);
        activity.observe(&[(3, seen.clone())], 0).expect("write");
        for round in 1..=(u32::try_from(KEPT).expect("a small number") + 5) {
            seen.sent_back = round;
            activity
                .observe(&[(3, seen.clone())], u64::from(round))
                .expect("write");
        }
        let events = activity.of(3);
        assert_eq!(events.len(), KEPT);
        assert_eq!(events[0].kind, Kind::SentBack { round: 6 });
    }
}
