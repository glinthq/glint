//! The rules the task runner follows, without a window: which task may start next and why the
//! others wait, two tasks' `owns` overlapping, and a spec's `Status` line as a stage for Import
//! Specs.
//!
//! The app's runner gathers what it knows (the board's order, which tasks hold a slot) into
//! [`Candidate`]s and asks [`plan`]; it decides nothing else here.

use std::collections::HashSet;
use std::path::Path;

use crate::format::Stage;
use crate::{Config, Result, format_number, number_of, slug_of};

/// Why a task that could run waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Every slot is taken: the limit.
    Limit(usize),
    /// A task in its `after` is not done.
    After(u32),
    /// A running task owns a path that overlaps one of its own: that task and the path.
    Owns(u32, String),
}

impl Wait {
    /// What a card says, in English: "queued · limit 2", "waits for 053",
    /// "waits for 050 (crates/glint-editor/)".
    pub fn text(&self) -> String {
        match self {
            Wait::Limit(limit) => format!("queued · limit {limit}"),
            Wait::After(number) => format!("waits for {}", format_number(*number)),
            Wait::Owns(number, path) => format!("waits for {} ({path})", format_number(*number)),
        }
    }
}

/// What the runner does with a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Take it now.
    Start,
    /// It would run, but waits.
    Queued(Wait),
}

/// A task as the runner sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    /// Its number.
    pub number: u32,
    /// Its stage.
    pub stage: Stage,
    /// `ready`.
    pub ready: bool,
    /// `autostart`.
    pub autostart: bool,
    /// `after`.
    pub after: Vec<u32>,
    /// `owns`.
    pub owns: Vec<String>,
    /// Its branch is already in its base (the work is merged).
    pub merged: bool,
    /// A chat of the task is open (one the runner made, or one linked to it): no new one is
    /// started for it.
    pub live_chat: bool,
    /// It holds a slot: its runner-made chat works or waits for the person, and the task has
    /// not reached a gate.
    pub holds_slot: bool,
}

impl Candidate {
    /// Whether the runner would take it, slots and order aside: in Plan with no plan ready,
    /// or In Progress and not merged; autostart on; no chat of its own open.
    pub fn runnable(&self) -> bool {
        let stage_wants = match self.stage {
            Stage::Plan => !self.ready,
            Stage::InProgress => !self.merged,
            _ => false,
        };
        stage_wants && self.autostart && !self.live_chat && !self.holds_slot
    }
}

/// Which of `candidates` (in the board's order) start now, and why each other runnable one
/// waits, with `limit` slots and `done` the numbers of the tasks that are done. A task
/// without `owns` overlaps nothing.
pub fn plan(candidates: &[Candidate], done: &HashSet<u32>, limit: usize) -> Vec<(u32, Decision)> {
    let limit = limit.max(1);
    // The tasks that run, and those this pass starts: their `owns` keep others waiting.
    let mut running: Vec<&Candidate> = candidates.iter().filter(|c| c.holds_slot).collect();
    let mut out = Vec::new();
    for candidate in candidates.iter().filter(|c| c.runnable()) {
        if let Some(after) = candidate.after.iter().find(|n| !done.contains(n)) {
            out.push((candidate.number, Decision::Queued(Wait::After(*after))));
            continue;
        }
        let overlap = running.iter().find_map(|other| {
            (other.number != candidate.number)
                .then(|| overlap(&other.owns, &candidate.owns))
                .flatten()
                .map(|path| (other.number, path))
        });
        if let Some((number, path)) = overlap {
            out.push((candidate.number, Decision::Queued(Wait::Owns(number, path))));
            continue;
        }
        if running.len() >= limit {
            out.push((candidate.number, Decision::Queued(Wait::Limit(limit))));
            continue;
        }
        running.push(candidate);
        out.push((candidate.number, Decision::Start));
    }
    out
}

/// The first path of `a` that overlaps a path of `b`: one is the other or a folder above it,
/// by whole path parts (`crates/glint-editor/` and `crates/glint-editor/src/` overlap,
/// `crates/glint-edit` and `crates/glint-editor` do not). `None` when either list is empty.
pub fn overlap(a: &[String], b: &[String]) -> Option<String> {
    for left in a {
        let l = parts(left);
        if l.is_empty() {
            continue;
        }
        for right in b {
            let r = parts(right);
            if r.is_empty() {
                continue;
            }
            let n = l.len().min(r.len());
            if l[..n] == r[..n] {
                return Some(left.clone());
            }
        }
    }
    None
}

fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

/// A spec's status, from its `- **Status:** …` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecStatus {
    /// `draft`.
    Draft,
    /// `approved`.
    Approved,
    /// `in progress`.
    InProgress,
    /// `done`.
    Done,
}

impl SpecStatus {
    /// The status a spec's text gives, from its first `- **Status:**` line: the first word
    /// that names one (`approved (the owner, 2026-12-14)` → approved). `None` without one.
    pub fn of(text: &str) -> Option<SpecStatus> {
        let line = text
            .lines()
            .find_map(|line| line.trim_start().strip_prefix("- **Status:**"))?;
        let value = line.trim().to_ascii_lowercase();
        if value.starts_with("in progress") || value.starts_with("in-progress") {
            Some(SpecStatus::InProgress)
        } else if value.starts_with("draft") {
            Some(SpecStatus::Draft)
        } else if value.starts_with("approved") {
            Some(SpecStatus::Approved)
        } else if value.starts_with("done") {
            Some(SpecStatus::Done)
        } else {
            None
        }
    }

    /// The stage and `ready` of a task made from a spec with this status: a draft waits for
    /// approval in Plan, an approved one or one in progress goes to In Progress. `None` for
    /// a done spec: it gets no task.
    pub fn stage(self) -> Option<(Stage, bool)> {
        match self {
            SpecStatus::Draft => Some((Stage::Plan, true)),
            SpecStatus::Approved | SpecStatus::InProgress => Some((Stage::InProgress, false)),
            SpecStatus::Done => None,
        }
    }
}

/// What Import Specs did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// The tasks made, by number.
    pub made: Vec<u32>,
    /// Specs that are not done but already have a task.
    pub skipped: usize,
}

/// Makes a task in `project`'s main checkout for every spec in `config.also_numbered` whose
/// status is not done and whose number has no task yet (`existing`): its title from the
/// `# NNN — Title` line, `spec:` its path, `autostart: false`, and the stage of its status.
pub fn import_specs(project: &Path, config: &Config, existing: &HashSet<u32>) -> Result<Imported> {
    let mut imported = Imported::default();
    let mut specs = Vec::new();
    for folder in &config.also_numbered {
        let Ok(entries) = std::fs::read_dir(project.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".md") || !entry.path().is_file() {
                continue;
            }
            if let Some(number) = number_of(&name) {
                specs.push((number, folder.join(&name), name));
            }
        }
    }
    specs.sort();
    let tasks = project.join(&config.folder);
    // The folder's README comes with a project's first task, as New Task writes it.
    let first = crate::index::disk_tasks(project, config).is_empty();
    for (number, relative, name) in specs {
        let Ok(text) = std::fs::read_to_string(project.join(&relative)) else {
            continue;
        };
        let Some((stage, ready)) = SpecStatus::of(&text).and_then(SpecStatus::stage) else {
            continue;
        };
        if existing.contains(&number) || imported.made.contains(&number) {
            imported.skipped += 1;
            continue;
        }
        let slug = slug_of(name.trim_end_matches(".md"));
        let folder = tasks.join(format!("{}-{slug}", format_number(number)));
        if folder.exists() {
            imported.skipped += 1;
            continue;
        }
        std::fs::create_dir_all(&folder)?;
        let title = spec_title(&text).unwrap_or_else(|| slug.replace('-', " "));
        crate::json::create_in(
            &folder,
            number,
            &task_text(stage, ready, &crate::git_path(&relative), &title),
            None,
            Some(project),
        )?;
        imported.made.push(number);
    }
    if first && !imported.made.is_empty() {
        crate::ensure_readme(project, config)?;
    }
    Ok(imported)
}

/// The title of a spec: its `# NNN — Title` line without the number.
pub fn spec_title(text: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.strip_prefix("# "))?.trim();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].trim_start();
    let rest = rest
        .strip_prefix('—')
        .or_else(|| rest.strip_prefix('-'))
        .or_else(|| rest.strip_prefix(':'))
        .unwrap_or(rest)
        .trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

fn task_text(stage: Stage, ready: bool, spec: &str, title: &str) -> String {
    use crate::format::{FieldValue, set_field};
    let mut text = format!(
        "---\nstage: {}\nautostart: false\ncreated: {}\n---\n# {title}\n",
        stage.as_str(),
        crate::format::today()
    );
    if ready {
        text = set_field(&text, "ready", &FieldValue::Bool(true));
    }
    set_field(&text, "spec", &FieldValue::Text(spec.to_owned()))
}
