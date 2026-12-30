//! Snippets in the app: where they come from, read into the editor's
//! [`glint_editor::Snippets`].
//!
//! - The extensions Glint sees (their `contributes.snippets`): Glint's own that are not disabled,
//!   the VS Code extensions installed in Glint and those of VS Code, Cursor, VSCodium and Windsurf.
//! - The user's: `<config>/snippets/` (Glint's), and the `User/snippets/`
//!   folders of VS Code and its forks, as VS Code keeps them: `<language>.json`
//!   for one language, `*.code-snippets` for those their `scope` names (every
//!   language without one).
//!
//! They are read off the main thread at start-up, again after an extension is
//! installed or removed and when a snippet file is saved in Glint.

use std::path::{Path, PathBuf};

use glint_editor::{Snippet, Snippets};
use glint_extensions::snippets::SnippetDef;
use gpui_kit::App;

use glint_base::config;

/// Glint's own snippets folder (none for an in-memory configuration).
pub fn snippets_dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<config::AppConfig>()
        .and_then(|config| config.paths())
        .map(|paths| paths.dir().join("snippets"))
}

/// Where snippets are read from: Glint's extensions folder, the other
/// editors' extension folders, and the user snippet folders (each with the
/// name its snippets are shown with).
#[derive(Clone, Debug, Default)]
pub struct SnippetSources {
    /// Glint's extensions folder.
    pub glint_extensions: Option<PathBuf>,
    /// The other editors' extension folders.
    pub other_extensions: Vec<(glint_extensions::Source, PathBuf)>,
    /// User snippet folders and their names ("User", "VS Code User").
    pub user: Vec<(String, PathBuf)>,
    /// Glint's own extensions that are not disabled.
    pub glint_own: Vec<glint_extensions::Extension>,
}

impl SnippetSources {
    /// The sources of the app as configured (none for an in-memory
    /// configuration: tests and screenshots read nothing from disk).
    pub fn of(cx: &App) -> Self {
        // Loaded once for the app: the user's list turns them off
        // everywhere; a project's list only in its window (by the editor).
        let off = glint_base::extensions::disabled(cx);
        let glint_own = glint_extensions::sources::glint_extensions(
            &glint_base::extensions::glint_extensions(cx),
            &|id| off.user.iter().any(|user| user == id),
        );
        let Some(glint) = snippets_dir(cx) else {
            // Tests and screenshots read no folder of this machine, but the
            // Glint extensions they were given.
            return Self {
                glint_own,
                ..Self::default()
            };
        };
        let mut user = vec![("User".to_string(), glint)];
        let home = dirs::home_dir();
        if let Some(home) = &home {
            for editor in glint_settings::import::detect_editors(home) {
                if editor.kind.is_vscode_family() {
                    user.push((
                        format!("{} User", editor.name),
                        editor.config_dir.join("snippets"),
                    ));
                }
            }
        }
        Self {
            glint_extensions: glint_base::extensions::extensions_dir(cx),
            other_extensions: home
                .map(|home| glint_extensions::other_editors(&home))
                .unwrap_or_default(),
            user,
            glint_own,
        }
    }
}

fn add(
    snippets: &mut Snippets,
    def: SnippetDef,
    languages: Option<Vec<String>>,
    source: &str,
    extension: Option<&str>,
) {
    let languages = languages.or(def.scope);
    snippets.add(
        languages.as_deref(),
        Snippet {
            name: def.name,
            prefixes: def.prefixes,
            body: def.body,
            description: def.description,
            source: source.to_string(),
            extension: extension.map(str::to_string),
        },
    );
}

/// The snippets of a user folder: `<language>.json`, `*.code-snippets`.
fn read_user_folder(snippets: &mut Snippets, dir: &Path, source: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    files.sort();
    for path in files {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let languages = match extension {
            "json" => path
                .file_stem()
                .map(|stem| vec![stem.to_string_lossy().into_owned()]),
            "code-snippets" => None,
            _ => continue,
        };
        match glint_extensions::snippets::read(&path) {
            Ok(defs) => {
                for def in defs {
                    add(snippets, def, languages.clone(), source, None);
                }
            }
            Err(error) => log::warn!("snippets {}: {error}", path.display()),
        }
    }
}

/// Every snippet of `sources` (reads files: off the main thread).
pub fn read(sources: &SnippetSources) -> Snippets {
    let mut snippets = Snippets::default();
    for (source, dir) in &sources.user {
        read_user_folder(&mut snippets, dir, source);
    }
    let extensions = glint_extensions::scan(
        sources.glint_extensions.as_deref(),
        &sources.other_extensions,
    );
    for extension in sources.glint_own.iter().chain(&extensions) {
        let name = &extension.manifest.display_name;
        // A Glint extension's snippets say whose they are: a window whose project turns it off
        // leaves them out.
        let glint = (extension.source == glint_extensions::Source::GlintExtension)
            .then_some(extension.manifest.id.as_str());
        for contribution in &extension.manifest.snippets {
            match glint_extensions::snippets::read(&contribution.path) {
                Ok(defs) => {
                    let languages = contribution.language.clone().map(|l| vec![l]);
                    for def in defs {
                        add(&mut snippets, def, languages.clone(), name, glint);
                    }
                }
                Err(error) => log::warn!("snippets of {name}: {error}"),
            }
        }
    }
    snippets
}

/// Reads every snippet again (in the background) and gives them to the
/// editors.
pub fn reload(cx: &mut App) {
    let sources = SnippetSources::of(cx);
    if sources.user.is_empty() && sources.glint_extensions.is_none() && sources.glint_own.is_empty()
    {
        return;
    }
    let task = cx
        .background_executor()
        .spawn(async move { read(&sources) });
    cx.spawn(async move |cx| {
        let snippets = task.await;
        cx.update(|cx| glint_editor::set_snippets(snippets, cx));
    })
    .detach();
}

/// Whether saving `path` changes the snippets (a file in a snippets folder).
pub fn is_snippet_file(path: &Path, cx: &App) -> bool {
    let in_glint = snippets_dir(cx).is_some_and(|dir| path.starts_with(dir));
    in_glint
        || path
            .extension()
            .is_some_and(|extension| extension == "code-snippets")
}

/// What "Configure Snippets" opens: `<config>/snippets/<language>.json`, or
/// the global `snippets.code-snippets` without a language.
pub fn user_file(language: Option<&str>, cx: &App) -> Option<(PathBuf, String)> {
    let dir = snippets_dir(cx)?;
    Some(match language {
        Some(language) => (
            dir.join(format!("{language}.json")),
            format!(
                "{{\n\t// {language} snippets. Each has a prefix (type it and press Tab), a body\n\t// ($1, $2 … are tabstops, ${{1:text}} a placeholder, $0 the end) and a\n\t// description. For example:\n\t// \"Print to console\": {{\n\t// \t\"prefix\": \"log\",\n\t// \t\"body\": [\"console.log('$1');\", \"$2\"],\n\t// \t\"description\": \"Log output to console\"\n\t// }}\n}}\n"
            ),
        ),
        None => (
            dir.join("snippets.code-snippets"),
            "{\n\t// Snippets for every language, or for those \"scope\" names\n\t// (\"scope\": \"rust,toml\"). Each has a prefix (type it and press Tab), a\n\t// body and a description.\n}\n".to_string(),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_folders_and_extensions() {
        let dir = glint_platform::temp::run_dir("glint-app-snippets");
        std::fs::remove_dir_all(&dir).ok();
        let user = dir.join("user");
        let ext = dir.join("extensions").join("acme.rust-snippets-1.0.0");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(ext.join("snippets")).unwrap();
        std::fs::write(
            user.join("rust.json"),
            r#"{ "Main": { "prefix": "main", "body": "fn main() {\n\t$0\n}" } }"#,
        )
        .unwrap();
        std::fs::write(
            user.join("all.code-snippets"),
            r#"{ "Todo": { "prefix": "todo", "body": "TODO: $0" },
                 "Toml": { "prefix": "dep", "body": "x = \"$1\"", "scope": "toml" } }"#,
        )
        .unwrap();
        std::fs::write(user.join("notes.txt"), "not snippets").unwrap();
        std::fs::write(
            ext.join("package.json"),
            r#"{ "publisher": "acme", "name": "rust-snippets", "version": "1.0.0", "displayName": "Rust Snippets",
                 "contributes": { "snippets": [{ "language": "rust", "path": "./snippets/rust.json" }] } }"#,
        )
        .unwrap();
        std::fs::write(
            ext.join("snippets").join("rust.json"),
            r##"{ "Test": { "prefix": "test", "body": "#[test]\nfn ${1:name}() {\n\t$0\n}" } }"##,
        )
        .unwrap();
        let snippets = read(&SnippetSources {
            glint_extensions: Some(dir.join("extensions")),
            other_extensions: Vec::new(),
            user: vec![("User".into(), user)],
            glint_own: Vec::new(),
        });
        let rust: Vec<_> = snippets
            .for_language("rust")
            .iter()
            .map(|s| format!("{} ({})", s.name, s.source))
            .collect();
        assert_eq!(rust, ["Main (User)", "Test (Rust Snippets)", "Todo (User)"]);
        let toml: Vec<_> = snippets
            .for_language("toml")
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(toml, ["Toml", "Todo"]);
        assert_eq!(
            snippets
                .by_prefix_except("rust", "    test", &[])
                .unwrap()
                .0
                .name,
            "Test"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
