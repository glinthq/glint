//! Every scene, one file per group of them.
//!
//! A new scene goes into the file of what it shows; its name goes into that file's `LIGHT` too
//! when it is worth a picture in the light theme.

use crate::demo::Demo;
use crate::scene::Scene;

mod agents;
mod chat;
mod chat_tools;
mod child_chats;
mod codex_commands;
mod copies;
mod editable_views;
mod editor;
mod extension_panels;
mod extensions;
mod file_views;
mod files;
mod git;
mod github;
mod goal;
mod language;
mod machine_chats;
mod machines;
mod mcp;
mod panels;
mod popups;
mod preview;
mod side_question;
mod start;
mod store;
mod themes;
mod tools;
mod updates;
mod usage;
mod window;
mod work;
mod worktrees;
mod youtrack;

/// The scenes of each file drawn in the light theme too.
const LIGHT: &[&[&str]] = &[
    start::LIGHT,
    window::LIGHT,
    popups::LIGHT,
    files::LIGHT,
    editable_views::LIGHT,
    file_views::LIGHT,
    chat::LIGHT,
    agents::LIGHT,
    tools::LIGHT,
    updates::LIGHT,
    themes::LIGHT,
    language::LIGHT,
    work::LIGHT,
    machines::LIGHT,
    machine_chats::LIGHT,
    git::LIGHT,
    editor::LIGHT,
    worktrees::LIGHT,
    youtrack::LIGHT,
    extension_panels::LIGHT,
    extensions::LIGHT,
    side_question::LIGHT,
    goal::LIGHT,
    store::LIGHT,
    mcp::LIGHT,
    usage::LIGHT,
    preview::LIGHT,
    chat_tools::LIGHT,
    child_chats::LIGHT,
    codex_commands::LIGHT,
    copies::LIGHT,
];

/// Every scene, in the order they are drawn. No picture depends on the order: the demo project
/// they share is made anew after a scene that changed it (`demo::Project`).
pub(crate) fn all(demo: &Demo) -> Vec<Scene> {
    let mut scenes = Vec::new();
    scenes.extend(start::scenes(demo));
    scenes.extend(window::scenes(demo));
    scenes.extend(popups::scenes(demo));
    scenes.extend(files::scenes(demo));
    scenes.extend(editable_views::scenes());
    scenes.extend(file_views::scenes(demo));
    scenes.extend(chat::scenes(demo));
    scenes.extend(agents::scenes(demo));
    scenes.extend(tools::scenes(demo));
    scenes.extend(updates::scenes(demo));
    scenes.extend(themes::scenes(demo));
    scenes.extend(language::scenes(demo));
    scenes.extend(work::scenes(demo));
    scenes.extend(machines::scenes(demo));
    scenes.extend(machine_chats::scenes(demo));
    scenes.extend(git::scenes(demo));
    scenes.extend(editor::scenes(demo));
    scenes.extend(worktrees::scenes(demo));
    scenes.extend(github::scenes(demo));
    scenes.extend(youtrack::scenes(demo));
    scenes.extend(extensions::scenes(demo));
    scenes.extend(extension_panels::scenes(demo));
    scenes.extend(side_question::scenes(demo));
    scenes.extend(goal::scenes(demo));
    scenes.extend(store::scenes(demo));
    scenes.extend(mcp::scenes(demo));
    scenes.extend(usage::scenes(demo));
    scenes.extend(preview::scenes(demo));
    scenes.extend(chat_tools::scenes(demo));
    scenes.extend(child_chats::scenes(demo));
    scenes.extend(codex_commands::scenes(demo));
    copies::add(&mut scenes, demo);
    scenes.extend(panels::scenes(&scenes));
    scenes
}

/// The name of a scene as Windows or Linux shows it, without the prefix: it follows the scene it
/// copies.
fn without_platform(name: &str) -> &str {
    name.strip_prefix("win-")
        .or_else(|| name.strip_prefix("linux-"))
        .unwrap_or(name)
}

/// Whether scene `name` is drawn in the light theme too: a representative subset is.
pub(crate) fn in_light(name: &str) -> bool {
    let base_name = without_platform(name);
    name.starts_with("style-")
        || base_name.starts_with("narrow-")
        // The field at 320, 390 and 720px in both themes.
        || base_name.starts_with("fit-")
        || base_name.starts_with("github-")
        || base_name.starts_with("ru-")
        || base_name.starts_with("panels-")
        || base_name.starts_with("ui-font-")
        || base_name.starts_with("extension-code-")
        || base_name.starts_with("work-worktree-")
        || base_name.starts_with("work-remove-done-")
        || LIGHT.iter().any(|light| light.contains(&base_name))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;

    /// Every scene's name, with nothing drawn: a scene's steps run only when it is.
    fn names() -> Vec<&'static str> {
        let demo = Demo {
            sandbox: PathBuf::from("sandbox"),
            open_files: Arc::new(|_, _, _| {}),
        };
        all(&demo).into_iter().map(|scene| scene.name).collect()
    }

    #[test]
    fn editable_views_show_each_state_in_both_themes() {
        let all = names();
        for state in ["selected", "resizing", "writing", "stopped"] {
            for prefix in ["", "win-", "linux-", "ru-"] {
                let name = format!("{prefix}editable-view-{state}");
                assert!(all.contains(&name.as_str()) && in_light(&name), "{name}");
            }
        }
    }

    #[test]
    fn editable_tools_show_the_style_menu_and_a_narrow_tab_in_both_themes() {
        let all = names();
        for state in ["tools", "styles", "tools-400"] {
            for prefix in ["", "win-", "linux-", "ru-"] {
                let name = format!("{prefix}editable-view-{state}");
                assert!(all.contains(&name.as_str()) && in_light(&name), "{name}");
            }
        }
    }

    /// Two scenes of one name would write one picture over the other.
    #[test]
    fn every_scene_has_a_name_of_its_own() {
        let mut seen = BTreeSet::new();
        let twice: Vec<_> = names()
            .into_iter()
            .filter(|name| !seen.insert(*name))
            .collect();
        assert_eq!(twice, Vec::<&str>::new());
    }

    /// A name in a `LIGHT` that gives no scene a light picture (a typo, a scene renamed, a `win-`
    /// or `linux-` name, which [`in_light`] looks up without its prefix) would say nothing.
    #[test]
    fn every_name_in_light_draws_a_scene() {
        let looked_up: BTreeSet<_> = names().into_iter().map(without_platform).collect();
        let unknown: Vec<_> = LIGHT
            .iter()
            .flat_map(|light| light.iter())
            .filter(|name| !looked_up.contains(*name))
            .collect();
        assert_eq!(unknown, Vec::<&&str>::new());
    }
}
