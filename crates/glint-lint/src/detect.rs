//! Which linters a file gets: the project's configuration says which it
//! uses, and the program must be there.
//!
//! A program is looked for in the project's own install (from the file's folder up to the project
//! root), then in the installed extensions' tools (the app gives them), then on `PATH` as a
//! terminal has it. The project's own comes first: it is the version the project's CI runs.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use glint_platform::Platform;

use crate::{Found, Linter};

const ESLINT_CONFIGS: &[&str] = &[
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "eslint.config.mts",
    "eslint.config.cts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.json",
    ".eslintrc.yml",
    ".eslintrc.yaml",
];
const BIOME_CONFIGS: &[&str] = &["biome.json", "biome.jsonc"];
const RUFF_CONFIGS: &[&str] = &["ruff.toml", ".ruff.toml"];

/// The program of a tool as an installed extension gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolProgram {
    /// The program, or the script Node.js runs.
    pub program: PathBuf,
    /// A script Node.js runs (the download's `"runsWith": "node"`).
    pub with_node: bool,
}

/// Where programs are looked for besides the project's own install.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The programs of the installed extensions' tools, by tool id
    /// (`prettier`, `biome`, `ruff`).
    pub tools: BTreeMap<String, ToolProgram>,
    /// `PATH`; `None`: the login shell's ([`crate::login_path`]).
    pub path: Option<OsString>,
}

impl Places {
    /// `PATH` as the lookups use it. Asks the login shell the first time when
    /// none is given: not on the UI thread.
    pub fn path(&self) -> OsString {
        self.path.clone().unwrap_or_else(crate::login_path)
    }
}

/// The linters of one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Linters {
    /// Those that run on it: configured, with their program found.
    pub found: Vec<Found>,
    /// Those its project configures for it whose program is nowhere: not in
    /// the project, not in an extension's tools, not on `PATH`.
    pub missing: Vec<Linter>,
}

/// The linters that apply to `file` of the project at `project_root`: each
/// has its configuration in the file's folder or one above it (up to the
/// root) and reads the file's language. Their programs are looked up in the
/// project, then in `places` (the extensions' tools, `PATH`); those whose
/// program is nowhere are given too. May ask the login shell for its `PATH`:
/// not on the UI thread.
pub fn linters(file: &Path, project_root: &Path, places: &Places) -> Linters {
    let path = places.path();
    let mut out = Linters::default();
    for linter in Linter::ALL
        .into_iter()
        .filter(|linter| linter.handles(file))
    {
        match find_one(linter, file, project_root, places, &path) {
            Some(Ok(found)) => out.found.push(found),
            Some(Err(missing)) => out.missing.push(missing),
            None => {}
        }
    }
    out
}

/// The program that formats `file` with `linter` (Biome, Ruff), whether or not the project
/// configures the linter: the project's own install, then an extension's tool, then `PATH`. It runs
/// in the folder of the nearest configuration, else in the project root. `None`: installed nowhere.
/// May ask the login shell for its `PATH`: not on the UI thread.
pub fn find_formatter(
    linter: Linter,
    file: &Path,
    project_root: &Path,
    places: &Places,
) -> Option<Found> {
    if !matches!(linter, Linter::Biome | Linter::Ruff) {
        return None;
    }
    let folders = folders_up_to(file, project_root);
    let root = folders
        .iter()
        .find(|dir| has_config(linter, dir))
        .map_or_else(|| project_root.to_path_buf(), |dir| dir.to_path_buf());
    let program = program(linter, &folders, places, &places.path())?;
    Some(Found {
        linter,
        program,
        root,
    })
}

/// Whether a file of this name is where a linter's configuration (or its
/// program's install) is declared: when one appears, changes or goes, what
/// [`linters`] answered before may no longer hold.
pub fn is_config_file(name: &str) -> bool {
    ESLINT_CONFIGS.contains(&name)
        || BIOME_CONFIGS.contains(&name)
        || RUFF_CONFIGS.contains(&name)
        || matches!(name, "package.json" | "pyproject.toml" | "Cargo.toml")
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
}

/// `linter` for `file`: `None` when the project does not configure it for
/// the file; `Err` when it does and its program is nowhere.
fn find_one(
    linter: Linter,
    file: &Path,
    project_root: &Path,
    places: &Places,
    path: &OsStr,
) -> Option<Result<Found, Linter>> {
    // The file's folder, then each one above it up to the project root.
    let folders = folders_up_to(file, project_root);
    let root = match linter {
        // Cargo: the outermost manifest (the workspace's), so one run covers
        // every crate.
        Linter::Clippy => folders.iter().rev().find(|dir| has_config(linter, dir))?,
        // The others: the nearest configuration (a package of a monorepo).
        _ => folders.iter().find(|dir| has_config(linter, dir))?,
    };
    let above: Vec<&Path> = folders
        .iter()
        .copied()
        .skip_while(|dir| dir != root)
        .collect();
    let Some(program) = program(linter, &above, places, path) else {
        return Some(Err(linter));
    };
    Some(Ok(Found {
        linter,
        program,
        root: root.to_path_buf(),
    }))
}

fn has_config(linter: Linter, dir: &Path) -> bool {
    let any = |names: &[&str]| names.iter().any(|name| dir.join(name).is_file());
    let mentions = |name: &str, needle: &str| {
        std::fs::read_to_string(dir.join(name)).is_ok_and(|text| text.contains(needle))
    };
    match linter {
        Linter::Eslint => any(ESLINT_CONFIGS) || mentions("package.json", "\"eslintConfig\""),
        Linter::Biome => any(BIOME_CONFIGS),
        Linter::Ruff => any(RUFF_CONFIGS) || mentions("pyproject.toml", "[tool.ruff"),
        Linter::Clippy => dir.join("Cargo.toml").is_file(),
        Linter::TypeScript => dir.join("tsconfig.json").is_file(),
    }
}

/// The linter's program: the project's own install in `folders` (the
/// configuration's folder first, then those above it), else an extension's
/// tool in `places` (Biome, Ruff), else on `path`.
fn program(linter: Linter, folders: &[&Path], places: &Places, path: &OsStr) -> Option<PathBuf> {
    let names = program_names(Tool::Linter(linter), Platform::native());
    let installed = match linter {
        Linter::Biome | Linter::Ruff => places
            .tools
            .get(linter.id())
            .map(|tool| tool.program.clone())
            .filter(|program| is_executable(program)),
        _ => None,
    };
    let found = find_local(names, folders)
        .or(installed)
        .or_else(|| find_on_path(names, path));
    if found.is_some() {
        return found;
    }
    // rustup's own place, when no shell put it on PATH.
    (linter == Linter::Clippy)
        .then(|| dirs::home_dir().map(|home| home.join(".cargo/bin").join(names.on_path[0])))
        .flatten()
        .filter(|cargo| is_executable(cargo))
}

/// A program Glint looks for in a project: a linter's, or Prettier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    /// A linter's program.
    Linter(Linter),
    /// Prettier (`prettier.rs`).
    Prettier,
    /// Node.js, which runs an extension's Prettier (`prettier.rs`).
    Node,
}

/// What a tool's program is called: on `PATH`, and where a project's own
/// install puts it (relative to a folder of the project).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProgramNames {
    /// Its names on `PATH`, in order of preference.
    pub(crate) on_path: &'static [&'static str],
    /// Where a project's own install puts it, in order of preference.
    pub(crate) local: &'static [&'static str],
}

/// The names of `tool`'s program on `platform`. On Windows npm writes `.cmd`
/// launchers and a virtualenv has `Scripts`.
pub(crate) fn program_names(tool: Tool, platform: Platform) -> ProgramNames {
    let (on_path, local): (&'static [&'static str], &'static [&'static str]) =
        if platform.is_windows() {
            match tool {
                Tool::Linter(Linter::Eslint) => (
                    &["eslint.cmd", "eslint.exe"],
                    &["node_modules/.bin/eslint.cmd"],
                ),
                Tool::Linter(Linter::Biome) => (
                    &["biome.exe", "biome.cmd"],
                    &["node_modules/.bin/biome.cmd", "node_modules/.bin/biome.exe"],
                ),
                Tool::Linter(Linter::Ruff) => (
                    &["ruff.exe"],
                    &[".venv/Scripts/ruff.exe", "venv/Scripts/ruff.exe"],
                ),
                Tool::Linter(Linter::Clippy) => (&["cargo.exe"], &[]),
                Tool::Linter(Linter::TypeScript) => {
                    (&["tsc.cmd", "tsc.exe"], &["node_modules/.bin/tsc.cmd"])
                }
                Tool::Prettier => (
                    &["prettier.cmd", "prettier.exe"],
                    &["node_modules/.bin/prettier.cmd"],
                ),
                Tool::Node => (&["node.exe"], &[]),
            }
        } else {
            match tool {
                Tool::Linter(Linter::Eslint) => (&["eslint"], &["node_modules/.bin/eslint"]),
                Tool::Linter(Linter::Biome) => (&["biome"], &["node_modules/.bin/biome"]),
                Tool::Linter(Linter::Ruff) => (&["ruff"], &[".venv/bin/ruff", "venv/bin/ruff"]),
                Tool::Linter(Linter::Clippy) => (&["cargo"], &[]),
                Tool::Linter(Linter::TypeScript) => (&["tsc"], &["node_modules/.bin/tsc"]),
                Tool::Prettier => (&["prettier"], &["node_modules/.bin/prettier"]),
                Tool::Node => (&["node"], &[]),
            }
        };
    ProgramNames { on_path, local }
}

/// The project's own install of a program in `folders` (the nearest first).
pub(crate) fn find_local(names: ProgramNames, folders: &[&Path]) -> Option<PathBuf> {
    folders
        .iter()
        .flat_map(|dir| names.local.iter().map(move |rel| dir.join(rel)))
        .find(|candidate| is_executable(candidate))
}

/// The program on `path` (a `PATH` value).
pub(crate) fn find_on_path(names: ProgramNames, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .flat_map(|dir| names.on_path.iter().map(move |name| dir.join(name)))
        .find(|candidate| is_executable(candidate))
}

/// The folder of `file` and each one above it, up to `project_root` (the
/// file's folder alone when it is outside the project).
pub(crate) fn folders_up_to<'a>(file: &'a Path, project_root: &Path) -> Vec<&'a Path> {
    match file.parent() {
        Some(parent) if parent.starts_with(project_root) => parent
            .ancestors()
            .take_while(|dir| dir.starts_with(project_root))
            .collect(),
        Some(parent) => vec![parent],
        None => Vec::new(),
    }
}

pub(crate) fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

// The stand-in programs are shell scripts.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// A file gets the linters that read its language and that its project configures, in the
    /// file's folder or one above it: the nearest configuration (for Cargo the outermost, the
    /// workspace's), and the nearest program of the project's own from there up, else the one on
    /// `PATH`. A linter with a configuration and no program is missing.
    #[test]
    fn which_linters_a_file_gets() {
        use Linter::{Biome, Clippy, Eslint, Ruff, TypeScript};
        let dir = TempDir::new("detect");
        for (rel, text) in [
            ("eslint.config.mjs", "export default [];"),
            ("biome.jsonc", "{}"),
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            ("crates/a/Cargo.toml", "[package]\nname = \"a\"\n"),
            ("packages/web/.eslintrc.json", "{}"),
            (
                "packages/api/package.json",
                r#"{ "eslintConfig": { "root": true } }"#,
            ),
            (
                "py/pyproject.toml",
                "[project]\nname = \"x\"\n\n[tool.ruff]\nline-length = 100\n",
            ),
            ("plain/pyproject.toml", "[project]\nname = \"x\"\n"),
            ("typed/tsconfig.json", "{}"),
            // Not executable: not a program.
            ("typed/node_modules/.bin/tsc", "#!/bin/sh\n"),
        ] {
            dir.write(rel, text);
        }
        for program in [
            "node_modules/.bin/eslint",
            "packages/api/node_modules/.bin/eslint",
            "py/.venv/bin/ruff",
            "plain/.venv/bin/ruff",
            // `PATH`.
            "bin/biome",
            "bin/cargo",
        ] {
            dir.script(program, "#!/bin/sh\n");
        }
        let places = Places {
            tools: BTreeMap::new(),
            path: Some(dir.path().join("bin").into()),
        };
        // Per linter: the folder it runs in, and its program.
        let biome = (Biome, "", "bin/biome");
        for (file, project, found, missing) in [
            (
                "src/a.js",
                "",
                vec![(Eslint, "", "node_modules/.bin/eslint"), biome],
                vec![],
            ),
            // ESLint does not read JSON.
            ("data/a.json", "", vec![biome], vec![]),
            (
                "packages/web/src/a.jsx",
                "",
                vec![(Eslint, "packages/web", "node_modules/.bin/eslint"), biome],
                vec![],
            ),
            (
                "packages/api/src/a.js",
                "",
                vec![
                    (
                        Eslint,
                        "packages/api",
                        "packages/api/node_modules/.bin/eslint",
                    ),
                    biome,
                ],
                vec![],
            ),
            // What is above the project's root is not the project's.
            (
                "packages/web/src/a.jsx",
                "packages/web",
                vec![],
                vec![Eslint],
            ),
            ("typed/a.ts", "typed", vec![], vec![TypeScript]),
            (
                "py/app/main.py",
                "",
                vec![(Ruff, "py", "py/.venv/bin/ruff")],
                vec![],
            ),
            ("plain/main.py", "", vec![], vec![]),
            (
                "crates/a/src/lib.rs",
                "",
                vec![(Clippy, "", "bin/cargo")],
                vec![],
            ),
            // cargo is on `PATH`, but nothing in this project is Rust's.
            ("typed/gen.rs", "typed", vec![], vec![]),
            ("README.md", "", vec![], vec![]),
        ] {
            let at = |rel: &str| dir.path().join(rel).components().collect::<PathBuf>();
            let found: Vec<Found> = found
                .into_iter()
                .map(|(linter, root, program)| Found {
                    linter,
                    program: at(program),
                    root: at(root),
                })
                .collect();
            assert_eq!(
                linters(&at(file), &at(project), &places),
                Linters { found, missing },
                "{file} of {project:?}"
            );
        }
    }

    /// The project's own install, then the extension's download, then `PATH`, for a linter and for
    /// the same program as a formatter (Prettier's order: `finds_the_projects_prettier`).
    #[test]
    fn glints_own_install_comes_after_the_projects() {
        for (linter, config, file, local) in [
            (
                Linter::Biome,
                "biome.json",
                "src/app.ts",
                "node_modules/.bin/biome",
            ),
            (Linter::Ruff, "ruff.toml", "app/main.py", ".venv/bin/ruff"),
        ] {
            let dir = TempDir::new("detect-own");
            dir.write(config, "");
            let file = dir.write(file, "");
            let mut places = Places {
                tools: BTreeMap::new(),
                path: Some(dir.path().join("bin").into()),
            };
            let program = |places: &Places| {
                let linters = linters(&file, dir.path(), places);
                let formatter = find_formatter(linter, &file, dir.path(), places);
                assert_eq!(linters.found.first(), formatter.as_ref());
                assert_eq!(
                    linters.missing.is_empty(),
                    formatter.is_some(),
                    "{linter:?}"
                );
                formatter.map(|found| found.program)
            };
            assert_eq!(program(&places), None, "{linter:?}, which is nowhere");
            let on_path = dir.script(&format!("bin/{}", linter.id()), "#!/bin/sh\n");
            assert_eq!(program(&places), Some(on_path.clone()));
            let own = dir.script("download", "#!/bin/sh\n");
            let tool = ToolProgram {
                program: own.clone(),
                with_node: false,
            };
            places.tools.insert(linter.id().into(), tool);
            assert_eq!(program(&places), Some(own.clone()), "{linter:?}");
            let project = dir.script(local, "#!/bin/sh\n");
            assert_eq!(program(&places), Some(project.clone()));
            // A program that is not there any more is not one.
            std::fs::remove_file(&project).expect("removed");
            std::fs::remove_file(&own).expect("removed");
            assert_eq!(program(&places), Some(on_path));
        }
    }
}
