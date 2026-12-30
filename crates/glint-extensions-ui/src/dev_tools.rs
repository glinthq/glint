//! The tools Glint's code drives, in the app: Prettier, Biome and Ruff, whose programs installed
//! extensions give, and the formatters extensions declare. This module hands both to `glint_lint`
//! for one window (an extension its project turns off gives nothing there), and knows whether
//! Node.js is there for a program that needs it.
//!
//! Installing, updating and removing the tools is the extensions' own
//! (`store_install.rs`); the workspace follows what is installed
//! (`workspace/dev_tools.rs`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

use glint_extensions::glint::download::{self, System};
use glint_extensions::glint::installed::Installed;
use glint_extensions::glint::manifest::{FormatterProgram, Project};
use glint_extensions::tools::Tool;
use glint_lint::ToolProgram;
use glint_lint::external::{ExtensionFormatter, FormatterProgram as Program, ProjectFolders};
use gpui_kit::{App, Global};

use glint_base::extensions;

/// "Extensions: Show Tools".
pub const SHOW_TOOLS_COMMAND: &str = "glint.extensions.showTools";

/// "Tools: Install Tool".
pub const INSTALL_COMMAND: &str = "glint.tools.install";

/// Node.js's install guide: the one the agents' "Needs Node.js" card opens.
pub const NODE_GUIDE: &str = glint_agent::acp::launch::NODE_GUIDE;

/// What the app knows about running the tools (a GPUI global).
#[derive(Default)]
pub struct DevTools {
    /// `PATH` for finding programs (`None`: the login shell's).
    pub path: Option<OsString>,
    /// Node.js is never looked for (screenshots set what it says).
    pub fixed: bool,
    /// Whether Node.js is there (`None`: not looked for yet).
    pub node: Option<bool>,
    /// How many times the installed extensions were looked through.
    looks: std::cell::Cell<usize>,
}

impl Global for DevTools {}

/// Looks for programs on `path` from now on (tests: a `PATH` of stand-ins).
/// Forgets what was known.
pub fn configure(path: Option<OsString>, cx: &mut App) {
    cx.set_global(DevTools {
        path,
        ..DevTools::default()
    });
}

/// What the screenshots show: Node.js there or not, never looked for.
pub fn preview(node: bool, cx: &mut App) {
    let path = cx
        .try_global::<DevTools>()
        .and_then(|tools| tools.path.clone());
    cx.set_global(DevTools {
        path,
        fixed: true,
        node: Some(node),
        ..DevTools::default()
    });
}

/// Whether Node.js is there, as far as it was looked for.
pub fn node(cx: &App) -> Option<bool> {
    cx.try_global::<DevTools>().and_then(|tools| tools.node)
}

/// How many times the installed extensions were looked through for a window,
/// which reads files (tests: drawing must not).
pub fn looks(cx: &App) -> usize {
    cx.try_global::<DevTools>()
        .map_or(0, |tools| tools.looks.get())
}

/// The installed extensions that give something in a window of the project at
/// `root`, in the order they were installed: one it turns off, one being
/// uninstalled and one that does not read give nothing.
fn giving(root: Option<&Path>, cx: &App) -> Vec<Installed> {
    if let Some(tools) = cx.try_global::<DevTools>() {
        tools.looks.set(tools.looks.get() + 1);
    }
    let off = extensions::disabled_for(root, cx);
    let removing = extensions::removing(cx);
    extensions::glint_extensions(cx)
        .iter()
        .filter(|listed| {
            let id = &listed.record.id;
            !off.contains(id) && !removing.contains(id)
        })
        .filter_map(|listed| listed.extension.as_ref().ok().cloned())
        .collect()
}

/// The program of `installed`'s download `name` on this machine, when it is
/// there.
fn downloaded(installed: &Installed, name: &str) -> Option<ToolProgram> {
    let download = installed.manifest.download(name)?;
    let fetched = download::fetched(download, System::native()?, &installed.downloads)?;
    Some(ToolProgram {
        program: fetched.program,
        with_node: download.runs_with_node,
    })
}

/// The programs of the tools the installed extensions give, by tool id, for a
/// window of the project at `root`. When two give one tool, the one installed
/// first does. A tool an earlier Glint installed runs from where that Glint
/// put it, until the store's version is installed.
pub fn tool_programs(root: Option<&Path>, cx: &App) -> BTreeMap<String, ToolProgram> {
    let dir = extensions::glint_extensions_dir(cx);
    let mut out = BTreeMap::new();
    for installed in giving(root, cx) {
        for contribution in &installed.manifest.tools {
            let id = contribution.tool.id();
            if out.contains_key(id) {
                continue;
            }
            let program = if installed.earlier {
                dir.as_deref().and_then(|dir| {
                    glint_extensions::tools::earlier_program(dir, contribution.tool).map(
                        |program| ToolProgram {
                            program,
                            with_node: contribution.tool == Tool::Prettier,
                        },
                    )
                })
            } else {
                downloaded(&installed, &contribution.download)
            };
            if let Some(program) = program {
                out.insert(id.to_string(), program);
            }
        }
    }
    out
}

/// Where `glint_lint` looks for programs besides a project: `tools`, what the
/// extensions give ([`tool_programs`]), and `PATH`.
pub fn places(tools: BTreeMap<String, ToolProgram>, cx: &App) -> glint_lint::Places {
    glint_lint::Places {
        tools,
        path: cx
            .try_global::<DevTools>()
            .and_then(|tools| tools.path.clone()),
    }
}

/// What installed extensions would give a window and do not, because they are turned off there:
/// said as turned off, with Enable, never as not installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnedOff {
    /// A tool's id, and the extension that gives it.
    pub tools: BTreeMap<String, String>,
    /// A formatter's id, and the formatter.
    pub formatters: BTreeMap<String, TurnedOffFormatter>,
}

/// A formatter of an extension that is turned off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnedOffFormatter {
    /// Its name.
    pub name: String,
    /// The extension that declares it.
    pub extension: String,
    /// The LSP language ids it formats.
    pub languages: Vec<String>,
}

/// The tools and formatters of the extensions turned off in a window of the
/// project at `root` that no extension left on gives.
pub fn turned_off(root: Option<&Path>, cx: &App) -> TurnedOff {
    let off = extensions::disabled_for(root, cx);
    let removing = extensions::removing(cx);
    let on = giving(root, cx);
    let mut out = TurnedOff::default();
    for listed in extensions::glint_extensions(cx).iter() {
        let id = &listed.record.id;
        if !off.contains(id) || removing.contains(id) {
            continue;
        }
        let Ok(installed) = &listed.extension else {
            continue;
        };
        for given in &installed.manifest.tools {
            let tool = given.tool;
            if !on
                .iter()
                .any(|other| other.manifest.tools.iter().any(|t| t.tool == tool))
            {
                out.tools
                    .entry(tool.id().to_string())
                    .or_insert_with(|| id.clone());
            }
        }
        for formatter in &installed.manifest.formatters {
            if !on.iter().any(|other| {
                other
                    .manifest
                    .formatters
                    .iter()
                    .any(|f| f.id == formatter.id)
            }) {
                out.formatters
                    .entry(formatter.id.clone())
                    .or_insert_with(|| TurnedOffFormatter {
                        name: formatter.name.clone(),
                        extension: id.clone(),
                        languages: formatter.languages.clone(),
                    });
            }
        }
    }
    out
}

/// A formatter an installed extension declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledFormatter {
    /// What `editor.defaultFormatter` names it by.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The LSP language ids it formats.
    pub languages: Vec<String>,
    /// How it runs.
    pub run: ExtensionFormatter,
}

/// The formatters of the installed extensions, for a window of the project at
/// `root`. When two have one id, the one installed first is it.
pub fn formatters(root: Option<&Path>, cx: &App) -> Vec<InstalledFormatter> {
    let mut out: Vec<InstalledFormatter> = Vec::new();
    for installed in giving(root, cx) {
        for formatter in &installed.manifest.formatters {
            if out.iter().any(|known| known.id == formatter.id) {
                continue;
            }
            let program = match &formatter.program {
                FormatterProgram::Download(name) => {
                    let found = downloaded(&installed, name);
                    let with_node = installed
                        .manifest
                        .download(name)
                        .is_some_and(|download| download.runs_with_node);
                    Program::Download {
                        program: found.map(|found| found.program),
                        with_node,
                    }
                }
                FormatterProgram::Name { name, project } => Program::Name {
                    name: name.clone(),
                    project: match project {
                        Project::None => ProjectFolders::None,
                        Project::Node => ProjectFolders::Node,
                        Project::Python => ProjectFolders::Python,
                    },
                },
            };
            out.push(InstalledFormatter {
                id: formatter.id.clone(),
                name: formatter.name.clone(),
                languages: formatter.languages.clone(),
                run: ExtensionFormatter {
                    program,
                    args: formatter.args.clone(),
                },
            });
        }
    }
    out
}
