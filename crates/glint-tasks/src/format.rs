//! The `task.md` format: front matter, title, description and sections.
//!
//! Reading never fails: whatever the file holds, the task is listed, and what could not be
//! read is a [`Problem`] that names the line. Writing changes as little of the text as it can,
//! so a person's or an agent's formatting, comments and unknown keys stay as they were.

use std::fmt;

use glint_platform::num::saturate;

/// Every front matter key the parser knows, in the order the README explains them.
pub const FIELDS: &[&str] = &[
    "stage",
    "ready",
    "agent",
    "planner",
    "builder",
    "reviewer",
    "reviewed",
    "autostart",
    "owns",
    "after",
    "spec",
    "branch",
    "created",
    "done",
    "every",
    "gate",
    "paused",
    "from",
    "machine",
];

/// Where a task runs: the `machine` field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MachineChoice {
    /// Wherever `glint.work.runOn` has room (also when the field is absent).
    #[default]
    Auto,
    /// This machine only.
    Local,
    /// The machine of this id in `glint.machines`, only.
    Id(String),
}

impl MachineChoice {
    /// The choice `text` names: `auto`, `local` or a machine id; empty is `auto`.
    pub fn parse(text: &str) -> MachineChoice {
        match text.trim() {
            "" | "auto" => MachineChoice::Auto,
            "local" => MachineChoice::Local,
            id => MachineChoice::Id(id.to_string()),
        }
    }

    /// As `task.md` writes it.
    pub fn as_str(&self) -> &str {
        match self {
            MachineChoice::Auto => "auto",
            MachineChoice::Local => "local",
            MachineChoice::Id(id) => id,
        }
    }

    /// The choice as the runner takes it: an id `known` does not know reads as `auto`.
    pub fn resolve(&self, known: impl Fn(&str) -> bool) -> MachineChoice {
        match self {
            MachineChoice::Id(id) if !known(id) => MachineChoice::Auto,
            other => other.clone(),
        }
    }
}

/// Where a task is in its life.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Written down, nobody works on it yet.
    #[default]
    Inbox,
    /// An agent makes the plan, which the owner approves.
    Plan,
    /// An agent builds it.
    InProgress,
    /// Built; waits for the owner's review and merge.
    Review,
    /// Merged.
    Done,
}

impl Stage {
    /// Every stage, in the order a task goes through them.
    pub const ALL: [Stage; 5] = [
        Stage::Inbox,
        Stage::Plan,
        Stage::InProgress,
        Stage::Review,
        Stage::Done,
    ];

    /// The value written in `task.md`.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Inbox => "inbox",
            Stage::Plan => "plan",
            Stage::InProgress => "in-progress",
            Stage::Review => "review",
            Stage::Done => "done",
        }
    }

    /// The stage written as `text`, in any letter case.
    pub fn parse(text: &str) -> Option<Stage> {
        let text = text.trim();
        Stage::ALL
            .into_iter()
            .find(|stage| stage.as_str().eq_ignore_ascii_case(text))
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Something in a `task.md` that could not be read. The task is still listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The line, counted from 1; 0 for the file as a whole.
    pub line: usize,
    /// What is wrong, in a sentence.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

/// The front matter's fields, with the defaults of a missing key filled in.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Fields {
    /// `stage`; [`Stage::Inbox`] when missing.
    pub stage: Stage,
    /// `ready`: the plan waits for the owner's approval.
    pub ready: bool,
    /// `agent`: the agent's id in Glint, for the plan and the build when the task names no role.
    pub agent: Option<String>,
    /// `planner`: the agent that researches and writes the plan.
    pub planner: Option<String>,
    /// `builder`: the agent that builds.
    pub builder: Option<String>,
    /// `reviewer`: the agent that reviews.
    pub reviewer: Option<String>,
    /// `reviewed`: the reviewer found nothing open; the pull request and the owner's merge wait for
    /// it.
    pub reviewed: bool,
    /// `autostart`: whether an approved task starts by itself; `true` when missing.
    pub autostart: bool,
    /// `owns`: path prefixes the task writes to.
    pub owns: Vec<String>,
    /// `after`: numbers of the tasks this one waits for.
    pub after: Vec<u32>,
    /// `spec`: a spec outside the task's folder.
    pub spec: Option<String>,
    /// `branch`: the task's branch, once an agent took it.
    pub branch: Option<String>,
    /// `created`: `YYYY-MM-DD`.
    pub created: Option<String>,
    /// `done`: the day Glint moved the task to Done, `YYYY-MM-DD`; cleared when it leaves Done. A
    /// task an agent moved by editing `task.md` has none.
    pub done: Option<String>,
    /// `every`: when a template repeats, as written; the task is a template when it is set. Read
    /// with [`crate::schedule::Every::parse`].
    pub every: Option<String>,
    /// `gate`: the command run before each run of a template.
    pub gate: Option<String>,
    /// `paused`: the template's schedule is stopped.
    pub paused: bool,
    /// `from`: on a run, the number of the template it was made from.
    pub from: Option<u32>,
    /// `machine`: where the task runs, as written; read with [`Fields::machine_choice`]. An id this
    /// machine does not know is kept as it is.
    pub machine: Option<String>,
    /// Keys the parser does not know, with their values as written, in file order.
    #[serde(skip)]
    pub other: Vec<(String, String)>,
}

impl Default for Fields {
    fn default() -> Self {
        Fields {
            stage: Stage::Inbox,
            ready: false,
            agent: None,
            planner: None,
            builder: None,
            reviewer: None,
            reviewed: false,
            autostart: true,
            owns: Vec::new(),
            after: Vec::new(),
            spec: None,
            branch: None,
            created: None,
            done: None,
            every: None,
            gate: None,
            paused: false,
            from: None,
            machine: None,
            other: Vec::new(),
        }
    }
}

impl Fields {
    /// Where the task runs: absent is [`MachineChoice::Auto`].
    pub fn machine_choice(&self) -> MachineChoice {
        MachineChoice::parse(self.machine.as_deref().unwrap_or_default())
    }

    /// Whether the task is a template: it has `every:`. A template is never taken by an agent and
    /// always shows in Inbox, whatever its `stage`.
    pub fn is_template(&self) -> bool {
        self.every.is_some()
    }

    /// The stage the board and the runner go by: a template's own stage is ignored and it sits in
    /// Inbox.
    pub fn shown_stage(&self) -> Stage {
        if self.is_template() {
            Stage::Inbox
        } else {
            self.stage
        }
    }
}

/// One of the three sections Glint writes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    /// `## Decisions`.
    Decisions,
    /// `## Pain points`.
    PainPoints,
    /// `## Open questions`.
    OpenQuestions,
}

impl SectionKind {
    /// The three, in the order a new file has them.
    pub const ALL: [SectionKind; 3] = [
        SectionKind::Decisions,
        SectionKind::PainPoints,
        SectionKind::OpenQuestions,
    ];

    /// The heading's text as Glint writes it.
    pub fn heading(self) -> &'static str {
        match self {
            SectionKind::Decisions => "Decisions",
            SectionKind::PainPoints => "Pain points",
            SectionKind::OpenQuestions => "Open questions",
        }
    }

    fn of_heading(heading: &str) -> Option<SectionKind> {
        let heading = heading.trim();
        SectionKind::ALL
            .into_iter()
            .find(|kind| kind.heading().eq_ignore_ascii_case(heading))
    }
}

/// A `## ` section other than the three Glint knows, kept in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The heading's text, without `## `.
    pub heading: String,
    /// Everything below the heading up to the next one, trimmed.
    pub body: String,
}

/// A `task.md`, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskFile {
    /// Versioned task state for views that also read legacy Markdown.
    pub document: Option<serde_json::Value>,
    /// The front matter.
    pub fields: Fields,
    /// The first `# ` heading.
    pub title: Option<String>,
    /// The text between the title and the first `## ` heading, trimmed.
    pub description: String,
    /// The items of `## Decisions`.
    pub decisions: Vec<String>,
    /// The items of `## Pain points`.
    pub pain_points: Vec<String>,
    /// The items of `## Open questions`.
    pub open_questions: Vec<String>,
    /// The other `## ` sections, in order.
    pub sections: Vec<Section>,
    /// What could not be read.
    pub problems: Vec<Problem>,
}

impl TaskFile {
    /// Reads `text`. Never fails: what cannot be read becomes a problem.
    pub fn parse(text: &str) -> TaskFile {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut file = TaskFile::default();
        let body_start = match front_matter(&lines) {
            FrontMatter::None => 0,
            FrontMatter::Unclosed => {
                file.problems.push(Problem {
                    line: 1,
                    message: "the front matter has no closing `---` line".into(),
                });
                0
            }
            FrontMatter::Lines { close } => {
                let (fields, problems) = read_fields(&lines[1..close], 2);
                file.fields = fields;
                file.problems.extend(problems);
                close + 1
            }
        };
        read_body(&lines[body_start..], &mut file);
        file
    }

    /// The title, or the slug's words when the file has none (`tasks-format` → `tasks format`).
    pub fn title_or_slug(&self, slug: &str) -> String {
        match &self.title {
            Some(title) => title.clone(),
            None => slug.replace('-', " "),
        }
    }

    /// The items of one of the three sections.
    pub fn items(&self, kind: SectionKind) -> &[String] {
        match kind {
            SectionKind::Decisions => &self.decisions,
            SectionKind::PainPoints => &self.pain_points,
            SectionKind::OpenQuestions => &self.open_questions,
        }
    }
}

/// A value to write into the front matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldValue {
    /// Text, quoted when YAML would read it as something else.
    Text(String),
    /// `true` or `false`.
    Bool(bool),
    /// `[a, b]`.
    List(Vec<String>),
}

impl FieldValue {
    fn render(&self) -> String {
        match self {
            FieldValue::Text(text) => quote(text),
            FieldValue::Bool(value) => value.to_string(),
            FieldValue::List(items) => {
                let items: Vec<String> = items.iter().map(|item| quote_in_list(item)).collect();
                format!("[{}]", items.join(", "))
            }
        }
    }
}

/// `text` with the front matter key `key` set to `value`: only that key's line changes (its
/// `- item` lines too, when it was a block list), or a line is added at the end of the front
/// matter; a file without front matter gets one. Line endings stay as they are.
pub fn set_field(text: &str, key: &str, value: &FieldValue) -> String {
    let newline = newline_of(text);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let line = format!("{key}: {}", value.render());
    match front_matter(&lines) {
        FrontMatter::Lines { close } => {
            let found = (1..close).find(|&i| key_of(lines[i]) == Some(key));
            let mut out = String::with_capacity(text.len() + line.len() + 2);
            match found {
                Some(at) => {
                    let mut end = at + 1;
                    if value_of(lines[at]).is_empty() {
                        while end < close && is_list_item(lines[end]) {
                            end += 1;
                        }
                    }
                    let ending = ending_of(lines[at], newline);
                    lines[..at].iter().for_each(|l| out.push_str(l));
                    out.push_str(&line);
                    out.push_str(ending);
                    lines[end..].iter().for_each(|l| out.push_str(l));
                }
                None => {
                    lines[..close].iter().for_each(|l| out.push_str(l));
                    out.push_str(&line);
                    out.push_str(newline);
                    lines[close..].iter().for_each(|l| out.push_str(l));
                }
            }
            out
        }
        FrontMatter::None | FrontMatter::Unclosed => {
            let (bom, rest) = match text.strip_prefix('\u{feff}') {
                Some(rest) => ("\u{feff}", rest),
                None => ("", text),
            };
            format!("{bom}---{newline}{line}{newline}---{newline}{rest}")
        }
    }
}

/// `text` without the front matter key `key` (its `- item` lines too, when it was a block
/// list). Nothing else changes; a file without the key is returned as it is.
pub fn remove_field(text: &str, key: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let FrontMatter::Lines { close } = front_matter(&lines) else {
        return text.to_owned();
    };
    let Some(at) = (1..close).find(|&i| key_of(lines[i]) == Some(key)) else {
        return text.to_owned();
    };
    let mut end = at + 1;
    if value_of(lines[at]).is_empty() {
        while end < close && is_list_item(lines[end]) {
            end += 1;
        }
    }
    let mut out = String::with_capacity(text.len());
    lines[..at].iter().for_each(|l| out.push_str(l));
    lines[end..].iter().for_each(|l| out.push_str(l));
    out
}

/// `text` with `item` appended at the end of one of the three sections. A missing section is
/// made after the last of the three that the file has, or at the end of the file.
pub fn add_item(text: &str, kind: SectionKind, item: &str) -> String {
    let newline = newline_of(text);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let body_start = match front_matter(&lines) {
        FrontMatter::Lines { close } => close + 1,
        _ => 0,
    };
    let headings = headings(&lines, body_start);
    let item = item.trim().replace(['\r', '\n'], " ");

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 4);
    if let Some(section) = headings.iter().find(|h| h.kind == Some(kind)) {
        let mut content = (section.line + 1..section.end).filter(|&i| !lines[i].trim().is_empty());
        let last = content.clone().next_back();
        let marker = match content.rfind(|&i| item_marker(lines[i]).is_some()) {
            Some(i) => match item_marker(lines[i]) {
                Some(Marker::Number(n)) => format!("{}. ", n + 1),
                _ => "- ".to_owned(),
            },
            None => "- ".to_owned(),
        };
        let at = last.unwrap_or(section.line) + 1;
        push_lines(&mut out, &lines[..at], newline);
        if last.is_none() {
            out.push(newline.to_owned());
        }
        out.push(format!("{marker}{item}{newline}"));
        if at < lines.len() && !lines[at].trim().is_empty() {
            out.push(newline.to_owned());
        }
        lines[at..].iter().for_each(|l| out.push((*l).to_owned()));
    } else {
        let after = headings
            .iter()
            .filter(|h| h.kind.is_some())
            .map(|h| h.end)
            .max();
        let at = after.unwrap_or(lines.len());
        push_lines(&mut out, &lines[..at], newline);
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(newline.to_owned());
        }
        out.push(format!("## {}{newline}", kind.heading()));
        out.push(newline.to_owned());
        out.push(format!("- {item}{newline}"));
        if at < lines.len() {
            out.push(newline.to_owned());
            // The blank line that separated the sections is already in `out`.
            let rest = &lines[at..];
            rest.iter().for_each(|l| out.push((*l).to_owned()));
        }
    }
    out.concat()
}

/// [`add_item`] for a pain point, dated: `- 2026-12-15: text`.
pub fn add_pain_point(text: &str, date: &str, item: &str) -> String {
    add_item(
        text,
        SectionKind::PainPoints,
        &format!("{date}: {}", item.trim()),
    )
}

/// Today's date in UTC, `YYYY-MM-DD`.
pub fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    date_of_days(saturate(seconds / 86_400))
}

/// The civil date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn date_of_days(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

// ----- reading -----

enum FrontMatter {
    None,
    Unclosed,
    /// The line index of the closing `---`; the opening one is line 0.
    Lines {
        close: usize,
    },
}

fn bare(line: &str) -> &str {
    line.trim_start_matches('\u{feff}')
        .trim_end_matches(['\n', '\r'])
}

fn front_matter(lines: &[&str]) -> FrontMatter {
    match lines.first() {
        Some(first) if bare(first).trim_end() == "---" => {}
        _ => return FrontMatter::None,
    }
    match (1..lines.len()).find(|&i| matches!(bare(lines[i]).trim_end(), "---" | "...")) {
        Some(close) => FrontMatter::Lines { close },
        None => FrontMatter::Unclosed,
    }
}

/// A front matter line's key, when it is a `key: value` line at the start of the line.
fn key_of(line: &str) -> Option<&str> {
    let line = bare(line);
    let (key, _) = line.split_once(':')?;
    is_key(key).then_some(key)
}

fn value_of(line: &str) -> &str {
    bare(line).split_once(':').map_or("", |(_, v)| v.trim())
}

fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_list_item(line: &str) -> bool {
    let t = bare(line).trim_start();
    t == "-" || t.starts_with("- ")
}

enum Raw {
    Scalar(String),
    List(Vec<String>),
}

impl Raw {
    fn as_written(&self) -> String {
        match self {
            Raw::Scalar(text) => text.clone(),
            Raw::List(items) => format!("[{}]", items.join(", ")),
        }
    }
}

/// Reads the front matter's lines; `first_line` is the file line of `lines[0]`.
fn read_fields(lines: &[&str], first_line: usize) -> (Fields, Vec<Problem>) {
    let mut problems = Vec::new();
    let mut raw: Vec<(String, Raw, usize)> = Vec::new();
    // The key whose value is a block list (`key:` followed by `- item` lines).
    let mut list_key: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        let number = first_line + i;
        let content = bare(line);
        let trimmed = content.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if is_list_item(content) {
            let item = trimmed.strip_prefix('-').unwrap_or(trimmed).trim();
            match list_key.and_then(|k| raw.get_mut(k)) {
                Some((_, Raw::List(items), _)) => items.push(unquote(strip_comment(item))),
                _ => problems.push(Problem {
                    line: number,
                    message: "a list item belongs to no key".into(),
                }),
            }
            continue;
        }
        if content.starts_with([' ', '\t']) {
            problems.push(Problem {
                line: number,
                message: "a nested value is not supported: write one `key: value` per line".into(),
            });
            continue;
        }
        let Some((key, value)) = content.split_once(':').filter(|(k, _)| is_key(k)) else {
            problems.push(Problem {
                line: number,
                message: format!("`{trimmed}` is not a `key: value` line"),
            });
            list_key = None;
            continue;
        };
        list_key = None;
        let value = strip_comment(value.trim());
        let parsed = if value.is_empty() {
            list_key = Some(raw.len());
            Raw::List(Vec::new())
        } else if let Some(inner) = value.strip_prefix('[') {
            match inner.strip_suffix(']') {
                Some(inner) => Raw::List(split_list(inner)),
                None => {
                    problems.push(Problem {
                        line: number,
                        message: format!("the list of `{key}` is not closed with `]`"),
                    });
                    continue;
                }
            }
        } else if value.starts_with('{') {
            problems.push(Problem {
                line: number,
                message: format!("`{key}` has a nested value, which is not supported"),
            });
            continue;
        } else if value.starts_with(['|', '>']) {
            problems.push(Problem {
                line: number,
                message: format!("`{key}` has a multi-line value, which is not supported"),
            });
            continue;
        } else {
            Raw::Scalar(unquote(value))
        };
        raw.retain(|(k, _, _)| k != key);
        if list_key.is_some() {
            list_key = Some(raw.len());
        }
        raw.push((key.to_owned(), parsed, number));
    }

    let mut fields = Fields::default();
    for (key, value, line) in raw {
        let mut problem = |message: String| problems.push(Problem { line, message });
        match key.as_str() {
            "stage" => match &value {
                Raw::Scalar(text) => match Stage::parse(text) {
                    Some(stage) => fields.stage = stage,
                    None => problem(format!(
                        "unknown stage `{text}`: one of inbox, plan, in-progress, review, done"
                    )),
                },
                Raw::List(items) if items.is_empty() => {}
                Raw::List(_) => problem("`stage` is one word, not a list".into()),
            },
            "ready" | "autostart" | "reviewed" | "paused" => {
                let parsed = match &value {
                    Raw::Scalar(text) if text.eq_ignore_ascii_case("true") => Some(true),
                    Raw::Scalar(text) if text.eq_ignore_ascii_case("false") => Some(false),
                    Raw::List(items) if items.is_empty() => continue,
                    _ => None,
                };
                match parsed {
                    Some(flag) if key == "ready" => fields.ready = flag,
                    Some(flag) if key == "reviewed" => fields.reviewed = flag,
                    Some(flag) if key == "paused" => fields.paused = flag,
                    Some(flag) => fields.autostart = flag,
                    None => problem(format!(
                        "`{key}` is `true` or `false`, not `{}`",
                        value.as_written()
                    )),
                }
            }
            "agent" | "planner" | "builder" | "reviewer" | "spec" | "branch" | "created"
            | "done" | "every" | "gate" | "machine" => {
                let text = match value {
                    Raw::Scalar(text) => Some(text).filter(|t| !t.is_empty()),
                    Raw::List(items) if items.is_empty() => None,
                    Raw::List(_) => {
                        problem(format!("`{key}` is one value, not a list"));
                        None
                    }
                };
                match key.as_str() {
                    "agent" => fields.agent = text,
                    "planner" => fields.planner = text,
                    "builder" => fields.builder = text,
                    "reviewer" => fields.reviewer = text,
                    "spec" => fields.spec = text,
                    "branch" => fields.branch = text,
                    "every" => fields.every = text,
                    "gate" => fields.gate = text,
                    "done" => fields.done = text,
                    "machine" => fields.machine = text,
                    _ => fields.created = text,
                }
            }
            "owns" => {
                fields.owns = match value {
                    Raw::Scalar(text) if text.is_empty() => Vec::new(),
                    Raw::Scalar(text) => vec![text],
                    Raw::List(items) => items,
                }
            }
            "from" => match &value {
                Raw::Scalar(text) if text.trim().is_empty() => {}
                Raw::List(items) if items.is_empty() => {}
                Raw::Scalar(text) => match text.trim().parse::<u32>() {
                    Ok(number) => fields.from = Some(number),
                    Err(_) => problem(format!("`from` is a task number, not `{text}`")),
                },
                Raw::List(_) => problem("`from` is one task number, not a list".into()),
            },
            "after" => {
                let items = match value {
                    Raw::Scalar(text) if text.is_empty() => Vec::new(),
                    Raw::Scalar(text) => vec![text],
                    Raw::List(items) => items,
                };
                for item in items {
                    match item.trim().parse::<u32>() {
                        Ok(number) => fields.after.push(number),
                        Err(_) => problem(format!("`after` lists task numbers, not `{item}`")),
                    }
                }
            }
            _ => fields.other.push((key, value.as_written())),
        }
    }
    (fields, problems)
}

fn split_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        match quote {
            Some(q) if c == q => {
                quote = None;
                current.push(c);
            }
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                current.push(c);
            }
            None if c == ',' => {
                items.push(unquote(current.trim()));
                current.clear();
            }
            None => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        items.push(unquote(current.trim()));
    }
    items.retain(|item| !item.is_empty());
    items
}

/// A value without its ` # comment`, unless it is quoted.
fn strip_comment(value: &str) -> &str {
    if value.starts_with(['"', '\'']) {
        return value;
    }
    match value.find(" #") {
        Some(at) => value[..at].trim_end(),
        None => value,
    }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        value[1..value.len() - 1].replace("''", "'")
    } else {
        value.to_owned()
    }
}

/// `text` as a YAML scalar: bare when YAML reads it back as the same text, else in double
/// quotes.
fn quote(text: &str) -> String {
    let needs = text.is_empty()
        || text != text.trim()
        || text.contains(": ")
        || text.contains(" #")
        || text.ends_with(':')
        || text.starts_with([
            '"', '\'', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '%', '@', '`', '-', ',',
            '?',
        ])
        || text.contains(['\n', '\r', '\t']);
    if needs {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
            .replace('\r', "");
        format!("\"{escaped}\"")
    } else {
        text.to_owned()
    }
}

fn quote_in_list(text: &str) -> String {
    if text.contains([',', '[', ']']) {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        quote(text)
    }
}

fn fence_of(line: &str) -> Option<&'static str> {
    let t = bare(line).trim_start();
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

/// A heading line outside code fences: its level (1 or 2) and text.
struct Heading {
    line: usize,
    level: u8,
    kind: Option<SectionKind>,
    /// The line where this heading's section ends (the next heading of level 1 or 2, or the
    /// end of the file).
    end: usize,
}

fn heading_text(line: &str) -> Option<(u8, &str)> {
    let t = bare(line);
    if let Some(rest) = t.strip_prefix("## ") {
        Some((2, rest.trim()))
    } else if let Some(rest) = t.strip_prefix("# ") {
        Some((1, rest.trim()))
    } else {
        None
    }
}

fn headings(lines: &[&str], start: usize) -> Vec<Heading> {
    let mut found: Vec<Heading> = Vec::new();
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate().skip(start) {
        if let Some(mark) = fence_of(line) {
            match fence {
                Some(open) if open == mark => fence = None,
                None => fence = Some(mark),
                Some(_) => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if let Some((level, text)) = heading_text(line) {
            if let Some(previous) = found.last_mut() {
                previous.end = i;
            }
            found.push(Heading {
                line: i,
                level,
                kind: (level == 2)
                    .then(|| SectionKind::of_heading(text))
                    .flatten(),
                end: lines.len(),
            });
        }
    }
    found
}

enum Marker {
    Bullet,
    Number(u32),
}

/// The list marker a line starts with, and the item's text after it.
fn item_marker(line: &str) -> Option<Marker> {
    split_item(line).map(|(marker, _)| marker)
}

fn split_item(line: &str) -> Option<(Marker, &str)> {
    let t = bare(line);
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(bullet) {
            return Some((Marker::Bullet, rest));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &t[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            let number = t[..digits].parse().unwrap_or(0);
            return Some((Marker::Number(number), rest));
        }
    }
    None
}

fn read_body(lines: &[&str], file: &mut TaskFile) {
    let headings = headings(lines, 0);
    let text_of = |from: usize, to: usize| -> String {
        lines[from.min(to)..to]
            .iter()
            .map(|l| bare(l))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned()
    };
    let title = headings.iter().find(|h| h.level == 1);
    let first_section = headings.iter().find(|h| h.level == 2).map(|h| h.line);
    // The title counts only when it comes before every section.
    let title = title.filter(|t| first_section.is_none_or(|s| t.line < s));
    if let Some(title) = title {
        file.title = heading_text(lines[title.line]).map(|(_, text)| text.to_owned());
    }
    let description_start = title.map_or(0, |t| t.line + 1);
    let description_end = first_section.unwrap_or(lines.len());
    file.description = text_of(description_start, description_end);

    for heading in headings.iter().filter(|h| h.level == 2) {
        match heading.kind {
            Some(kind) => {
                let items = read_items(&lines[heading.line + 1..heading.end]);
                match kind {
                    SectionKind::Decisions => file.decisions.extend(items),
                    SectionKind::PainPoints => file.pain_points.extend(items),
                    SectionKind::OpenQuestions => file.open_questions.extend(items),
                }
            }
            None => file.sections.push(Section {
                heading: heading_text(lines[heading.line])
                    .map(|(_, text)| text.to_owned())
                    .unwrap_or_default(),
                body: text_of(heading.line + 1, heading.end),
            }),
        }
    }
}

/// The list items of a section; an indented line continues the item above it.
fn read_items(lines: &[&str]) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    let mut open = false;
    for line in lines {
        let content = bare(line);
        if content.trim().is_empty() {
            open = false;
            continue;
        }
        if let Some((_, text)) = split_item(content) {
            items.push(text.trim().to_owned());
            open = true;
        } else if open && content.starts_with([' ', '\t']) {
            if let Some(last) = items.last_mut() {
                last.push(' ');
                last.push_str(content.trim());
            }
        } else {
            open = false;
        }
    }
    items
}

// ----- writing -----

fn newline_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn ending_of<'a>(line: &'a str, newline: &'a str) -> &'a str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        // The last line of a file without a final newline: keep it without one.
        let _ = newline;
        ""
    }
}

/// Copies `lines` into `out`, giving the last one a line ending if it has none.
fn push_lines(out: &mut Vec<String>, lines: &[&str], newline: &str) {
    for line in lines {
        out.push((*line).to_owned());
    }
    if let Some(last) = out.last_mut()
        && !last.ends_with('\n')
    {
        last.push_str(newline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = "---
stage: plan
ready: true
agent: claude
planner: codex
builder: claude
reviewer: my-acp
reviewed: true
autostart: false
owns: [crates/glint-tasks/, crates/glint-settings/]
after: [053, 7]
spec: docs/specs/065-tasks-format.md
branch: glint/065-tasks-format
created: 2026-12-15
issue: 42 # a later spec's key
---
# Tasks as folders in the repository

What and why,
as long as it needs.

## Notes

Free text.

## Decisions

1. Specs stay in docs/specs;
   the task links its spec.
2. No MCP.

## Pain points

- 2026-12-15: blame is slow.

## Open questions

- Is parked a stage?

## Links

- https://example.com
";

    fn words(all: &[&str]) -> Vec<String> {
        all.iter().map(|word| (*word).to_owned()).collect()
    }

    /// A task never goes to a machine this one does not know, and its id is kept as written.
    #[test]
    fn machine_field() {
        let absent = TaskFile::parse("---\nstage: inbox\n---\n# A\n");
        assert_eq!(absent.fields.machine, None);
        assert_eq!(absent.fields.machine_choice(), MachineChoice::Auto);
        let known = |id: &str| id == "home-pc";
        let home = MachineChoice::Id("home-pc".into());
        for (written, choice, goes_to) in [
            ("auto", MachineChoice::Auto, MachineChoice::Auto),
            ("local", MachineChoice::Local, MachineChoice::Local),
            ("home-pc", home.clone(), home),
            ("pc", MachineChoice::Id("pc".into()), MachineChoice::Auto),
        ] {
            let text = format!("---\nstage: inbox\nmachine: {written}\n---\n# A\n");
            let file = TaskFile::parse(&text);
            assert!(file.problems.is_empty(), "{:?}", file.problems);
            assert_eq!(file.fields.machine.as_deref(), Some(written));
            assert_eq!(file.fields.machine_choice(), choice);
            assert_eq!(choice.as_str(), written);
            assert_eq!(choice.resolve(known), goes_to, "{written}");
        }
    }

    /// Every key and section, lists and quotes as people and agents write them, and a file with no
    /// front matter, which is a task in the inbox.
    #[test]
    fn reads_every_field() {
        let agent = |id: &str| Some(id.to_owned());
        let full = Fields {
            stage: Stage::Plan,
            ready: true,
            agent: agent("claude"),
            planner: agent("codex"),
            builder: agent("claude"),
            reviewer: agent("my-acp"),
            reviewed: true,
            autostart: false,
            owns: words(&["crates/glint-tasks/", "crates/glint-settings/"]),
            after: vec![53, 7],
            spec: Some("docs/specs/065-tasks-format.md".into()),
            branch: Some("glint/065-tasks-format".into()),
            created: Some("2026-12-15".into()),
            other: vec![("issue".into(), "42".into())],
            ..Fields::default()
        };
        let by_hand = "---\nowns:\n  - crates/a/\n  - \"crates/b c/\"\nstage: In-Progress\nagent: 'it''s'\n---\n## DECISIONS\n- one\n";
        let as_a_block = Fields {
            stage: Stage::InProgress,
            agent: agent("it's"),
            owns: words(&["crates/a/", "crates/b c/"]),
            ..Fields::default()
        };
        for (text, fields, title, description, decisions) in [
            (
                FULL,
                full,
                "Tasks as folders in the repository",
                "What and why,\nas long as it needs.",
                &[
                    "Specs stay in docs/specs; the task links its spec.",
                    "No MCP.",
                ][..],
            ),
            (by_hand, as_a_block, "tasks format", "", &["one"]),
            (
                "Just some words.\n",
                Fields::default(),
                "tasks format",
                "Just some words.",
                &[],
            ),
        ] {
            let file = TaskFile::parse(text);
            assert!(file.problems.is_empty(), "{:?}", file.problems);
            assert_eq!(file.fields, fields);
            assert_eq!(file.title_or_slug("tasks-format"), title);
            assert_eq!(file.description, description);
            assert_eq!(file.decisions, decisions);
        }
        assert_eq!(Fields::default().stage, Stage::Inbox);
        assert!(Fields::default().autostart);
        let file = TaskFile::parse(FULL);
        assert_eq!(file.pain_points, ["2026-12-15: blame is slow."]);
        assert_eq!(file.open_questions, ["Is parked a stage?"]);
        let others = file.sections.iter();
        let others: Vec<_> = others.map(|s| (&*s.heading, &*s.body)).collect();
        assert_eq!(
            others,
            [("Notes", "Free text."), ("Links", "- https://example.com")]
        );
    }

    /// A problem says its line, and the rest of the file is read.
    #[test]
    fn what_cannot_be_read_is_a_problem_on_its_line() {
        for (text, problems, stage) in [
            (
                "---\nagent: claude\nstage: parked\n---\n# T\n",
                &[(3, "parked")][..],
                Stage::Inbox,
            ),
            (
                "---\nstage: plan\nmeta:\n  author: me\nx: {a: 1}\n---\n",
                &[(4, "nested"), (5, "nested")],
                Stage::Plan,
            ),
            (
                "---\nnote: |\n  two\n  lines\n---\n",
                &[(2, "multi-line")],
                Stage::Inbox,
            ),
            (
                "---\nstage: review\nowns: [a, b\nafter: [x]\n---\n",
                &[(3, "]"), (4, "x")],
                Stage::Review,
            ),
            ("---\nstage: plan\n# T\n", &[(1, "---")], Stage::Inbox),
        ] {
            let file = TaskFile::parse(text);
            let found = &file.problems;
            assert!(found.len() >= problems.len(), "{text}: {found:?}");
            for (problem, (line, word)) in found.iter().zip(problems) {
                assert_eq!(problem.line, *line, "{text}: {found:?}");
                assert!(problem.message.contains(word), "{text}: {found:?}");
            }
            assert_eq!(file.fields.stage, stage, "{text}");
        }
    }

    /// A key is written into a person's file without touching another line of it.
    #[test]
    fn a_written_key_changes_only_its_line() {
        let to = |value: &str| Some(FieldValue::Text(value.into()));
        let windows = FULL.replace('\n', "\r\n");
        let later = "issue: 42 # a later spec's key\n";
        for (text, key, value, expected) in [
            (
                FULL,
                "stage",
                to("review"),
                FULL.replace("stage: plan\n", "stage: review\n"),
            ),
            (
                &windows,
                "stage",
                to("done"),
                windows.replace("stage: plan\r\n", "stage: done\r\n"),
            ),
            // A key that is not there goes to the end of the front matter.
            (
                FULL,
                "paused",
                Some(FieldValue::Bool(true)),
                FULL.replace(later, &format!("{later}paused: true\n")),
            ),
            (
                &windows,
                "gate",
                to("x"),
                windows.replace("key\r\n", "key\r\ngate: x\r\n"),
            ),
            (
                "---\nowns:\n  - a\n  - b\nstage: plan\n---\n",
                "owns",
                Some(FieldValue::List(vec!["c".into()])),
                "---\nowns: [c]\nstage: plan\n---\n".into(),
            ),
            (
                "# Title\n\nBody.\n",
                "stage",
                to("plan"),
                "---\nstage: plan\n---\n# Title\n\nBody.\n".into(),
            ),
            // Taken away.
            (FULL, "planner", None, FULL.replace("planner: codex\n", "")),
            (
                "---\nowns:\n  - a\n  - b\nstage: plan\n---\n",
                "owns",
                None,
                "---\nstage: plan\n---\n".into(),
            ),
            (FULL, "machine", None, FULL.into()),
            ("# No keys\n", "planner", None, "# No keys\n".into()),
        ] {
            let written = match &value {
                Some(value) => set_field(text, key, value),
                None => remove_field(text, key),
            };
            assert_eq!(written, expected, "{key}: {value:?}");
        }
        assert_eq!(TaskFile::parse(&windows), TaskFile::parse(FULL));
    }

    /// A decision, a pain point or a question goes to the end of its section and moves nothing; a
    /// section that is not there is made, and one in a code fence is none.
    #[test]
    fn an_item_goes_to_the_end_of_its_section() {
        for (text, kind, item, expected) in [
            (
                FULL,
                SectionKind::Decisions,
                "Numbers are shared.",
                FULL.replace("2. No MCP.\n", "2. No MCP.\n3. Numbers are shared.\n"),
            ),
            (
                &FULL.replace('\n', "\r\n"),
                SectionKind::OpenQuestions,
                "Why?",
                FULL.replace("a stage?\n", "a stage?\n- Why?\n")
                    .replace('\n', "\r\n"),
            ),
            (
                "# T\n\n## Decisions\n\n- one\n\n## Notes\n\nx\n",
                SectionKind::OpenQuestions,
                "Why?",
                "# T\n\n## Decisions\n\n- one\n\n## Open questions\n\n- Why?\n\n## Notes\n\nx\n"
                    .into(),
            ),
            (
                "# T\n\nBody.",
                SectionKind::PainPoints,
                "slow",
                "# T\n\nBody.\n\n## Pain points\n\n- slow\n".into(),
            ),
            (
                "## Decisions\n",
                SectionKind::Decisions,
                "x",
                "## Decisions\n\n- x\n".into(),
            ),
            (
                "# T\n\n```\n## Decisions\n```\n",
                SectionKind::Decisions,
                "x",
                "# T\n\n```\n## Decisions\n```\n\n## Decisions\n\n- x\n".into(),
            ),
        ] {
            assert_eq!(add_item(text, kind, item), expected);
        }
        // A pain point has its day.
        assert_eq!(
            add_pain_point(FULL, &date_of_days(20_803), "the index is slow"),
            FULL.replace(
                "blame is slow.\n",
                "blame is slow.\n- 2026-12-16: the index is slow\n"
            )
        );
        assert_eq!(date_of_days(0), "1970-01-01");
        assert_eq!(today().len(), 10);
    }

    #[test]
    fn written_values_read_back() {
        for text in ["plain", "a: b", "#tag", "- dash", "", " pad", "x \"q\""] {
            let changed = set_field("", "agent", &FieldValue::Text(text.into()));
            let read = TaskFile::parse(&changed).fields.agent.unwrap_or_default();
            assert_eq!(read, text, "{changed}");
        }
        let changed = set_field(
            "",
            "owns",
            &FieldValue::List(vec!["a, b".into(), "c".into()]),
        );
        assert_eq!(TaskFile::parse(&changed).fields.owns, ["a, b", "c"]);
    }
}
