//! Who works on a task at each stage, what its reviewer found, and the lessons its branch adds.
//!
//! - [`Role`]: the planner, the builder and the reviewer, each an agent id in `task.md`
//!   (`planner:`, `builder:`, `reviewer:`), with the project's defaults behind them
//!   ([`agent_for`]).
//! - [`findings`]: the `## Review` section the reviewer writes, one `- fixed: …` or
//!   `- open: …` line per finding.
//! - [`lessons_added`]: the lines a task's branch adds to the project's lessons file, which
//!   the owner sees before the merge.

use std::path::Path;

use glint_project::git::{GitOptions, Repository};

use crate::format::{Fields, TaskFile};
use crate::{Result, git_path};

/// `glint.work.lessons` when it is not set: the lessons file, from the project's root.
pub const DEFAULT_LESSONS: &str = ".glint/tasks/LESSONS.md";

/// The lessons file of earlier versions, beside tasks kept in `tasks/`.
pub const LEGACY_LESSONS: &str = "tasks/LESSONS.md";

/// The heading of the section the reviewer writes its findings in.
pub const REVIEW_HEADING: &str = "Review";

/// One of a task's three roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Researches and writes the plan (Plan).
    Plan,
    /// Builds (In Progress).
    Build,
    /// Reviews (Review).
    Review,
}

impl Role {
    /// The three, in the order a task meets them.
    pub const ALL: [Role; 3] = [Role::Plan, Role::Build, Role::Review];

    /// The front matter key that names its agent.
    pub fn key(self) -> &'static str {
        match self {
            Role::Plan => "planner",
            Role::Build => "builder",
            Role::Review => "reviewer",
        }
    }

    /// The agent `task.md` names for this role itself, with `agent:` standing in for the
    /// planner and the builder of a task that names no role. `None`: the project's choice.
    pub fn named(self, fields: &Fields) -> Option<&str> {
        let own = match self {
            Role::Plan => fields.planner.as_deref(),
            Role::Build => fields.builder.as_deref(),
            Role::Review => fields.reviewer.as_deref(),
        };
        let fallback = match self {
            Role::Plan | Role::Build => fields.agent.as_deref(),
            Role::Review => None,
        };
        own.or(fallback).map(str::trim).filter(|id| !id.is_empty())
    }
}

/// The project's choice of agent for each role: `glint.work.planAgent`, `buildAgent` and
/// `reviewAgent` (empty: none), and `glint.agent.defaultAgent` behind them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleDefaults {
    /// `glint.work.planAgent`.
    pub plan: String,
    /// `glint.work.buildAgent`.
    pub build: String,
    /// `glint.work.reviewAgent`.
    pub review: String,
    /// `glint.agent.defaultAgent`.
    pub default: String,
}

impl RoleDefaults {
    /// The project's agent for `role`: its own key, else the default agent.
    pub fn of(&self, role: Role) -> &str {
        let own = match role {
            Role::Plan => &self.plan,
            Role::Build => &self.build,
            Role::Review => &self.review,
        };
        let own = own.trim();
        if own.is_empty() {
            self.default.trim()
        } else {
            own
        }
    }
}

/// The agent of `role` for a task with `fields`: its own key, then `agent:` (plan and build
/// only), then the project's key for the role, then the default agent.
pub fn agent_for(fields: &Fields, role: Role, defaults: &RoleDefaults) -> String {
    role.named(fields)
        .unwrap_or_else(|| defaults.of(role))
        .to_owned()
}

/// Where a finding of the reviewer stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingState {
    /// `- fixed: …`: fixed (by the reviewer, or by the builder after a send-back).
    Fixed,
    /// `- open: …`: waits for the builder.
    Open,
    /// `- owner: …`: open, but only the owner can close it (it needs a token, a stand or QA): the
    /// reviewer does not send the task back for it.
    OwnerOnly,
    /// `- moved: …`: the owner moved it to a task of its own.
    Moved,
}

/// One line of `## Review`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Fixed or open.
    pub state: FindingState,
    /// What it says after `fixed:` or `open:`.
    pub text: String,
}

/// The findings of `## Review`, in file order. Lines that are not `fixed:`, `open:`,
/// `owner:` or `moved:` are left out.
pub fn findings(file: &TaskFile) -> Vec<Finding> {
    let Some(section) = file
        .sections
        .iter()
        .find(|s| s.heading.trim().eq_ignore_ascii_case(REVIEW_HEADING))
    else {
        return Vec::new();
    };
    section
        .body
        .lines()
        .filter_map(|line| {
            let item = line.trim().strip_prefix(['-', '*'])?.trim();
            let (word, rest) = item.split_once(':')?;
            let state = match word.trim().to_ascii_lowercase().as_str() {
                "fixed" => FindingState::Fixed,
                "open" => FindingState::Open,
                "owner" => FindingState::OwnerOnly,
                "moved" => FindingState::Moved,
                _ => return None,
            };
            Some(Finding {
                state,
                text: rest.trim().to_owned(),
            })
        })
        .collect()
}

/// The heading of the plan's steps in `task.md`.
pub const STEPS_HEADING: &str = "Steps";

/// One step of the plan: a `- [ ] …` or `- [x] …` line of `## Steps`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The builder ticked it.
    pub done: bool,
    /// What it says after the box.
    pub text: String,
}

/// The plan's steps, `## Steps`, in file order: the planner lists them as `- [ ] …`, the builder
/// ticks each `- [x]` as it finishes it. Other lines are left out.
pub fn steps(file: &TaskFile) -> Vec<Step> {
    let Some(section) = file
        .sections
        .iter()
        .find(|s| s.heading.trim().eq_ignore_ascii_case(STEPS_HEADING))
    else {
        return Vec::new();
    };
    section
        .body
        .lines()
        .filter_map(|line| {
            let item = line.trim().strip_prefix(['-', '*', '+'])?.trim_start();
            let rest = item.strip_prefix('[')?;
            let (mark, text) = rest.split_once(']')?;
            let done = match mark.trim() {
                "" => false,
                "x" | "X" => true,
                _ => return None,
            };
            let text = text.trim();
            (!text.is_empty()).then(|| Step {
                done,
                text: text.to_owned(),
            })
        })
        .collect()
}

/// `text` (a whole `task.md`) with the `## Review` line of the open finding `finding` (an `open:`
/// or `owner:` line) rewritten as `- moved: <finding> (task <to>)`: the owner moved it to a task of
/// its own. Text without that line comes back as it was.
pub fn move_finding(text: &str, finding: &str, to: u32) -> String {
    let mut in_review = false;
    let mut done = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let ending = &line[body.len()..];
        if let Some(heading) = body.strip_prefix("## ") {
            in_review = heading.trim().eq_ignore_ascii_case(REVIEW_HEADING);
        } else if in_review && !done {
            let open = body
                .trim()
                .strip_prefix(['-', '*'])
                .and_then(|item| item.trim().split_once(':'))
                .is_some_and(|(word, rest)| {
                    matches!(word.trim().to_ascii_lowercase().as_str(), "open" | "owner")
                        && rest.trim() == finding.trim()
                });
            if open {
                done = true;
                out.push(format!(
                    "- moved: {} (task {}){ending}",
                    finding.trim(),
                    crate::format_number(to)
                ));
                continue;
            }
        }
        out.push(line.to_owned());
    }
    out.concat()
}

/// Keep (`keep`) or Skip a lesson the work in `checkout` adds to the lessons file `lessons`. Skip
/// takes the line `line` out of the file; either way the file is committed on the task's branch
/// when it differs from the branch's last commit, so the merge brings what the owner kept and
/// nothing they skipped.
pub fn settle_lesson(
    checkout: &Path,
    lessons: &Path,
    line: &str,
    keep: bool,
    git: &GitOptions,
) -> Result<()> {
    // Keep All and quick clicks settle several lines at once: each read-change-commit of the
    // file runs alone, or one would write over another and two commits would race for the index.
    static SETTLING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = SETTLING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = checkout.join(lessons);
    if !keep {
        let text = std::fs::read_to_string(&path)?;
        let mut removed = false;
        let kept: Vec<&str> = text
            .split_inclusive('\n')
            .filter(|l| {
                let same = !removed && l.trim_end() == line.trim_end();
                removed |= same;
                !same
            })
            .collect();
        if removed {
            std::fs::write(&path, kept.concat())?;
        }
    }
    let Some(repo) = Repository::discover_with(checkout, git.clone())? else {
        return Ok(());
    };
    let named = match path.strip_prefix(repo.work_dir()) {
        Ok(inside) => git_path(inside),
        Err(_) => {
            let real = std::fs::canonicalize(&path)?;
            let root = std::fs::canonicalize(repo.work_dir())?;
            real.strip_prefix(root)
                .map_or_else(|_| git_path(lessons), git_path)
        }
    };
    // Nothing to commit when the file is as the branch has it (a lesson already committed).
    let tracked = repo
        .run(["ls-files", "--error-unmatch", "--", &named])
        .is_ok();
    let same = tracked && repo.run(["diff", "--quiet", "HEAD", "--", &named]).is_ok();
    if same {
        return Ok(());
    }
    if !tracked {
        repo.run(["add", "--", &named])?;
    }
    let message = if keep {
        "Lessons: keep a lesson"
    } else {
        "Lessons: skip a lesson"
    };
    crate::index::commit_only(&repo, message, &[named])
}

/// The lines the work in `checkout` adds to the lessons file `lessons` (a path from the
/// project's root, which is `checkout`) since it left `base`: committed or not, in file
/// order, without blank ones. A file the base does not have counts whole.
pub fn lessons_added(
    checkout: &Path,
    lessons: &Path,
    base: &str,
    git: &GitOptions,
) -> Result<Vec<String>> {
    let path = checkout.join(lessons);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let Some(repo) = Repository::discover_with(checkout, git.clone())? else {
        return Ok(Vec::new());
    };
    let text = |out: Vec<u8>| String::from_utf8_lossy(&out).into_owned();
    let fork = text(repo.run(["merge-base", base, "HEAD"])?)
        .trim()
        .to_owned();
    // The file as the repository names it: git runs at the repository's root, and the
    // project may be a folder inside it.
    let named = match path.strip_prefix(repo.work_dir()) {
        Ok(inside) => git_path(inside),
        Err(_) => {
            let real = std::fs::canonicalize(&path)?;
            let root = std::fs::canonicalize(repo.work_dir())?;
            real.strip_prefix(root)
                .map_or_else(|_| git_path(lessons), git_path)
        }
    };
    let at_base = repo
        .run(["cat-file", "-e", &format!("{fork}:{named}")])
        .is_ok();
    if !at_base {
        let whole = std::fs::read_to_string(&path)?;
        return Ok(whole
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect());
    }
    let diff = text(repo.run([
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-U0",
        &fork,
        "--",
        &named,
    ])?);
    Ok(diff
        .lines()
        .filter(|l| !l.starts_with("+++"))
        .filter_map(|l| l.strip_prefix('+'))
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_read() {
        let file = TaskFile::parse(
            "# T\n\n## Steps\n\n- [x] Parse the file\n- [ ] Draw the list\n* [X] Upper case\n- a note\n- [?] odd\n- [ ]\n",
        );
        let all = steps(&file);
        let read: Vec<(bool, &str)> = all.iter().map(|s| (s.done, s.text.as_str())).collect();
        assert_eq!(
            read,
            [
                (true, "Parse the file"),
                (false, "Draw the list"),
                (true, "Upper case")
            ]
        );
        assert!(steps(&TaskFile::parse("# T\n")).is_empty());
    }

    #[test]
    fn findings_are_read() {
        let file = TaskFile::parse(
            "# T\n\n## Review\n\n- fixed: the empty case panicked\n- open: no test for Windows paths\n- a note\n* Open: two\n\n## Decisions\n\n- x\n",
        );
        assert_eq!(
            findings(&file),
            vec![
                Finding {
                    state: FindingState::Fixed,
                    text: "the empty case panicked".into()
                },
                Finding {
                    state: FindingState::Open,
                    text: "no test for Windows paths".into()
                },
                Finding {
                    state: FindingState::Open,
                    text: "two".into()
                },
            ]
        );
        assert!(findings(&TaskFile::parse("# T\n")).is_empty());
    }
}
