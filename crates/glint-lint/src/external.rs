//! A formatter an extension declares: a program that reads a file's text on its input and writes it
//! formatted on its output.
//!
//! It is chosen only where `editor.defaultFormatter` names it (the app
//! decides), runs in the project root on the unsaved text, and formats whole
//! files only. Its arguments may carry VS Code's placeholders `${file}`,
//! `${fileDirname}`, `${tabSize}` and `${insertSpaces}`.
//!
//! The program is the extension's download, or a command's name found as a
//! language server's is: in the project's folders from the file's up to the
//! root, then on `PATH` as a terminal has it.
//!
//! Everything here blocks (it runs programs): call it off the UI thread.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::Platform;

use crate::Error;
use crate::detect::{self, Places};
use crate::prettier;
use crate::process::{self, Cancel};

/// Where a project installs a command it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectFolders {
    /// Nowhere in particular: `PATH` only.
    None,
    /// `node_modules/.bin`.
    Node,
    /// A virtualenv (`.venv`, `venv`), or `node_modules/.bin`.
    Python,
}

/// Where an extension's formatter has its program.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FormatterProgram {
    /// The extension's download.
    Download {
        /// The program, or the script Node.js runs; `None`: not downloaded.
        program: Option<PathBuf>,
        /// A script Node.js runs.
        with_node: bool,
    },
    /// A command's name.
    Name {
        /// The command.
        name: String,
        /// Where a project installs it.
        project: ProjectFolders,
    },
}

/// A formatter an extension declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExtensionFormatter {
    /// Where its program is.
    pub program: FormatterProgram,
    /// Its arguments, with placeholders.
    pub args: Vec<String>,
}

/// Why an extension's formatter cannot run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unfound {
    /// Its program is nowhere: not downloaded, or no command of its name.
    NotFound,
    /// Its program is a script, and there is no Node.js to run it.
    NeedsNode,
}

/// An extension's formatter with its program found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    /// What runs: the program, or Node.js.
    pub program: PathBuf,
    /// The script Node.js runs.
    pub script: Option<PathBuf>,
    /// The formatter's arguments, with placeholders.
    pub args: Vec<String>,
}

/// The document's indentation, for `${tabSize}` and `${insertSpaces}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indent {
    /// The tab size.
    pub tab_size: u32,
    /// Spaces, not tabs.
    pub insert_spaces: bool,
}

impl ExtensionFormatter {
    /// The program that formats `file` of the project at `project_root`, if
    /// it is there. Reads folders and may ask the login shell for its `PATH`:
    /// not on the UI thread.
    pub fn find(
        &self,
        file: &Path,
        project_root: &Path,
        places: &Places,
        platform: Platform,
    ) -> Result<Runnable, Unfound> {
        let (program, script) = match &self.program {
            FormatterProgram::Download {
                program: Some(program),
                with_node: false,
            } if program.is_file() => (program.clone(), None),
            FormatterProgram::Download {
                program: Some(script),
                with_node: true,
            } if script.is_file() => {
                let node =
                    prettier::find_node(&places.path(), platform).ok_or(Unfound::NeedsNode)?;
                (node, Some(script.clone()))
            }
            FormatterProgram::Download { .. } => return Err(Unfound::NotFound),
            FormatterProgram::Name { name, project } => {
                let pathext = std::env::var("PATHEXT").ok();
                let search = |dirs: Vec<PathBuf>| {
                    glint_platform::process::search(
                        name,
                        dirs,
                        platform,
                        pathext.as_deref(),
                        detect::is_executable,
                    )
                };
                let found = search(project_dirs(*project, file, project_root, platform))
                    .or_else(|| search(std::env::split_paths(&places.path()).collect()))
                    .ok_or(Unfound::NotFound)?;
                (found, None)
            }
        };
        Ok(Runnable {
            program,
            script,
            args: self.args.clone(),
        })
    }
}

/// The folders a project installs `project` commands to, from the folder of
/// `file` up to `project_root`, nearest first.
fn project_dirs(
    project: ProjectFolders,
    file: &Path,
    project_root: &Path,
    platform: Platform,
) -> Vec<PathBuf> {
    let venv = if platform.is_windows() {
        "Scripts"
    } else {
        "bin"
    };
    let mut dirs = Vec::new();
    for folder in detect::folders_up_to(file, project_root) {
        let node = folder.join("node_modules").join(".bin");
        match project {
            ProjectFolders::None => {}
            ProjectFolders::Node => dirs.push(node),
            ProjectFolders::Python => {
                dirs.push(folder.join(".venv").join(venv));
                dirs.push(folder.join("venv").join(venv));
                dirs.push(node);
            }
        }
    }
    dirs
}

/// `arg` with VS Code's placeholders filled, each once: what a file's path
/// holds is never filled again. An unknown one stays as written.
fn fill(arg: &str, file: &Path, indent: Indent) -> OsString {
    let mut out = OsString::new();
    let mut rest = arg;
    while let Some(at) = rest.find("${") {
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        out.push(&rest[..at]);
        match &after[..end] {
            "file" => out.push(file),
            "fileDirname" => out.push(file.parent().map_or(OsStr::new(""), Path::as_os_str)),
            "tabSize" => out.push(indent.tab_size.to_string()),
            "insertSpaces" => out.push(indent.insert_spaces.to_string()),
            _ => out.push(&rest[at..at + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    out.push(rest);
    out
}

impl Runnable {
    /// `text` (of `file`) formatted: the program reads it on its input and
    /// writes the result, run in `project_root`. Stopped after `limit` or by
    /// `cancel` ([`Error::Stopped`]); an error is the program's first error
    /// line ([`Error::Failed`]), said of `name`.
    #[allow(clippy::too_many_arguments)]
    pub fn format(
        &self,
        name: &str,
        file: &Path,
        project_root: &Path,
        text: &str,
        indent: Indent,
        limit: Duration,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        let mut args: Vec<OsString> = self.script.iter().map(OsString::from).collect();
        args.extend(self.args.iter().map(|arg| fill(arg, file, indent)));
        let output = process::run(
            &self.program,
            &args,
            project_root,
            Some(text),
            limit,
            cancel,
        )?;
        if output.code != Some(0) {
            let said = if output.stderr.trim().is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            return Err(Error::Failed(
                prettier::first_line_of_error(said, file)
                    .unwrap_or_else(|| format!("{name} did not say why")),
            ));
        }
        // Nothing back for a text that has something: never taken for the
        // formatted file.
        if output.stdout.is_empty() && !text.trim().is_empty() {
            return Err(Error::Failed(format!("{name} returned no text")));
        }
        Ok(output.stdout)
    }
}

// The stand-in programs are shell scripts.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// The formatter's program, which is the extension's download, a script Node.js runs or a
    /// command by its name (in the project's folders from the file's up, then on `PATH`), reads the
    /// unsaved text on its input in the project root, with VS Code's placeholders filled; its
    /// failure is its first error line, as Prettier's is.
    #[test]
    fn formatter_from_an_extension_reads_stdin() {
        let dir = TempDir::new("external");
        // Saved otherwise: what is formatted is the text given.
        let file = dir.write("scripts/build.sh", "saved\n");
        let places = Places {
            tools: Default::default(),
            path: Some(dir.path().join("bin").into()),
        };
        let find = |program: FormatterProgram| {
            let formatter = ExtensionFormatter {
                program,
                args: Vec::new(),
            };
            formatter
                .find(&file, dir.path(), &places, Platform::native())
                .map(|found| (found.program, found.script))
        };
        let download = |program: Option<&PathBuf>, with_node| {
            find(FormatterProgram::Download {
                program: program.cloned(),
                with_node,
            })
        };
        let shfmt = dir.stand_in("tools/shfmt", "tr a-z A-Z < input.txt");
        assert_eq!(download(Some(&shfmt), false), Ok((shfmt.clone(), None)));
        assert_eq!(download(None, false), Err(Unfound::NotFound));
        assert_eq!(download(Some(&shfmt), true), Err(Unfound::NeedsNode));
        let node = dir.script("bin/node", "#!/bin/sh\n");
        assert_eq!(
            download(Some(&shfmt), true),
            Ok((node, Some(shfmt.clone())))
        );

        let named = |project| {
            let found = find(FormatterProgram::Name {
                name: "fmt".into(),
                project,
            });
            found.map(|(program, _)| program)
        };
        assert_eq!(named(ProjectFolders::Node), Err(Unfound::NotFound));
        let on_path = dir.script("bin/fmt", "#!/bin/sh\n");
        let in_venv = dir.script(".venv/bin/fmt", "#!/bin/sh\n");
        assert_eq!(named(ProjectFolders::None), Ok(on_path.clone()));
        assert_eq!(named(ProjectFolders::Node), Ok(on_path));
        assert_eq!(named(ProjectFolders::Python), Ok(in_venv));
        let nearer = dir.script("scripts/node_modules/.bin/fmt", "#!/bin/sh\n");
        assert_eq!(named(ProjectFolders::Node), Ok(nearer.clone()));
        assert_eq!(named(ProjectFolders::Python), Ok(nearer));

        let format = |program: &PathBuf, script: Option<PathBuf>, args: &[&str]| {
            let runnable = Runnable {
                program: program.clone(),
                script,
                args: args.iter().map(|arg| arg.to_string()).collect(),
            };
            runnable.format(
                "shfmt",
                &file,
                dir.path(),
                "echo hi\n",
                Indent {
                    tab_size: 4,
                    insert_spaces: true,
                },
                glint_platform::timing::HANG_GUARD,
                &Cancel::default(),
            )
        };
        let args = [
            "-filename",
            "${file}",
            "-dir=${fileDirname}",
            "-i=${tabSize}",
            "${insertSpaces}",
            "${other}",
            "-",
        ];
        assert_eq!(format(&shfmt, None, &args), Ok("ECHO HI\n".into()));
        let ran = dir.ran();
        assert_eq!(
            ran.args(),
            [
                "-filename",
                "./scripts/build.sh",
                "-dir=./scripts",
                "-i=4",
                "true",
                "${other}",
                "-"
            ]
        );
        assert_eq!(ran.cwd, ".");
        // Node.js gets the script before the formatter's own arguments.
        let script = dir.path().join("fmt.js");
        assert_eq!(
            format(&shfmt, Some(script), &["-w"]),
            Ok("ECHO HI\n".into())
        );
        assert_eq!(dir.ran().args(), ["./fmt.js", "-w"]);
        for (body, error) in [
            (
                "echo './scripts/build.sh: 1:6: unexpected newline' >&2; echo more >&2; exit 1",
                "1:6: unexpected newline",
            ),
            ("exit 1", "shfmt did not say why"),
            // Nothing back for a text that has something is never the formatted file.
            ("", "shfmt returned no text"),
        ] {
            assert_eq!(
                format(&dir.stand_in("tools/broken", body), None, &[]),
                Err(Error::Failed(error.into()))
            );
        }
    }
}
