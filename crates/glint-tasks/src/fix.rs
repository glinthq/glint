//! A step of a task that failed, and what the fixer agent is told about it.
//!
//! A step is something Glint itself runs for a task: a clone on another machine, the
//! worktree, the setup there, the agent's start, a schedule's gate, a push, the git side of a
//! merge, a move to another machine. When one fails, Glint keeps a [`Failure`] in the task's
//! `run.failed` and can open a chat (the fixer) on the same machine with what is written
//! here, so an agent fixes the machine rather than the person.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The most lines of a failed command's output a [`Failure`] keeps: its last ones.
pub const OUTPUT_LINES: usize = 200;

/// The lines of the output the Next step panel shows before the rest.
pub const SHOWN_LINES: usize = 10;

/// The rounds a fixer gets for one failure when `glint.work.fixerRounds` is not set.
pub const DEFAULT_ROUNDS: u32 = 2;

/// Which step failed. Its id is stable: it is written in `task.json` and in the activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The clone or fetch of the project on another machine.
    Clone,
    /// Making the task's worktree.
    Worktree,
    /// Writing the task's files into its worktree.
    TaskFiles,
    /// The worktree's setup commands on another machine.
    Setup,
    /// The agent did not start.
    AgentStart,
    /// A schedule's gate script.
    Gate,
    /// Pushing the branch or opening its pull request.
    Push,
    /// The git side of a merge (not a conflict: that is the builder's).
    Merge,
    /// Moving the task to another machine.
    Move,
    /// Written by an earlier version, as a sentence: which step is not known.
    Unknown,
}

impl Step {
    /// Every step, in the order a task meets them.
    pub const ALL: [Step; 10] = [
        Step::Clone,
        Step::Worktree,
        Step::TaskFiles,
        Step::Setup,
        Step::AgentStart,
        Step::Gate,
        Step::Push,
        Step::Merge,
        Step::Move,
        Step::Unknown,
    ];

    /// Its id: `clone`, `task-files`, `agent-start`.
    pub fn id(self) -> &'static str {
        match self {
            Step::Clone => "clone",
            Step::Worktree => "worktree",
            Step::TaskFiles => "task-files",
            Step::Setup => "setup",
            Step::AgentStart => "agent-start",
            Step::Gate => "gate",
            Step::Push => "push",
            Step::Merge => "merge",
            Step::Move => "move",
            Step::Unknown => "unknown",
        }
    }

    /// The step with this id.
    pub fn parse(id: &str) -> Option<Step> {
        Step::ALL.into_iter().find(|step| step.id() == id)
    }

    /// Whether Retry runs it again by taking the task again (Start Task), rather than by
    /// moving, merging or running a schedule.
    pub fn is_taking(self) -> bool {
        matches!(
            self,
            Step::Clone
                | Step::Worktree
                | Step::TaskFiles
                | Step::Setup
                | Step::AgentStart
                | Step::Unknown
        )
    }
}

/// A step that failed: what ran, where, and what it said.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Which step.
    pub step: Step,
    /// The machine's id in `glint.machines`, or `local`.
    pub machine: String,
    /// The machine's name as the person reads it ("Home PC"; "this Mac").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine_name: String,
    /// Where the command ran, as that machine writes paths. For a step that was about to make
    /// this folder, the nearest one above it that exists: the fixer's chat runs there.
    pub folder: String,
    /// The command, as it would be typed there.
    pub command: String,
    /// Its output, stdout and stderr as they came, cut to the last [`OUTPUT_LINES`] lines.
    pub output: String,
    /// Its exit code, when it ran and ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// When it failed (RFC 3339).
    pub at: String,
    /// The fixer rounds spent on this failure.
    #[serde(default)]
    pub rounds: u32,
}

impl Failure {
    /// A failure of `step` now, with `output` cut to its last lines.
    pub fn new(
        step: Step,
        machine: impl Into<String>,
        folder: impl Into<String>,
        command: impl Into<String>,
        output: &str,
        exit: Option<i32>,
    ) -> Failure {
        Failure {
            step,
            machine: machine.into(),
            machine_name: String::new(),
            folder: folder.into(),
            command: command.into(),
            output: last_lines(output, OUTPUT_LINES),
            exit,
            at: chrono::Utc::now().to_rfc3339(),
            rounds: 0,
        }
    }

    /// The same failure with the machine's name as the person reads it.
    pub fn named(mut self, name: impl Into<String>) -> Failure {
        self.machine_name = name.into();
        self
    }

    /// The machine's name to show: its name, else its id.
    pub fn machine_shown(&self) -> &str {
        if self.machine_name.is_empty() && (self.machine == "local" || self.machine.is_empty()) {
            return glint_platform::Platform::native().this_computer();
        }
        if self.machine_name.is_empty() {
            &self.machine
        } else {
            &self.machine_name
        }
    }

    /// The line of the output that says what went wrong: the first that names an error
    /// ("fatal:", "error", "failed", "denied", "not found"), else the last that is not empty
    /// (programs print what they did before why they stopped), or the command when it said
    /// nothing.
    pub fn first_line(&self) -> &str {
        let lines = || self.output.lines().map(str::trim).filter(|l| !l.is_empty());
        let says_why = |line: &&str| {
            let lower = line.to_lowercase();
            [
                "fatal",
                "error",
                "failed",
                "denied",
                "not found",
                "cannot",
                "could not",
            ]
            .iter()
            .any(|word| lower.contains(word))
        };
        lines()
            .find(says_why)
            .or_else(|| lines().next_back())
            .unwrap_or(self.command.as_str())
    }

    /// "clone on Home PC", the words of a chip.
    pub fn where_(&self) -> String {
        format!("{} on {}", self.step.id(), self.machine_shown())
    }

    /// The card's line: "clone on Home PC: Host key verification failed." A failure an earlier
    /// version wrote is its own sentence.
    pub fn summary(&self) -> String {
        if self.step == Step::Unknown {
            return self.first_line().to_owned();
        }
        format!("{}: {}", self.where_(), self.first_line())
    }

    /// The last [`SHOWN_LINES`] lines of the output, and how many came before them.
    pub fn shown_output(&self) -> (usize, String) {
        let lines: Vec<&str> = self.output.lines().collect();
        let start = lines.len().saturating_sub(SHOWN_LINES);
        (start, lines[start..].join("\n"))
    }

    /// As `task.json` keeps it in `run.failed`.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!(self.summary()))
    }

    /// `run.failed` as read: a record, or a sentence an earlier version wrote (a failure of an
    /// unknown step with the sentence as its output). `None` when nothing failed.
    pub fn from_value(value: &Value) -> Option<Failure> {
        match value {
            Value::String(why) => Some(Failure {
                step: Step::Unknown,
                machine: "local".into(),
                machine_name: String::new(),
                folder: String::new(),
                command: String::new(),
                output: why.clone(),
                exit: None,
                at: String::new(),
                rounds: 0,
            }),
            Value::Object(_) => serde_json::from_value(value.clone()).ok(),
            _ => None,
        }
    }
}

/// `text` cut to its last `n` lines.
pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// `path` when it is a folder, else the nearest folder above it that exists: where a fixer
/// can run when the step was about to make the folder. `None` when none does.
pub fn nearest_folder(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.is_dir())
}

/// `glint.work.fixer`: whether a failure opens the fixer by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// It opens at once.
    #[default]
    Auto,
    /// Fix… on the card opens it.
    Ask,
    /// No fixer: the failure only says why.
    Off,
}

/// What the fixer chat is told: the failure, where it ran, the task, and its rules.
pub struct Brief<'a> {
    /// The failure.
    pub failure: &'a Failure,
    /// The machine's platform and shell, as the person would say them ("Windows, PowerShell").
    pub system: &'a str,
    /// The task's number.
    pub number: u32,
    /// The task's title.
    pub title: &'a str,
    /// The project's lessons file, relative to the project (`glint.work.lessons`); empty: none.
    pub lessons: &'a str,
    /// Whether `Glint task retry` reaches the task (a task in `task.json`).
    pub can_retry: bool,
}

/// The fixer's first message.
pub fn prompt(brief: &Brief<'_>) -> String {
    let f = brief.failure;
    let mut out = format!(
        "Glint could not do a step of task {} \"{}\". Fix what is wrong on this machine so the \
         step works, then let Glint run it again.\n\n",
        crate::format_number(brief.number),
        brief.title
    );
    out.push_str(&format!("Step: {}\n", f.step.id()));
    out.push_str(&format!(
        "Machine: {} ({})\n",
        f.machine_shown(),
        brief.system
    ));
    if !f.folder.is_empty() {
        out.push_str(&format!("Folder: {}\n", f.folder));
    }
    if !f.command.is_empty() {
        out.push_str(&format!("Command: {}\n", f.command));
    }
    if let Some(code) = f.exit {
        out.push_str(&format!("Exit code: {code}\n"));
    }
    out.push_str("Output:\n```\n");
    out.push_str(&f.output);
    out.push_str("\n```\n\nRules:\n");
    out.push_str(
        "- Fix the environment (keys, known hosts, sign-ins, programs, folders, settings), \
         not the task's code.\n",
    );
    out.push_str(
        "- Check the fix by running the command again, or a harmless form of it (for a clone, \
         `git ls-remote` on the same URL).\n",
    );
    out.push_str(
        "- Never change the task's stage, never push, and never edit the task's own files.\n",
    );
    out.push_str(
        "- When something needs the person (a key to add on GitHub, a sign-in in a browser), \
         say exactly what and stop.\n",
    );
    if !brief.lessons.trim().is_empty() {
        out.push_str(&format!(
            "- When it works, add one line to {} saying what was wrong and what fixed it.\n",
            brief.lessons.trim()
        ));
    }
    if brief.can_retry {
        out.push_str(
            "- When it works, run `\"$GLINT\" task retry`: Glint then runs the step again.\n",
        );
    } else {
        out.push_str("- When it works, say so: the person presses Retry.\n");
    }
    out
}

/// The message a fixer gets when the step failed again after its retry.
pub fn again(failure: &Failure, round: u32, rounds: u32) -> String {
    format!(
        "The step failed again (round {round} of {rounds}).\nCommand: {}\nOutput:\n```\n{}\n```",
        failure.command, failure.output
    )
}
