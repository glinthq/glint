//! Git: Clone.

use gpui_kit::TestAppContext;

use crate::common::{Project, click, keys, notification, options, run, said, typed, until, window};

/// The welcome page's button asks for a URL, then for a folder, the first time. What git cannot
/// clone says why in git's words, opens nothing and leaves nothing. The next clone goes into the
/// same folder and opens in this window.
#[gpui_kit::test]
fn clone_says_why_it_failed_or_opens_the_clone(cx: &mut TestAppContext) {
    // git runs on a thread of its own.
    cx.executor().allow_parking();
    let disk = Project::new(&[
        ("upstream/README.md", "# cloned\n"),
        ("projects/other.txt", ""),
    ]);
    disk.git(&["init", "-q", "upstream"]);
    disk.git(&["-C", "upstream", "add", "-A"]);
    disk.git(&["-C", "upstream", "commit", "-q", "-m", "first"]);
    let (workspace, cx) = window(None, options(), cx);
    assert!(cx.debug_bounds("soon-tag").is_none(), "it is built");
    click(("welcome-action", 1_usize), cx);
    typed(&disk.path("missing").display().to_string(), cx);
    keys("enter", cx);
    let projects = disk.path("projects");
    let folder = projects.clone();
    cx.simulate_path_prompt_response(move |asked| {
        assert!(asked.directories && !asked.files && !asked.multiple);
        Some(vec![folder])
    });
    let failed = "Could not clone missing";
    until(cx, "git's answer", |cx| said(&workspace, cx) == [failed]);
    let why = notification(failed, &workspace, cx).message;
    assert!(
        why.as_ref().is_some_and(|why| why.starts_with("fatal: ")),
        "{why:?}"
    );
    assert_eq!(cx.update(|_, cx| workspace.read(cx).root(cx)), None);
    assert!(!projects.join("missing").exists());

    run("git.clone", &workspace, cx);
    typed(&disk.path("upstream").display().to_string(), cx);
    keys("enter", cx);
    assert!(!cx.did_prompt_for_paths(), "the folder is known");
    let clone = Some(projects.join("upstream"));
    until(cx, "the clone opens", |cx| {
        cx.update(|_, cx| workspace.read(cx).root(cx)) == clone
    });
    // The person's own git setup applies to a clone, line ends included.
    assert_eq!(
        disk.read("projects/upstream/README.md").trim_end(),
        "# cloned"
    );
    let said = said(&workspace, cx);
    assert!(
        !said.iter().any(|title| title.starts_with("Cloning")),
        "{said:?}"
    );
}
