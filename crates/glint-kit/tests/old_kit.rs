//! gpui-component is gone: neither the kit nor any other file names something of it, and what was
//! ported from it says so.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What the kit took from gpui-component.
const PORTED: [&str; 8] = [
    "menu.rs",
    "dropdown_menu.rs",
    "context_menu.rs",
    "menubar.rs",
    "typing.rs",
    "message_scroller.rs",
    "shimmer.rs",
    "window_frame.rs",
];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The Rust files under `folder`, named from the repository with `/`.
fn rust_files(folder: &Path, found: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path
                .strip_prefix(repository())
                .expect("in the repository")
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            found.insert(name, read(&path));
        }
    }
}

/// What a source uses of gpui-component: the first name after `component::`, for each way to write
/// the path (`gpui_kit::component::button`, `gpui_kit::{component::{Sizable, button}, px}`, under a
/// crate's other name `gpui`), and `component` for the module itself.
fn used(source: &str) -> BTreeSet<String> {
    let code = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    let mut found = BTreeSet::new();
    for root in ["gpui_kit::", "gpui::"] {
        for (at, _) in code.match_indices(root) {
            // Not the end of a longer name.
            if code[..at].ends_with(is_of_a_name) {
                continue;
            }
            for name in tops(&code[at + root.len()..]) {
                if let Some(rest) = name.strip_prefix("component")
                    && !rest.starts_with(is_of_a_name)
                {
                    match rest.strip_prefix("::") {
                        Some(rest) => found.extend(tops(rest).into_iter().map(first_name)),
                        None => _ = found.insert("component".to_owned()),
                    }
                }
            }
        }
    }
    for (at, root) in code.match_indices("gpui_component") {
        found.extend(match code[at + root.len()..].strip_prefix("::") {
            Some(rest) => tops(rest).into_iter().map(first_name).collect(),
            None => vec!["component".to_owned()],
        });
    }
    found
}

fn is_of_a_name(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// The name a path starts with.
fn first_name(path: &str) -> String {
    path.chars().take_while(|c| is_of_a_name(*c)).collect()
}

/// The paths a `use` goes on with: those in the braces it opens, or the one it is.
fn tops(rest: &str) -> Vec<&str> {
    let Some(inside) = rest.strip_prefix('{') else {
        return vec![rest];
    };
    let (mut paths, mut depth, mut start) = (Vec::new(), 0, 0);
    for (at, letter) in inside.char_indices() {
        match letter {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            ',' | '}' if depth == 0 => {
                paths.push(inside[start..at].trim());
                start = at + 1;
                if letter == '}' {
                    break;
                }
            }
            _ => {}
        }
    }
    paths.retain(|path| !path.is_empty());
    paths
}

/// The reading itself: every way to write the path, and what only looks like it.
#[test]
fn the_reader_finds_every_way_to_name_it() {
    for (source, expected) in [
        ("use gpui_kit::component::menu::PopupMenu;", vec!["menu"]),
        (
            "use gpui_kit::component::{\n    ActiveTheme as _,\n    button::{Button, ButtonVariants},\n};",
            vec!["ActiveTheme", "button"],
        ),
        (
            "use gpui_kit::{component::button::Button, px};",
            vec!["button"],
        ),
        (
            "use gpui_kit::{\n    App,\n    component::{Sizable, input::Input},\n};",
            vec!["Sizable", "input"],
        ),
        (
            "let b = gpui::component::button::Button::new(1);",
            vec!["button"],
        ),
        ("use gpui_kit::component;", vec!["component"]),
        ("use gpui_component::tag::Tag;", vec!["tag"]),
        ("// gpui_kit::component::menu", vec![]),
        ("use gpui_kit::{App, components, px};", vec![]),
        ("use glint_kit::menu::PopupMenu;", vec![]),
    ] {
        let found = used(source);
        let found: Vec<_> = found.iter().map(String::as_str).collect();
        assert_eq!(found, expected, "{source}");
    }
}

#[test]
fn the_kit_stands_on_gpui_base() {
    let mut files = BTreeMap::new();
    rust_files(&repository().join("crates/glint-kit/src"), &mut files);
    assert!(!files.is_empty(), "the kit has sources");
    let wrong: Vec<_> = files
        .iter()
        .filter(|(_, source)| !used(source).is_empty())
        .map(|(name, _)| name)
        .collect();
    assert!(
        wrong.is_empty(),
        "gpui-component is what the kit replaces: {wrong:?}"
    );
}

/// It shrank to nothing in stage 6, and `deny.toml` keeps the crate out of the build. This says what
/// to take instead.
#[test]
fn the_old_kit_only_shrinks() {
    let mut files = BTreeMap::new();
    rust_files(&repository().join("crates"), &mut files);
    // This file names what it looks for.
    files.retain(|name, _| !name.starts_with("crates/glint-kit/tests/"));
    let found: Vec<_> = files
        .iter()
        .flat_map(|(name, source)| {
            used(source)
                .into_iter()
                .map(move |part| format!("{name}: {part}"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "gpui-component is gone: take the component from `glint_kit`:\n{}",
        found.join("\n")
    );
}

#[test]
fn what_is_ported_says_so() {
    let notice = read(&repository().join("NOTICE"));
    let source = repository().join("crates/glint-kit/src");
    for file in PORTED {
        let text = read(&source.join(file));
        let top: String = text
            .lines()
            .take_while(|line| line.starts_with("//!"))
            .collect();
        for word in ["Ported from gpui-component", "Apache-2.0", "Longbridge"] {
            assert!(top.contains(word), "{file} does not say at its top: {word}");
        }
        assert!(notice.contains(file), "NOTICE does not name {file}");
    }
    // The other files say where they are from too, once they are.
    for entry in std::fs::read_dir(&source).expect("src") {
        let path = entry.expect("a file").path();
        let name = path.file_name().expect("a name").to_string_lossy();
        assert_eq!(
            read(&path).contains("Ported from gpui-component"),
            PORTED.contains(&&*name),
            "{name}: PORTED lists what is ported"
        );
    }
    for word in ["shadcn/ui", "gpui-component", "Longbridge"] {
        assert!(notice.contains(word), "NOTICE does not name {word}");
    }
    assert!(
        repository().join("assets/licences/shadcn-ui.txt").exists(),
        "shadcn's licence goes with a release"
    );
}
