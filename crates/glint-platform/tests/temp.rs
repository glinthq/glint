//! `glint_platform::temp`, and the rule it comes with: no temporary folder under
//! `crates/` is named by the process id alone: two test runs at once could share one.

use crate::common;

use glint_platform::temp::run_dir;

/// A name is one folder all through a run, and never the one that the process id alone names: an
/// earlier process with the same id may have left something there.
#[test]
fn a_run_has_folders_of_its_own() {
    let name = "glint-platform-temp-test";
    let ours = run_dir(name);
    assert_eq!(run_dir(name), ours);
    assert_ne!(run_dir("glint-platform-temp-other"), ours);
    assert_eq!(ours.parent(), Some(std::env::temp_dir().as_path()));
    assert!(!ours.exists(), "a path, nothing made");
    let file = ours.file_name().and_then(|n| n.to_str()).expect("a name");
    let mark = file
        .strip_prefix(&format!("{name}-{}-", process_id()))
        .expect("the id, then the run's mark");
    let digits = mark.bytes().all(|b| b.is_ascii_digit());
    assert!(!mark.is_empty() && digits, "{file}");
}

/// The process id, through a function: this file's own statements must not name a
/// temporary folder with it, or the rule below would find them.
fn process_id() -> u32 {
    std::process::id()
}

/// Every statement under `crates/` that names a path in the temporary folder with the
/// process id (`std::env::temp_dir` and `std::process::id` in one statement): a later
/// process with the same id finds that folder, with what an earlier run left in it.
/// `glint_platform::temp::run_dir` names one of this run alone.
#[test]
fn no_temporary_folder_is_named_by_the_process_id_alone() {
    let root = common::repository_root();
    let ours = root.join("crates/glint-platform/src/temp.rs");
    let mut found = Vec::new();
    for file in common::rust_files(&root.join("crates")) {
        if file == ours {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (at, _) in text.match_indices("process::id()") {
            let statement = statement_before(&text, at);
            // The name built in one statement and joined to the temporary folder in one
            // of the next (`let unique = format!(…); temp_dir().join(unique)`) too.
            let joined_later = binding(statement).is_some_and(|name| {
                let after = statements_after(&text, at, 3);
                after.contains("temp_dir()") && after.contains(name)
            });
            if statement.contains("temp_dir()") || joined_later {
                let line = text[..at].matches('\n').count() + 1;
                let shown = file.strip_prefix(&root).unwrap_or(&file).display();
                found.push(format!("{shown}:{line}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "temporary folders named by the process id alone (an earlier run's can still be \
         there): use glint_platform::temp::run_dir (a crate without glint-platform \
         includes crates/glint-platform/src/temp.rs by its path):\n{}",
        found.join("\n")
    );
}

/// The statement `at` is in, from its start to `at`: back to the last `;`, or to the
/// last line that opened or closed a block.
fn statement_before(text: &str, at: usize) -> &str {
    let before = &text[..at];
    let start = [";", "{\n", "}\n"]
        .iter()
        .filter_map(|end| before.rfind(end).map(|i| i + end.len()))
        .max()
        .unwrap_or(0);
    &before[start..]
}

/// The name a `let` statement binds (`let unique = …` gives `unique`).
fn binding(statement: &str) -> Option<&str> {
    let rest = statement.trim_start().strip_prefix("let ")?;
    let rest = rest.strip_prefix("mut ").unwrap_or(rest);
    let name = rest
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()?;
    (!name.is_empty()).then_some(name)
}

/// The text from `at` to the end of the `count`th statement after the one `at` is in.
fn statements_after(text: &str, at: usize, count: usize) -> &str {
    let after = &text[at..];
    let end = after
        .match_indices(';')
        .nth(count)
        .map_or(after.len(), |(i, _)| i);
    &after[..end]
}
