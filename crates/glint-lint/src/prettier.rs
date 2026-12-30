//! Prettier, run on the unsaved text.
//!
//! Glint ships no Prettier; the Prettier extension brings one when the person installs it. A file
//! gets, in this order: the program `prettier.prettierPath` names; the project's own, the nearest
//! `node_modules/.bin/prettier` from the file's folder up to the project root; the extension's, a
//! script Node.js runs; `prettier` on `PATH` as the person's terminal has it. It reads the text on
//! its input (`--stdin-filepath <the file>`, so the project's configuration and `.prettierignore`
//! apply to that path) and writes the formatted text to its output. It runs in the folder whose
//! `node_modules` held it (the project root for the extension's and one on `PATH`), so the
//! package's `.prettierignore` is the one read.
//!
//! Everything here that runs a program blocks: call it off the UI thread.

use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::Platform;

use crate::Error;
use crate::detect::{self, Places, Tool};
use crate::process::{self, Cancel};
use crate::text::explain;

/// The extensions of the files Prettier formats: JavaScript and TypeScript
/// (with their module variants), JSON, CSS and its dialects, HTML, Vue,
/// Markdown, YAML, GraphQL and Handlebars.
const EXTENSIONS: &[&str] = &[
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "mts",
    "cts",
    "json",
    "jsonc",
    "json5",
    "css",
    "scss",
    "less",
    "html",
    "htm",
    "vue",
    "md",
    "markdown",
    "yaml",
    "yml",
    "graphql",
    "gql",
    "hbs",
    "handlebars",
];

/// The extensions whose files Prettier formats a part of (`--range-start`,
/// `--range-end`): the JavaScript and TypeScript family and JSON. It formats
/// the others whole.
const RANGE_EXTENSIONS: &[&str] = &[
    "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "json", "jsonc", "json5",
];

/// Prettier's configuration files, as its documentation lists them.
const CONFIGS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.json5",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    ".prettierrc.mts",
    ".prettierrc.cts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
    "prettier.config.mts",
    "prettier.config.cts",
];

/// How long `prettier --version` may take.
const VERSION_LIMIT: Duration = Duration::from_secs(10);

fn extension_in(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether Prettier formats files like `path` (by extension).
pub fn handles(path: &Path) -> bool {
    extension_in(path, EXTENSIONS)
}

/// Whether Prettier formats a part of a file like `path`, not only the whole
/// file.
pub fn formats_ranges(path: &Path) -> bool {
    extension_in(path, RANGE_EXTENSIONS)
}

/// Whether a file of this name is a Prettier configuration (`package.json`
/// may hold one too, under `"prettier"`).
pub fn is_config_file(name: &str) -> bool {
    CONFIGS.contains(&name)
}

/// What a project has of Prettier for one of its files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InProject {
    /// The nearest configuration, in the file's folder or one above it up to
    /// the project root: a configuration file, or a `package.json` with a
    /// `"prettier"` key.
    pub config: Option<PathBuf>,
    /// The nearest `node_modules/.bin/prettier` there.
    pub program: Option<PathBuf>,
}

impl InProject {
    /// Whether the project uses Prettier for the file: it configures it, or
    /// installs it.
    pub fn has_prettier(&self) -> bool {
        self.config.is_some() || self.program.is_some()
    }
}

/// What the project at `project_root` has of Prettier for `file`. Reads
/// files, runs nothing.
pub fn in_project(file: &Path, project_root: &Path, platform: Platform) -> InProject {
    let folders = detect::folders_up_to(file, project_root);
    let config = folders.iter().find_map(|dir| config_in(dir));
    let program = detect::find_local(detect::program_names(Tool::Prettier, platform), &folders);
    InProject { config, program }
}

/// The Prettier configuration in `dir`, if it has one.
fn config_in(dir: &Path) -> Option<PathBuf> {
    if let Some(file) = CONFIGS
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
    {
        return Some(file);
    }
    let manifest = dir.join("package.json");
    let text = std::fs::read_to_string(&manifest).ok()?;
    // A `"prettier"` key of its own, not a dependency named so.
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("prettier").is_some().then_some(manifest)
}

/// A Prettier program and the folder it runs in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prettier {
    /// What runs: the program (`…/node_modules/.bin/prettier`,
    /// `/opt/homebrew/bin/prettier`), or Node.js for an extension's.
    pub program: PathBuf,
    /// An extension's: Prettier's script, which `program` (Node.js) runs.
    /// `None` for a program of its own.
    pub script: Option<PathBuf>,
    /// Where it runs: the folder whose `node_modules` held it, else the
    /// project root.
    pub cwd: PathBuf,
}

/// Why no Prettier formats a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// It is installed nowhere: not in the project, not in an extension, not
    /// on `PATH`.
    NotInstalled,
    /// The extension's is installed, and there is no Node.js to run it (nor a
    /// Prettier on `PATH`).
    NeedsNode,
}

/// Node.js on `path` (a `PATH` value), which runs an extension's Prettier.
pub fn find_node(path: &OsStr, platform: Platform) -> Option<PathBuf> {
    detect::find_on_path(detect::program_names(Tool::Node, platform), path)
}

/// The extension's Prettier in `places`: its script run by Node.js on
/// `path`, or a program of its own (`None`: no extension gives one).
fn given(places: &Places, path: &OsStr, platform: Platform) -> Option<Result<Prettier, Missing>> {
    let tool = places
        .tools
        .get("prettier")
        .filter(|t| t.program.is_file())?;
    if !tool.with_node {
        return Some(Ok(Prettier {
            program: tool.program.clone(),
            cwd: PathBuf::new(),
            script: None,
        }));
    }
    Some(match find_node(path, platform) {
        Some(node) => Ok(Prettier {
            program: node,
            cwd: PathBuf::new(),
            script: Some(tool.program.clone()),
        }),
        None => Err(Missing::NeedsNode),
    })
}

/// The Prettier that formats `file` of the project at `project_root`:
/// `prettier_path` when given (`prettier.prettierPath`, relative to the
/// project root; VS Code's path of the `prettier` package means the launcher
/// npm put beside it), else the project's own install nearest the file, else
/// the extension's (in `places`, run by Node.js), else one on `PATH`. May ask
/// the login shell for its `PATH`: not on the UI thread.
pub fn find(
    file: &Path,
    project_root: &Path,
    prettier_path: Option<&Path>,
    places: &Places,
    platform: Platform,
) -> Result<Prettier, Missing> {
    let names = detect::program_names(Tool::Prettier, platform);
    let runs_in = |program: &Path| {
        program
            .ancestors()
            .find(|dir| dir.file_name() == Some(OsStr::new("node_modules")))
            .and_then(Path::parent)
            .unwrap_or(project_root)
            .to_path_buf()
    };
    let program = |program: PathBuf| Prettier {
        cwd: runs_in(&program),
        program,
        script: None,
    };
    if let Some(given) = prettier_path {
        let given = project_root.join(given);
        if !given.is_dir() {
            return Ok(program(given));
        }
        // `./node_modules/prettier`: its `.bin` launcher.
        let bin = given.parent().map(|dir| dir.join(".bin"));
        return bin
            .into_iter()
            .flat_map(|bin| names.on_path.iter().map(move |name| bin.join(name)))
            .find(|candidate| detect::is_executable(candidate))
            .map(program)
            .ok_or(Missing::NotInstalled);
    }
    let folders = detect::folders_up_to(file, project_root);
    if let Some(local) = detect::find_local(names, &folders) {
        return Ok(program(local));
    }
    let path = places.path();
    match given(places, &path, platform) {
        Some(Ok(own)) => Ok(Prettier {
            cwd: project_root.to_path_buf(),
            ..own
        }),
        // Without Node.js, one on PATH still may run.
        Some(Err(missing)) => detect::find_on_path(names, &path)
            .map(program)
            .ok_or(missing),
        None => detect::find_on_path(names, &path)
            .map(program)
            .ok_or(Missing::NotInstalled),
    }
}

/// How one run formats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormatOptions {
    /// `--config <path>` (`prettier.configPath`).
    pub config: Option<PathBuf>,
    /// `--ignore-path <path>` (`prettier.ignorePath`).
    pub ignore: Option<PathBuf>,
    /// Only these bytes of the text (`--range-start`, `--range-end`; Prettier
    /// widens them to whole statements). See [`formats_ranges`].
    pub range: Option<Range<usize>>,
}

impl Prettier {
    /// The text of `file` formatted: Prettier reads `text` (the unsaved one)
    /// with `--stdin-filepath <file>` and writes the result. A file that
    /// `.prettierignore` names comes back as it was. Stopped after `limit` or
    /// by `cancel` ([`Error::Stopped`]); an error is Prettier's first error
    /// line ([`Error::Failed`]).
    pub fn format(
        &self,
        file: &Path,
        text: &str,
        options: &FormatOptions,
        limit: Duration,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        let mut args = self.script_args();
        args.push("--stdin-filepath".into());
        args.push(file.into());
        if let Some(config) = &options.config {
            args.push("--config".into());
            args.push(config.into());
        }
        if let Some(ignore) = &options.ignore {
            args.push("--ignore-path".into());
            args.push(ignore.into());
        }
        if let Some(range) = &options.range {
            // Prettier counts JavaScript string indices: UTF-16 code units.
            let units = |byte: usize| text.get(..byte).map_or(0, |s| s.encode_utf16().count());
            args.push("--range-start".into());
            args.push(units(range.start).to_string().into());
            args.push("--range-end".into());
            args.push(units(range.end).to_string().into());
        }
        let output = process::run(&self.program, &args, &self.cwd, Some(text), limit, cancel)?;
        // 0: formatted (or ignored); 2: it could not (a syntax error, a bad
        // configuration); anything else: it did not run.
        if output.code != Some(0) {
            let said = if output.stderr.trim().is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            return Err(Error::Failed(first_error(said, file)));
        }
        // Nothing back for a text that has something: never taken for the
        // formatted file.
        if output.stdout.is_empty() && !text.trim().is_empty() {
            return Err(Error::Failed("Prettier returned no text".into()));
        }
        Ok(output.stdout)
    }

    /// An extension's: its script, before Prettier's own arguments.
    fn script_args(&self) -> Vec<OsString> {
        self.script.iter().map(OsString::from).collect()
    }

    /// Its version (`prettier --version`: `3.7.4`).
    pub fn version(&self, cancel: &Cancel) -> Result<String, Error> {
        let mut args = self.script_args();
        args.push("--version".into());
        let output = process::run(&self.program, &args, &self.cwd, None, VERSION_LIMIT, cancel)?;
        let version = output.stdout.trim();
        if output.code != Some(0) || version.is_empty() {
            return Err(Error::Failed(first_error(&output.stderr, Path::new(""))));
        }
        Ok(version.to_string())
    }
}

/// Prettier's first error line, without its `[error]` mark and the file's
/// name it starts with: `SyntaxError: Unexpected token (1:5)`.
fn first_error(said: &str, file: &Path) -> String {
    first_line_of_error(said, file).unwrap_or_else(|| "Prettier did not say why".into())
}

/// The first error line a formatter said, without an `[error]` mark and the
/// file's name it starts with.
pub(crate) fn first_line_of_error(said: &str, file: &Path) -> Option<String> {
    let plain = explain(said);
    let line = plain
        .lines()
        .find(|line| line.starts_with("[error]"))
        .or_else(|| plain.lines().find(|line| !line.trim().is_empty()))?;
    let line = line.trim_start_matches("[error]").trim();
    let name = file.file_name().and_then(OsStr::to_str);
    Some(match (line.split_once(": "), name) {
        (Some((before, after)), Some(name)) if before.ends_with(name) => after.to_string(),
        _ => line.to_string(),
    })
}

// The stand-in programs are shell scripts.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::ToolProgram;
    use crate::test_support::TempDir;
    use glint_platform::timing::HANG_GUARD;

    /// Places with no extension's tools, and `path` as `PATH`.
    fn on(path: PathBuf) -> Places {
        Places {
            tools: Default::default(),
            path: Some(path.into()),
        }
    }

    /// On Windows the program is npm's `.cmd` launcher, not the shell script beside it, in the
    /// project and on `PATH`; the linters' too.
    #[test]
    fn windows_names() {
        let dir = TempDir::new("prettier-windows");
        for program in [
            "own/node_modules/.bin/prettier",
            "own/node_modules/.bin/prettier.cmd",
            "bin/prettier",
            "bin/prettier.cmd",
        ] {
            dir.script(program, "#!/bin/sh\n");
        }
        let places = on(dir.path().join("bin"));
        for (platform, project, program) in [
            (
                Platform::Windows,
                "own",
                "own/node_modules/.bin/prettier.cmd",
            ),
            (Platform::Windows, "bare", "bin/prettier.cmd"),
            (Platform::Linux, "own", "own/node_modules/.bin/prettier"),
            (Platform::Mac, "bare", "bin/prettier"),
        ] {
            let project = dir.path().join(project);
            let found = find(&project.join("a.ts"), &project, None, &places, platform);
            assert_eq!(
                found.map(|found| found.program),
                Ok(dir.path().join(program)),
                "{platform:?}"
            );
        }
        let eslint = detect::program_names(Tool::Linter(crate::Linter::Eslint), Platform::Windows);
        assert_eq!(eslint.local, ["node_modules/.bin/eslint.cmd"]);
    }

    /// The Prettier of a file: the one `prettier.prettierPath` names, else the project's own
    /// install nearest the file, else the extension's, which Node.js runs, else the one on
    /// `PATH`. It runs in the folder whose `node_modules` held it, else in the project's.
    #[test]
    fn finds_the_projects_prettier() {
        let dir = TempDir::new("prettier-find");
        let root = dir.path();
        let file = dir.write("packages/web/src/App.tsx", "");
        let mut places = on(root.join("bin"));
        let prettier =
            |given: Option<&Path>, places: &Places| find(&file, root, given, places, Platform::Mac);
        let runs = |program: &Path, cwd: &Path| {
            Ok(Prettier {
                program: program.to_path_buf(),
                script: None,
                cwd: cwd.to_path_buf(),
            })
        };
        assert_eq!(prettier(None, &places), Err(Missing::NotInstalled));
        let download = dir.write("tools/prettier.cjs", "");
        let tool = ToolProgram {
            program: download.clone(),
            with_node: true,
        };
        places.tools.insert("prettier".into(), tool);
        assert_eq!(prettier(None, &places), Err(Missing::NeedsNode));
        // Without Node.js, the one on `PATH` still runs.
        let global = dir.script("bin/prettier", "#!/bin/sh\n");
        assert_eq!(prettier(None, &places), runs(&global, root));
        let node = dir.script("bin/node", "#!/bin/sh\n");
        assert_eq!(
            prettier(None, &places),
            Ok(Prettier {
                program: node,
                script: Some(download),
                cwd: root.to_path_buf(),
            })
        );
        // None of these makes the project one that uses Prettier; an install of its own does.
        assert!(!in_project(&file, root, Platform::Mac).has_prettier());
        let hoisted = dir.script("node_modules/.bin/prettier", "#!/bin/sh\n");
        assert_eq!(prettier(None, &places), runs(&hoisted, root));
        let own = dir.script("packages/web/node_modules/.bin/prettier", "#!/bin/sh\n");
        assert_eq!(
            prettier(None, &places),
            runs(&own, &root.join("packages/web"))
        );
        let project = in_project(&file, root, Platform::Mac);
        assert!(project.has_prettier());
        assert_eq!((project.config, project.program), (None, Some(own)));

        assert_eq!(prettier(Some(&global), &places), runs(&global, root));
        // VS Code's path of the `prettier` package means the launcher beside it.
        dir.write("node_modules/prettier/package.json", "{}");
        assert_eq!(
            prettier(Some(Path::new("node_modules/prettier")), &places),
            runs(&hoisted, root)
        );

        // So does a configuration, in the project's root or below it.
        for (name, text, configures) in [
            (".prettierrc", "{}", true),
            (
                "package.json",
                r#"{ "prettier": { "semi": false }, "devDependencies": { "prettier": "^3.7.4" } }"#,
                true,
            ),
            // A dependency of that name alone does not.
            (
                "package.json",
                r#"{ "devDependencies": { "prettier": "^3.7.4" } }"#,
                false,
            ),
        ] {
            let dir = TempDir::new("prettier-config");
            let file = dir.write("src/a.ts", "");
            let config = dir.write(name, text);
            let project = in_project(&file, dir.path(), Platform::Mac);
            assert_eq!(project.has_prettier(), configures, "{text}");
            assert_eq!(project.config, configures.then_some(config), "{text}");
            let inner = in_project(&file, &dir.path().join("src"), Platform::Mac);
            assert!(!inner.has_prettier(), "above the root: {text}");
        }
    }

    #[test]
    fn formats_unsaved_text_with_its_options() {
        let dir = TempDir::new("prettier-run");
        let file = dir.write("packages/web/src/App.tsx", "on disk\n");
        dir.stand_in(
            "packages/web/node_modules/.bin/prettier",
            "if [ \"$1\" = --version ]; then echo 3.7.4; else tr a-z A-Z < input.txt; fi",
        );
        let nowhere = on(PathBuf::new());
        let prettier = find(&file, dir.path(), None, &nowhere, Platform::Mac).expect("found");
        let text = "const é = 1\nlet b = 2\n";
        let format = |options: &FormatOptions| {
            prettier.format(&file, text, options, HANG_GUARD, &Cancel::default())
        };
        // Its output is the result: the unsaved text, not the file's.
        assert_eq!(
            format(&FormatOptions::default()),
            Ok("CONST é = 1\nLET B = 2\n".into())
        );
        let ran = dir.ran();
        let named = ["--stdin-filepath", "./packages/web/src/App.tsx"];
        assert_eq!(ran.args(), named);
        assert_eq!(ran.cwd, "./packages/web", "the folder that held it");

        let start = text.find("let").expect("found");
        format(&FormatOptions {
            config: Some("config/prettier.json".into()),
            ignore: Some(".prettierignore".into()),
            range: Some(start..start + 9),
        })
        .expect("formatted");
        let options = [
            "--config",
            "config/prettier.json",
            "--ignore-path",
            ".prettierignore",
            // In UTF-16 units: `é` is two bytes and one unit.
            "--range-start",
            "12",
            "--range-end",
            "21",
        ];
        assert_eq!(dir.ran().args(), [&named[..], &options].concat());
        assert_eq!(prettier.version(&Cancel::default()), Ok("3.7.4".into()));
    }

    /// A failure is the first error line in Prettier's own words, without its mark and the
    /// file's name. A run past its limit is stopped.
    #[test]
    fn errors_and_timeouts() {
        let dir = TempDir::new("prettier-errors");
        let file = dir.write("src/App.tsx", "");
        let format = |body: &str, limit: Duration| {
            let prettier = Prettier {
                program: dir.stand_in("prettier", body),
                script: None,
                cwd: dir.path().to_path_buf(),
            };
            let options = FormatOptions::default();
            prettier.format(&file, "let = 1\n", &options, limit, &Cancel::default())
        };
        for (body, error) in [
            (
                "echo 'a notice' >&2; echo '[error] src/App.tsx: SyntaxError: Unexpected token (1:5)' >&2; echo '[error] > 1 | let = 1' >&2; exit 2",
                "SyntaxError: Unexpected token (1:5)",
            ),
            ("echo 'node: not found'; exit 127", "node: not found"),
            ("exit 1", "Prettier did not say why"),
            // Nothing back for a text that has something is never the formatted file.
            ("", "Prettier returned no text"),
        ] {
            assert_eq!(format(body, HANG_GUARD), Err(Error::Failed(error.into())));
        }
        let started = std::time::Instant::now();
        assert_eq!(
            format("sleep 30", Duration::from_millis(200)),
            Err(Error::Stopped)
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
