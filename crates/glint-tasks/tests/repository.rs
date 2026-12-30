//! What this repository's own `.glint/settings.json` tells the agents that work on Glint in Glint.

use std::collections::BTreeMap;
use std::path::PathBuf;

use glint_tasks::number_of;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn settings() -> serde_json::Value {
    let text = std::fs::read_to_string(root().join(".glint/settings.json")).expect("settings");
    // JSON with comments: whole-line comments only, as the file has them.
    let json: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&json).expect("the settings' JSON")
}

/// Two specs written at once in two branches must not both be number 131. A checkout without
/// specs has nothing to check.
#[test]
fn no_number_is_used_twice() {
    let settings = settings();
    assert_eq!(settings["glint.work.alsoNumbered"][0], "docs/specs");
    let Ok(specs) = std::fs::read_dir(root().join("docs/specs")) else {
        return;
    };
    let mut used: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for spec in specs {
        let name = spec.expect("a spec").file_name();
        let name = name.to_string_lossy().into_owned();
        if let Some(number) = number_of(&name) {
            used.entry(number).or_default().push(name);
        }
    }
    used.retain(|_, names| names.len() > 1);
    assert!(used.is_empty(), "numbers used twice: {used:?}");
}

/// The prompts start with a skill of this repository and what it works on, and the lessons are a
/// file of it.
#[test]
fn this_repositorys_settings_name_what_exists() {
    let settings = settings();
    for (key, skill, given) in [
        ("glint.work.planPrompt", "spec", "for task {number}"),
        ("glint.work.buildPrompt", "implement", "{spec}"),
    ] {
        let prompt = settings[key].as_str().expect(key);
        let call = format!("/{skill} {given}");
        assert!(prompt.starts_with(&call), "{key}: {prompt}");
        let skill = format!(".claude/skills/{skill}/SKILL.md");
        assert!(root().join(&skill).is_file(), "{key} calls {skill}");
    }
    let lessons = settings["glint.work.lessons"].as_str().expect("lessons");
    assert!(root().join(lessons).is_file(), "{lessons}");
}
