//! Claude Code's Workflow runs: a script that fans work out to many agents and goes on after the
//! turn that started it. What Claude Code says of a run while it goes, what a transcript keeps of
//! its end, and what the script says of itself.
//!
//! No I/O and no clock: [`crate::thread::Thread`] keeps a run beside the `Workflow` call that
//! started it, and [`crate::tools::describe`] words it.

use std::path::Path;
use std::time::{Duration, Instant};

use glint_platform::num::saturate;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The name of the tool whose calls start workflows.
pub const WORKFLOW_TOOL: &str = "Workflow";

/// How a run stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowState {
    /// Its agents work, or are about to.
    #[default]
    Running,
    /// It ended by itself.
    Done,
    /// Its script or Claude Code gave up; the run's summary says why.
    Failed,
    /// Stopped by the person, or its Claude Code ended.
    Stopped,
}

impl WorkflowState {
    /// The state a notification's status names: `task_notification` says `stopped`, a
    /// transcript says `killed` for the same.
    pub fn from_status(status: &str) -> Self {
        match status {
            "completed" => Self::Done,
            "failed" => Self::Failed,
            _ => Self::Stopped,
        }
    }
}

/// How one agent of a run stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowAgentState {
    /// Waits for a free place: Claude Code runs only so many at once.
    Waiting,
    Running,
    Done,
    Failed,
    /// It ran when the run was stopped, or failed, and went with it.
    Stopped,
}

/// One agent of a run, as the last progress message told it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkflowAgent {
    /// The script's name for it, or the start of its prompt.
    pub label: String,
    /// The [`WorkflowPhase::index`] of its phase; `None`: outside any phase.
    pub phase: Option<u64>,
    /// The model's id, as Claude Code resolved it.
    pub model: Option<String>,
    pub state: WorkflowAgentState,
    /// When it started, in milliseconds since 1970 on the machine it runs on.
    pub started_at: Option<u64>,
    /// How long it took, once it ended.
    pub duration: Option<Duration>,
    /// The start of what it answered.
    pub result: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// A phase of a run: the script names them as it goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPhase {
    pub index: u64,
    pub title: String,
}

/// The phases and agents of a run: each progress message carries the whole list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowProgress {
    pub phases: Vec<WorkflowPhase>,
    pub agents: Vec<WorkflowAgent>,
    /// How many agents Claude Code left out of a long list.
    pub omitted: usize,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

impl WorkflowProgress {
    /// Reads a task message's `workflow_progress`; `None` when it carries none (the list
    /// known before stays). Items of a kind this version does not know are passed over.
    pub fn read(message: &Value) -> Option<Self> {
        let items = message.get("workflow_progress")?.as_array()?;
        let mut progress = Self {
            omitted: message
                .get("workflow_progress_omitted")
                .and_then(Value::as_u64)
                .map_or(0, saturate),
            ..Self::default()
        };
        for item in items {
            let index = item.get("index").and_then(Value::as_u64);
            match item.get("type").and_then(Value::as_str) {
                Some("workflow_phase") => progress.phases.push(WorkflowPhase {
                    index: index.unwrap_or_default(),
                    title: text(item, "title").unwrap_or_default(),
                }),
                Some("workflow_agent") => {
                    let started_at = item.get("startedAt").and_then(Value::as_u64);
                    progress.agents.push(WorkflowAgent {
                        label: text(item, "label").unwrap_or_else(|| "agent".into()),
                        phase: item.get("phaseIndex").and_then(Value::as_u64),
                        model: text(item, "model"),
                        state: match item.get("state").and_then(Value::as_str) {
                            Some("done") => WorkflowAgentState::Done,
                            Some("error") => WorkflowAgentState::Failed,
                            // One that waits for a place was queued, not started.
                            _ if started_at.is_none() => WorkflowAgentState::Waiting,
                            _ => WorkflowAgentState::Running,
                        },
                        started_at,
                        duration: item
                            .get("durationMs")
                            .and_then(Value::as_u64)
                            .map(Duration::from_millis),
                        result: text(item, "resultPreview"),
                        error: text(item, "error"),
                    });
                }
                _ => {}
            }
        }
        Some(progress)
    }
}

/// `system`/`task_started` of a workflow: a run began.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkflowStarted {
    pub task_id: String,
    /// The `Workflow` call that started it.
    pub tool_use_id: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

/// The end of a background task, from `system`/`task_notification` or from the
/// `<task-notification>` a transcript keeps. Other tasks than workflows end so too: the call
/// it names tells them apart.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskEnded {
    /// The task, as [`crate::protocol::Incoming::AgentStarted`] or a workflow's start named it;
    /// empty from a transcript.
    pub task_id: String,
    pub tool_use_id: String,
    pub state: WorkflowState,
    /// One sentence; for a run that failed, with the error.
    pub summary: Option<String>,
    /// What the script returned: only a transcript has it.
    pub result: Option<String>,
    pub duration: Option<Duration>,
    pub progress: Option<WorkflowProgress>,
    /// Whether Claude Code goes on by itself with what the task brought: not after a stop.
    pub goes_on: bool,
}

/// What is between `<tag>` and its closing tag in `text`, the outermost pair: a workflow's
/// result may itself hold such tags.
fn tagged<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + text[start..].rfind(&format!("</{tag}>"))?;
    let inner = text[start..end].trim();
    (!inner.is_empty()).then_some(inner)
}

/// Claude Code writes `<` and `>` in a notification's words as entities.
fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

impl TaskEnded {
    /// Reads the `<task-notification>` a transcript keeps. `None` for any other text, and for
    /// one that names no call.
    pub fn from_transcript(text: &str) -> Option<Self> {
        let text = text.trim_start();
        if !text.starts_with("<task-notification>") {
            return None;
        }
        // The result can hold anything, the notification's own tags too: the fields are read
        // from what stands before it and after it.
        let (head, tail) = match (text.find("<result>"), text.rfind("</result>")) {
            (Some(start), Some(end)) if start < end => (&text[..start], &text[end..]),
            _ => (text, text),
        };
        let state = WorkflowState::from_status(tagged(head, "status")?);
        Some(Self {
            task_id: tagged(head, "task-id").unwrap_or_default().to_string(),
            tool_use_id: tagged(head, "tool-use-id")?.to_string(),
            state,
            summary: tagged(head, "summary").map(unescaped),
            result: tagged(text, "result").map(unescaped),
            duration: tagged(tail, "duration_ms")
                .and_then(|ms| ms.parse().ok())
                .map(Duration::from_millis),
            progress: None,
            goes_on: false,
        })
    }
}

/// One run, kept beside the `Workflow` call that started it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    /// What a stop names; empty for a run read from a transcript that does not say.
    pub task_id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub state: WorkflowState,
    /// The person asked to stop it, and Claude Code has not said yet that it did.
    pub stopping: bool,
    pub progress: WorkflowProgress,
    /// Claude Code's sentence about the end; for a run that failed, with the error.
    pub summary: Option<String>,
    /// What the script returned, when a transcript kept it.
    pub result: Option<String>,
    /// How long it ran, once it ended and that is known.
    pub duration: Option<Duration>,
    /// When it started, for the time it has run so far.
    #[serde(with = "crate::saved::moment")]
    pub(crate) started: Option<Instant>,
}

/// The agents of one phase, as the block lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseView<'a> {
    /// `None`: the agents outside any phase, which come last.
    pub phase: Option<&'a WorkflowPhase>,
    pub agents: Vec<&'a WorkflowAgent>,
}

impl PhaseView<'_> {
    /// How many of its agents ended, one way or the other.
    pub fn ended(&self) -> usize {
        ended(self.agents.iter().copied())
    }

    /// How the phase stands: failed as soon as one agent did, running while one runs, stopped
    /// when one was, done once all are, else waiting.
    pub fn state(&self) -> WorkflowAgentState {
        let any = |state| self.agents.iter().any(|agent| agent.state == state);
        if any(WorkflowAgentState::Failed) {
            WorkflowAgentState::Failed
        } else if any(WorkflowAgentState::Running) {
            WorkflowAgentState::Running
        } else if any(WorkflowAgentState::Stopped) {
            WorkflowAgentState::Stopped
        } else if !self.agents.is_empty() && self.ended() == self.agents.len() {
            WorkflowAgentState::Done
        } else {
            WorkflowAgentState::Waiting
        }
    }
}

fn ended<'a>(agents: impl Iterator<Item = &'a WorkflowAgent>) -> usize {
    agents
        .filter(|agent| {
            matches!(
                agent.state,
                WorkflowAgentState::Done | WorkflowAgentState::Failed
            )
        })
        .count()
}

impl WorkflowRun {
    pub fn is_running(&self) -> bool {
        self.state == WorkflowState::Running
    }

    /// How many agents ended, and how many there are. Those Claude Code left out of its list
    /// count among all; it does not say how they stand.
    pub fn agents(&self) -> (usize, usize) {
        (
            ended(self.progress.agents.iter()),
            self.progress.agents.len() + self.progress.omitted,
        )
    }

    /// How long it has run at `now`, or ran.
    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        match self.state {
            WorkflowState::Running => self.started.map(|at| now.saturating_duration_since(at)),
            _ => self.duration,
        }
    }

    /// The phases in order, each with its agents; the agents outside any phase last.
    pub fn phases(&self) -> Vec<PhaseView<'_>> {
        let progress = &self.progress;
        let known = |index: u64| progress.phases.iter().any(|phase| phase.index == index);
        let mut views: Vec<PhaseView> = progress
            .phases
            .iter()
            .map(|phase| PhaseView {
                phase: Some(phase),
                agents: progress
                    .agents
                    .iter()
                    .filter(|agent| agent.phase == Some(phase.index))
                    .collect(),
            })
            .collect();
        let outside: Vec<&WorkflowAgent> = progress
            .agents
            .iter()
            .filter(|agent| agent.phase.is_none_or(|index| !known(index)))
            .collect();
        if !outside.is_empty() {
            views.push(PhaseView {
                phase: None,
                agents: outside,
            });
        }
        views
    }

    /// Takes in the run's end.
    pub(crate) fn end(&mut self, ended: TaskEnded, now: Instant) {
        self.duration = ended.duration.or_else(|| self.ran(now));
        self.state = ended.state;
        self.stopping = false;
        self.summary = ended.summary.or(self.summary.take());
        self.result = ended.result.or(self.result.take());
        if let Some(progress) = ended.progress {
            self.progress = progress;
        }
        self.settle();
    }

    /// How long it ran when it ends at `now`. A transcript is read in one instant: nothing is
    /// known then.
    fn ran(&self, now: Instant) -> Option<Duration> {
        self.elapsed(now).filter(|elapsed| !elapsed.is_zero())
    }

    /// Stops the run with the Claude Code that ran it; `now` is `None` where the time it ran
    /// is not known.
    pub(crate) fn stop(&mut self, now: Option<Instant>) {
        self.duration = now.and_then(|now| self.ran(now));
        self.state = WorkflowState::Stopped;
        self.stopping = false;
        self.settle();
    }

    /// Nothing in a run that ended still runs: an agent it left unfinished was stopped.
    fn settle(&mut self) {
        for agent in &mut self.progress.agents {
            if agent.state == WorkflowAgentState::Running {
                agent.state = WorkflowAgentState::Stopped;
            }
        }
    }
}

/// What a workflow's script says of itself in `export const meta = {…}`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptMeta {
    pub name: Option<String>,
    pub description: Option<String>,
    /// The phases' titles, in order.
    pub phases: Vec<String>,
}

/// A piece of a JavaScript object literal, as far as `meta` needs it.
#[derive(Debug, PartialEq)]
enum Token {
    /// A string, its escapes undone.
    Text(String),
    /// A name, a number, or a word such as `true`.
    Word(String),
    Mark(char),
}

/// The next token of `script` from `at`, and where it ends. Comments and spaces are passed
/// over. `None` at the end, and at a string that does not close (a script still streaming).
fn token(script: &str, mut at: usize) -> Option<(Token, usize)> {
    loop {
        let rest = &script[at..];
        let first = rest.chars().next()?;
        if first.is_whitespace() {
            at += first.len_utf8();
        } else if rest.starts_with("//") {
            at += rest.find('\n')?;
        } else if let Some(comment) = rest.strip_prefix("/*") {
            at += comment.find("*/")? + 4;
        } else {
            break;
        }
    }
    let rest = &script[at..];
    let first = rest.chars().next()?;
    if matches!(first, '\'' | '"' | '`') {
        let mut value = String::new();
        let mut chars = rest.char_indices().skip(1);
        while let Some((offset, c)) = chars.next() {
            match c {
                c if c == first => return Some((Token::Text(value), at + offset + 1)),
                '\\' => match chars.next()?.1 {
                    'n' | 'r' => value.push('\n'),
                    't' => value.push('\t'),
                    '\n' => {}
                    other => value.push(other),
                },
                c => value.push(c),
            }
        }
        return None;
    }
    let word: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .collect();
    if word.is_empty() {
        return Some((Token::Mark(first), at + first.len_utf8()));
    }
    let end = at + word.len();
    Some((Token::Word(word), end))
}

impl ScriptMeta {
    /// Reads the `meta` a script starts with. Claude Code takes only a plain literal there, so
    /// this reads keys and strings and no JavaScript; what it cannot read it leaves out.
    pub fn read(script: &str) -> Self {
        let mut meta = Self::default();
        let Some(start) = script.find("export const meta") else {
            return meta;
        };
        let mut at = start + "export const meta".len();
        // Where in the literal it stands: the brackets open, and the last key at each depth.
        let mut open: Vec<char> = Vec::new();
        let mut keys: Vec<Option<String>> = Vec::new();
        // A string or a word is a key only once a colon follows it.
        let mut last: Option<String> = None;
        while let Some((token, end)) = token(script, at) {
            at = end;
            match token {
                Token::Mark(mark @ ('{' | '[')) => {
                    open.push(mark);
                    keys.push(None);
                    last = None;
                }
                Token::Mark('}' | ']') => {
                    open.pop();
                    keys.pop();
                    last = None;
                    if open.is_empty() {
                        break;
                    }
                }
                Token::Mark(':') => {
                    if let Some(key) = keys.last_mut() {
                        *key = last.take();
                    }
                }
                Token::Mark(',') => {
                    if let (Some('{'), Some(key)) = (open.last(), keys.last_mut()) {
                        *key = None;
                    }
                    last = None;
                }
                Token::Mark(_) => last = None,
                Token::Word(word) => last = Some(word),
                Token::Text(value) => {
                    let path: Vec<&str> = keys
                        .iter()
                        .map(|key| key.as_deref().unwrap_or_default())
                        .collect();
                    match path.as_slice() {
                        ["name"] => meta.name = Some(value),
                        ["description"] => meta.description = Some(value),
                        // `phases: ['One', 'Two']`, or `phases: [{title: 'One'}]`.
                        ["phases", ""] | ["phases", "", "title"] => meta.phases.push(value),
                        _ => last = Some(value),
                    }
                }
            }
        }
        meta
    }
}

/// The script a `Workflow` call carries; empty when it names one instead.
pub fn script(input: &Value) -> &str {
    input
        .get("script")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// What to call the workflow a call starts: the name Claude Code gave the run, else the
/// call's, else the script's own, else the script file's, else "a workflow".
pub fn name(input: &Value, run: Option<&WorkflowRun>) -> String {
    run.and_then(|run| run.name.clone())
        .or_else(|| text(input, "name"))
        .or_else(|| ScriptMeta::read(script(input)).name)
        .or_else(|| {
            let path = text(input, "scriptPath")?;
            // The path may be another machine's: both separators end a folder.
            let file = path.rsplit(['/', '\\']).next()?.to_string();
            let stem = Path::new(&file).file_stem()?.to_string_lossy().into_owned();
            Some(stem)
        })
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "a workflow".into())
}

/// What the workflow is for, in one line: the script's own words, else the task's.
pub fn description(input: &Value, run: Option<&WorkflowRun>) -> Option<String> {
    ScriptMeta::read(script(input))
        .description
        .or_else(|| run.and_then(|run| run.description.clone()))
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
}

/// What the permission card shows of the workflow a call wants to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionDetails {
    pub description: Option<String>,
    /// The phases' titles, in order.
    pub phases: Vec<String>,
    /// Empty where the call names a saved workflow or a file.
    pub script: String,
}

/// Reads a `Workflow` call's `input` for its permission card; `told` is Claude Code's own
/// description of the request, shown where the script has none.
pub fn permission_details(input: &Value, told: Option<&str>) -> PermissionDetails {
    let script = script(input);
    PermissionDetails {
        description: description(input, None).or_else(|| {
            told.map(str::trim)
                .filter(|told| !told.is_empty())
                .map(str::to_string)
        }),
        phases: ScriptMeta::read(script).phases,
        script: script.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// However the script writes them. It streams in piece by piece, and may be anything:
    /// whatever is cut off or malformed is left out, and nothing panics.
    #[test]
    fn a_script_says_its_name_and_phases() {
        let script = "// A review\nexport const meta = {\n  name: 'd\\'été', // it's the name\n  \
             \"description\": \"Reviews the \\\"diff\\\"\",\n  /* phases */ phases: [{ title: 'Öne', \
             detail: 'name: nope' }, 'Judge', { detail: 'x', title: `Fix` }],\n  extra: { name: \
             'inner', phases: ['no'] },\n}\nconst name = 'other'\n";
        let meta = ScriptMeta::read(script);
        assert_eq!(meta.name.as_deref(), Some("d'été"));
        assert_eq!(meta.description.as_deref(), Some("Reviews the \"diff\""));
        assert_eq!(meta.phases, ["Öne", "Judge", "Fix"]);
        for (end, _) in script.char_indices() {
            let name = ScriptMeta::read(&script[..end]).name;
            assert!(name.is_none() || name == meta.name, "{}", &script[..end]);
        }
        for odd in [
            "",
            "export const meta",
            "export const meta = }}]]",
            "export const meta = {:,:[}",
            "export const meta = {name: 5, phases: 'x'}",
            "export const meta = {name: 'a\\",
        ] {
            assert_eq!(ScriptMeta::read(odd).name, None, "{odd}");
        }
    }

    #[test]
    fn a_notification_reads_from_a_transcript() {
        let ended = TaskEnded::from_transcript(
            "<task-notification>\n<task-id>w1</task-id>\n<tool-use-id>t1</tool-use-id>\n\
             <status>completed</status>\n<summary>Dynamic workflow \"Say hello\" completed</summary>\n\
             <result>see <status>failed</status> and <result>this</result></result>\n\
             <usage><total_tokens>30</total_tokens><duration_ms>2060</duration_ms></usage>\n\
             </task-notification>",
        )
        .expect("a notification");
        assert_eq!(ended.tool_use_id, "t1");
        assert_eq!(ended.state, WorkflowState::Done);
        assert_eq!(
            ended.result.as_deref(),
            Some("see <status>failed</status> and <result>this</result>")
        );
        assert_eq!(ended.duration, Some(Duration::from_millis(2060)));
        assert_eq!(TaskEnded::from_transcript("said <task-notification>"), None);
        assert_eq!(
            TaskEnded::from_transcript("<task-notification><status>killed</status>"),
            None,
            "names no call"
        );
    }

    #[test]
    fn phases_list_their_agents_and_the_rest_comes_last() {
        let progress = WorkflowProgress::read(&json!({"workflow_progress": [
            {"type": "workflow_phase", "index": 1, "title": "One"},
            {"type": "workflow_agent", "label": "a", "phaseIndex": 1, "state": "done", "startedAt": 5, "durationMs": 1200, "model": "claude-haiku-5-5"},
            {"type": "workflow_agent", "label": "b", "phaseIndex": 1, "state": "start", "startedAt": 6},
            {"type": "workflow_agent", "label": "c", "phaseIndex": 2, "state": "start", "queuedAt": 6},
            {"type": "workflow_phase", "index": 2, "title": "Two"},
            {"type": "workflow_agent", "label": "d", "state": "error", "startedAt": 7, "error": "API Error"},
            {"type": "workflow_log", "text": "hello"},
        ], "workflow_progress_omitted": 3}))
        .expect("a list");
        let run = WorkflowRun {
            progress,
            ..WorkflowRun::default()
        };
        assert_eq!(run.agents(), (2, 7));
        let phases = run.phases();
        let read: Vec<_> = phases
            .iter()
            .map(|view| {
                (
                    view.phase.map(|phase| phase.title.as_str()),
                    view.ended(),
                    view.agents.len(),
                    view.state(),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                (Some("One"), 1, 2, WorkflowAgentState::Running),
                (Some("Two"), 0, 1, WorkflowAgentState::Waiting),
                (None, 1, 1, WorkflowAgentState::Failed),
            ]
        );
    }
}
