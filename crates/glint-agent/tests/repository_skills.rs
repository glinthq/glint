//! The skills this repository's prompts call are there for every agent.

use std::path::Path;

/// The plan and build prompts call `/spec` and `/implement`
/// (`glint-tasks/tests/repository.rs::this_repositorys_settings_name_what_exists`): Glint finds both, and
/// `/implement`, which asks for subagents, says what an agent without them does.
#[test]
fn this_repositorys_prompts_call_skills_that_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the repository's root");
    let skills = glint_agent::skills::read(root, None, true);
    for (name, says) in [("spec", ""), ("implement", "Without subagents")] {
        let skill = glint_agent::skills::find(&skills, name).expect(name);
        assert!(!skill.description.is_empty(), "{name}");
        let call = format!("/{name} docs/specs/123-x.md. Read the lessons first.");
        let (_, arguments) = glint_agent::skills::called(&call).expect("a call");
        let sent = skill.message(&call, arguments, true);
        assert!(sent.contains("docs/specs/123-x.md"), "{sent}");
        assert!(!sent.contains("$ARGUMENTS"), "{sent}");
        assert!(sent.contains(says), "{sent}");
    }
}
