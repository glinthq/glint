//! Which language a file is in: the language chosen for it in this session (the
//! language picker), then `files.associations`, then detection by name, extension and
//! `#!` line (glint-syntax).
//!
//! `files.associations` works as in VS Code: `{"*.example": "dotenv", "**/conf/*.cfg":
//! "ini", "Jenkinsfile": "groovy"}`. A pattern without `/` matches the file name; one
//! with `/` matches the whole path (`**` crosses folders, `*` and `?` do not, `{a,b}`
//! picks one). `"plaintext"` turns a language off.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use glint_syntax::LanguageId;
use gpui_kit::{App, Global};

/// VS Code's id for "no language".
pub const PLAIN_TEXT_ID: &str = "plaintext";

/// Per-file choices last for this session. Only ids are kept, so a removed grammar
/// is not held alive by a file the person once opened.
#[derive(Default)]
pub struct LanguageOverrides(HashMap<PathBuf, String>);

impl Global for LanguageOverrides {}

fn choice<'a>(path: &Path, cx: &'a App) -> Option<&'a str> {
    cx.try_global::<LanguageOverrides>()?
        .0
        .get(path)
        .map(String::as_str)
}

fn built_in(id: &str) -> Option<Option<LanguageId>> {
    if id == PLAIN_TEXT_ID {
        Some(None)
    } else {
        LanguageId::from_id(id).map(Some)
    }
}

/// The built-in language chosen for `path` in this session, if one was.
pub fn chosen(path: &Path, cx: &App) -> Option<Option<LanguageId>> {
    built_in(choice(path, cx)?)
}

/// Chooses `language` for `path` (`None` = Plain Text), or forgets the choice
/// (`choice: None`, "Auto Detect").
pub fn choose(path: &Path, choice: Option<Option<LanguageId>>, cx: &mut App) {
    choose_id(
        path,
        choice.map(|l| l.map_or(PLAIN_TEXT_ID, LanguageId::as_str)),
        cx,
    );
}

/// Chooses any available language id, including one supplied by a pack.
pub fn choose_id(path: &Path, id: Option<&str>, cx: &mut App) {
    let overrides = &mut cx.default_global::<LanguageOverrides>().0;
    if let Some(id) = id {
        overrides.insert(path.to_path_buf(), id.to_owned());
    } else {
        overrides.remove(path);
    }
}

/// The built-in language of `path`, without extension grammars.
pub fn language_for(path: &Path, detected: Option<LanguageId>, cx: &App) -> Option<LanguageId> {
    chosen(path, cx)
        .or_else(|| associated(path, &glint_base::config::settings(cx).files.associations))
        .unwrap_or(detected)
}

/// Applies automatic detection and language choices to a document outside a folder.
pub fn apply(document: &gpui_kit::Entity<glint_editor::Document>, cx: &mut App) {
    apply_in(document, None, cx);
}

/// The mode chosen for a file. Keep even an id whose extension is not installed yet.
pub(crate) fn explicit<'a>(
    path: &Path,
    settings: &'a glint_settings::Settings,
    cx: &'a App,
) -> Option<&'a str> {
    choice(path, cx)
        .or_else(|| association_id(path, &settings.files.associations, |id| !id.is_empty()))
}

/// A folder can have many editors in different windows. Read its settings and
/// exclusions once per configuration revision, not once per view or file.
pub(crate) struct Folder {
    pub settings: std::sync::Arc<glint_settings::Settings>,
    pub disabled: glint_base::extensions::Disabled,
}

impl Folder {
    pub fn read(root: Option<&Path>, cx: &App) -> Self {
        let settings = root.map_or_else(
            || glint_base::config::settings(cx),
            |root| glint_base::config::settings_for_project(root, cx),
        );
        Self {
            settings,
            disabled: glint_base::extensions::disabled_for(root, cx),
        }
    }
}

/// Resolve the session choice, file associations, built-in parser and finally a pack.
/// A session choice naming an uninstalled language is dormant until it returns.
pub fn apply_in(
    document: &gpui_kit::Entity<glint_editor::Document>,
    root: Option<&Path>,
    cx: &mut App,
) {
    apply_with(document, &Folder::read(root, cx), cx);
}

pub(crate) fn apply_with(
    document: &gpui_kit::Entity<glint_editor::Document>,
    folder: &Folder,
    cx: &mut App,
) {
    let doc = document.read(cx);
    if doc.is_loading() {
        return;
    }
    let grammars = glint_base::extensions::enabled_grammars(&folder.disabled, cx);
    let find = |id: &str| {
        grammars
            .iter()
            .find(|g| g.language.id == id)
            .map(|g| g.language.clone())
    };
    let Some(path) = doc.path() else {
        if let Some(grammar) = doc.grammar() {
            let wanted = find(&grammar.id);
            let native = doc.language();
            document.update(cx, |doc, cx| doc.set_language_mode(native, wanted, cx));
        }
        return;
    };
    let settings = &folder.settings;
    let known = |id: &str| built_in(id).is_some() || grammars.iter().any(|g| g.language.id == id);
    let selected = choice(path, cx)
        .filter(|id| known(id))
        .or_else(|| association_id(path, &settings.files.associations, known));
    let (language, grammar) = match selected {
        Some(id) => (LanguageId::from_id(id), find(id)),
        None => {
            let detected = glint_editor::io::detect_language(path, doc.text());
            let grammar = if detected.is_some_and(LanguageId::has_grammar) {
                None
            } else {
                match_file(path, &grammars).or_else(|| detected.and_then(|l| find(l.as_str())))
            };
            let language = grammar
                .as_ref()
                .and_then(|g| LanguageId::from_id(&g.id))
                .or(detected);
            (language, grammar)
        }
    };
    document.update(cx, |doc, cx| doc.set_language_mode(language, grammar, cx));
}

/// Exact names win over suffixes. Equal-length ties keep installation order.
fn match_file(
    path: &Path,
    grammars: &[&glint_base::extensions::Grammar],
) -> Option<std::sync::Arc<glint_syntax::textmate::Language>> {
    let name = path.file_name()?.to_str()?;
    grammars
        .iter()
        .rev()
        .filter_map(|entry| entry.files.rank(name).map(|rank| (rank, &entry.language)))
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, language)| language.clone())
}

/// The language `files.associations` gives `path` (`Some(None)` = Plain Text). The
/// longest matching pattern wins, as in VS Code (`**/settings/*.example` over
/// `*.example`).
pub fn associated(
    path: &Path,
    associations: &BTreeMap<String, String>,
) -> Option<Option<LanguageId>> {
    association_id(path, associations, |id| built_in(id).is_some()).and_then(built_in)
}

fn association_id<'a>(
    path: &Path,
    associations: &'a BTreeMap<String, String>,
    known: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let full = path.to_string_lossy().replace('\\', "/");
    let name = path.file_name()?.to_string_lossy();
    let mut found: Option<(usize, &str)> = None;
    for (pattern, id) in associations {
        let subject = if pattern.contains('/') {
            full.as_str()
        } else {
            name.as_ref()
        };
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        if !glob_match(pattern, subject) && !glob_match(&format!("**/{pattern}"), subject) {
            continue;
        }
        if known(id) && found.is_none_or(|(len, _)| pattern.len() > len) {
            found = Some((pattern.len(), id));
        }
    }
    found.map(|(_, id)| id)
}

/// The pattern "Configure File Association" writes for `path`: `*.ext`, or the file
/// name for a file without an extension (`Makefile`, `.env`).
pub fn association_pattern(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => Some(format!("*{}", &name[dot..])),
        _ => Some(name.into_owned()),
    }
}

/// Matches `text` against a glob: `**` any run of characters (folders too), `*` any
/// run without `/`, `?` one character but `/`, `{a,b}` alternatives (not nested).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    expand_braces(pattern)
        .iter()
        .any(|p| match_from(p.as_bytes(), text.as_bytes()))
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let (Some(open), Some(close)) = (pattern.find('{'), pattern.find('}')) else {
        return vec![pattern.to_string()];
    };
    if close < open {
        return vec![pattern.to_string()];
    }
    let (head, rest) = pattern.split_at(open);
    let body = &rest[1..close - open];
    let tail = &rest[close - open + 1..];
    body.split(',')
        .flat_map(|alt| expand_braces(&format!("{head}{alt}{tail}")))
        .collect()
}

fn match_from(p: &[u8], t: &[u8]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some(b'*') if p.get(1) == Some(&b'*') => {
            // `**/` also matches no folder at all.
            let rest = &p[2..];
            let rest_no_slash = rest.strip_prefix(b"/").unwrap_or(rest);
            (0..=t.len()).any(|i| match_from(rest, &t[i..]))
                || (0..=t.len()).any(|i| match_from(rest_no_slash, &t[i..]))
        }
        Some(b'*') => {
            let rest = &p[1..];
            for i in 0..=t.len() {
                if match_from(rest, &t[i..]) {
                    return true;
                }
                if t.get(i) == Some(&b'/') {
                    break;
                }
            }
            false
        }
        Some(b'?') => t.first().is_some_and(|c| *c != b'/') && match_from(&p[1..], &t[1..]),
        Some(c) => t.first() == Some(c) && match_from(&p[1..], &t[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[gpui_kit::test]
    fn grammar_install_selection_disable_and_removal(cx: &mut gpui_kit::TestAppContext) {
        use glint_base::extensions;
        use glint_editor::Document;
        use gpui_kit::AppContext as _;
        use std::fs;
        let dir = glint_platform::temp::run_dir("language-pack");
        let folder = dir.join("pack");
        let root = dir.join("installed");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("glint-extension.json"),r#"{
            "id":"sample-pack", "name":"Sample pack", "publisher":"sample",
            "version":"1.0.0", "license":"MIT", "repository":"https://example.com/sample",
            "description":"Local fixture.", "glint":">=0.5.0", "contributes":{"grammars":[
            {"language":"sample","label":"Sample","scopeName":"source.sample","path":"sample.json","extensions":[".demo",".rs",".other"],"filenames":["DemoFile"]},
            {"language":"special","label":"Special","scopeName":"source.special","path":"special.json","extensions":[".special.demo"],"filenames":["first.other"]},
            {"language":"latex","label":"LaTeX","scopeName":"text.tex","path":"tex.json","extensions":[".tex"]}
            ]}}"#).unwrap();
        for (path, scope) in [
            ("sample", "source.sample"),
            ("special", "source.special"),
            ("tex", "text.tex"),
        ] {
            fs::write(
                folder.join(format!("{path}.json")),
                format!(
                    r#"{{"scopeName":"{scope}","patterns":[{{"match":"word","name":"keyword"}}]}}"#
                ),
            )
            .unwrap();
        }
        glint_extensions::glint::link_folder(&folder, &root, &extensions::host()).unwrap();
        let listed = glint_extensions::glint::installed::list(&root, &extensions::host());
        let doc = cx.new(|cx| Document::new("word", None, cx));
        cx.update(|cx| {
            extensions::set_glint_extensions(listed.clone(), Default::default(), cx);
            for (file, id) in [
                ("a.demo", "sample"),
                ("a.SPECIAL.DEMO", "special"),
                ("first.other", "special"),
                ("DemoFile", "sample"),
                ("a.rs", "rust"),
                ("a.tex", "latex"),
            ] {
                doc.update(cx, |doc, cx| doc.set_path(dir.join(file), cx));
                apply(&doc, cx);
                assert_eq!(doc.read(cx).language_id(), Some(id), "{file}");
                assert_eq!(doc.read(cx).grammar().is_some(), id != "rust");
            }
            let file = dir.join("a.demo");
            doc.update(cx, |doc, cx| doc.set_path(&file, cx));
            choose(&file, Some(None), cx);
            apply(&doc, cx);
            assert!(doc.read(cx).language_id().is_none());
            choose(&file, None, cx);
            apply(&doc, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(doc.read(cx).is_highlighted());
            let off = extensions::Disabled {
                project: vec!["sample-pack".into()],
                ..Default::default()
            };
            extensions::set_glint_extensions(listed.clone(), off, cx);
            apply(&doc, cx);
            assert!(doc.read(cx).language_id().is_none());
            assert!(!doc.read(cx).is_highlighted());
            extensions::set_glint_extensions(listed, Default::default(), cx);
            apply(&doc, cx);
            assert_eq!(doc.read(cx).language_id(), Some("sample"));
            extensions::reset_glint_extensions(cx);
            apply(&doc, cx);
            assert!(doc.read(cx).language_id().is_none());
        });
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn globs_follow_vscode() {
        assert!(glob_match("*.example", "app.env.example"));
        assert!(!glob_match("*.example", "src/app.example"), "* stops at /");
        assert!(glob_match("**/*.example", "src/app.example"));
        assert!(glob_match("**/conf/*.cfg", "a/b/conf/x.cfg"));
        assert!(glob_match("**/conf/*.cfg", "conf/x.cfg"));
        assert!(glob_match("*.{yml,yaml}", "ci.yaml"));
        assert!(glob_match("file?.txt", "file1.txt"));
        assert!(!glob_match("file?.txt", "file12.txt"));
        assert!(glob_match("Jenkinsfile", "Jenkinsfile"));
    }

    #[test]
    fn associations_pick_a_language_the_longest_pattern_wins() {
        let assoc = map(&[
            ("*.example", "json"),
            ("**/settings/*.example", "yaml"),
            ("Jenkinsfile", "plaintext"),
            ("*.weird", "no-such-language"),
        ]);
        let path = Path::new("/p/app.example");
        assert_eq!(associated(path, &assoc), Some(Some(LanguageId::Json)));
        let nested = Path::new("/p/settings/app.example");
        assert_eq!(
            associated(nested, &assoc),
            Some(Some(LanguageId::Yaml)),
            "the longer (path) pattern wins"
        );
        assert_eq!(associated(Path::new("/p/Jenkinsfile"), &assoc), Some(None));
        assert_eq!(associated(Path::new("/p/x.weird"), &assoc), None);
        assert_eq!(associated(Path::new("/p/main.rs"), &assoc), None);
    }

    #[test]
    fn the_association_pattern_is_the_extension_or_the_name() {
        assert_eq!(
            association_pattern(Path::new("/p/.env.example")).as_deref(),
            Some("*.example")
        );
        assert_eq!(
            association_pattern(Path::new("/p/Makefile")).as_deref(),
            Some("Makefile")
        );
        assert_eq!(
            association_pattern(Path::new("/p/.env")).as_deref(),
            Some(".env")
        );
    }
}
