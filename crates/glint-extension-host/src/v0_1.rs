//! API v0.1: the world `glint:extension@0.1.0` (`wit/v0.1/extension.wit`) and the host functions,
//! with the permissions checked before anything is done.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Component, Path, PathBuf};

use wasmtime::component::Linker;

use crate::paths::{given_as, guest_text, local, plain};
use crate::state::{Kind, State};
use crate::{Document, Level, PickItem, ServiceError, TextEdit};

// The WIT documents each record as a whole. Bindgen leaves its fields bare.
#[allow(missing_docs)]
pub mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.1/extension.wit",
        world: "extension",
    });
}

pub(crate) use bindings::Extension as Bindings;
pub(crate) use bindings::ExtensionPre as BindingsPre;
pub(crate) use bindings::glint::extension::types;

use bindings::glint::extension::host;

/// The most of a file `read-file` returns. More would only fill the extension's memory.
pub(crate) const LARGEST_FILE: u64 = 64 * 1024 * 1024;

/// Glint's host functions as the WIT has them, for the versions after this one: their `host` is
/// the same interface under another version.
pub(crate) use bindings::glint::extension::host::Host as HostFunctions;

/// Adds Glint's API v0.1 to `linker`.
pub(crate) fn add_to_linker(linker: &mut Linker<State>) -> wasmtime::Result<()> {
    Bindings::add_to_linker::<State, wasmtime::component::HasSelf<State>>(linker, |state| state)
}

impl From<types::Level> for Level {
    fn from(level: types::Level) -> Self {
        match level {
            types::Level::Info => Level::Info,
            types::Level::Warning => Level::Warning,
            types::Level::Error => Level::Error,
        }
    }
}

/// `path` with `.` and `..` taken out, by its text alone; `None` when `..` would leave
/// the root.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// What a function of the WIT with a `result<_, string>` returns: the extension gets the
/// error's text, and only its text.
pub(crate) type Answer<T> = Result<T, String>;

/// Why a host function did not do what the extension asked.
#[derive(Debug, thiserror::Error)]
enum Error {
    /// Its permissions do not allow it, or it is out of the open projects. The text is in the
    /// extension's log too.
    #[error("not permitted: {0}")]
    Refused(String),
    /// A file of an open project could not be looked at or read.
    #[error("cannot {verb} {path}: {source}")]
    File {
        /// What was asked: `read`, `open`.
        verb: &'static str,
        /// The path as the extension wrote it.
        path: String,
        /// Why.
        source: std::io::Error,
    },
    /// A folder, a pipe or a device.
    #[error("cannot read {0}: it is not a file")]
    NotAFile(String),
    /// More than [`LARGEST_FILE`].
    #[error(
        "cannot read {path}: it is larger than {} MB, the most an extension reads",
        LARGEST_FILE / (1024 * 1024)
    )]
    TooLarge {
        /// The path as the extension wrote it.
        path: String,
    },
    /// Not UTF-8.
    #[error("cannot read {path}: it is not text")]
    NotText {
        /// The path as the extension wrote it.
        path: String,
        /// Where it stops being text.
        source: std::string::FromUtf8Error,
    },
    /// A download's folder cannot be given as text.
    #[error("the folder of {0} has a path that is not UTF-8")]
    Folder(String),
    /// The file is not what the extension read any more.
    #[error("cannot edit {0}: it changed since it was read")]
    Changed(String),
    /// The app did not do it.
    #[error("{0}")]
    Service(#[source] ServiceError),
}

/// Why a path is not a file of an open project.
enum Outside {
    /// It is out of every open project, or the extension may not ask.
    Refused,
    /// It is in one, but cannot be read.
    Unreadable(std::io::Error),
}

/// A file of an open project.
struct Found {
    /// Its path with links resolved.
    real: PathBuf,
    /// Its path from the project's folder as the app gave it, which is how the app knows its
    /// documents: links are not resolved.
    spelled: PathBuf,
}

/// The file `path` names, when it lies inside the project folder `root` (as the app
/// gave it) both by its text and with links resolved. By its text first, so that nothing
/// out of the project is even looked at; then with links resolved, so that a link in the
/// project cannot lead out of it.
fn within(root: &Path, path: &Path) -> Result<Found, Outside> {
    let real_root = root.canonicalize().map_err(|_| Outside::Refused)?;
    let lexical = normalized(path).ok_or(Outside::Refused)?;
    // The extension spells a path as the host gave it, without `\\?\`; the app may give
    // the project with it. Both spellings of each are compared.
    let plain_lexical = plain(&lexical);
    let inside = [root, real_root.as_path()].into_iter().find_map(|root| {
        lexical
            .strip_prefix(root)
            .or_else(|_| plain_lexical.strip_prefix(plain(root)))
            .ok()
    });
    let Some(inside) = inside else {
        return Err(Outside::Refused);
    };
    let real = lexical.canonicalize().map_err(Outside::Unreadable)?;
    if !real.starts_with(&real_root) {
        return Err(Outside::Refused);
    }
    Ok(Found {
        real,
        spelled: root.join(inside),
    })
}

/// The text of the file `real`, which the extension named `shown`: a plain file (a pipe
/// or a device could hold the thread where no time limit reaches), of at most
/// [`LARGEST_FILE`] bytes, in UTF-8.
fn read_text(real: &Path, shown: &str) -> Result<String, Error> {
    use std::io::Read;
    let cannot = |source| Error::File {
        verb: "read",
        path: shown.to_string(),
        source,
    };
    let metadata = std::fs::metadata(real).map_err(cannot)?;
    if !metadata.is_file() {
        return Err(Error::NotAFile(shown.to_string()));
    }
    if metadata.len() > LARGEST_FILE {
        return Err(Error::TooLarge {
            path: shown.to_string(),
        });
    }
    let mut bytes = Vec::new();
    std::fs::File::open(real)
        .and_then(|file| file.take(LARGEST_FILE + 1).read_to_end(&mut bytes))
        .map_err(cannot)?;
    // It grew while it was read.
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LARGEST_FILE {
        return Err(Error::TooLarge {
            path: shown.to_string(),
        });
    }
    String::from_utf8(bytes).map_err(|source| Error::NotText {
        path: shown.to_string(),
        source,
    })
}

/// A mark of a file's text, to tell whether it is still the same: an extension may read a
/// whole project, whose text is not kept for the edits it may make.
fn mark_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl State {
    /// The open project `project` names, as the app gave it.
    fn open_project(&self, project: &str) -> Option<PathBuf> {
        let project = local(project).canonicalize().ok()?;
        self.context
            .host
            .services
            .projects()
            .into_iter()
            .find(|open| open.canonicalize().is_ok_and(|real| real == project))
    }

    fn read_file(&mut self, project: &str, path: &str) -> Result<String, Error> {
        self.not_drawing(&format!("read {path}"))?;
        let refused = || self.refused(format!("read {path}"));
        if !self.context.info.permissions.project_files {
            return Err(refused());
        }
        let Some(root) = self.open_project(project) else {
            return Err(refused());
        };
        match within(&root, &root.join(local(path))) {
            Ok(Found { real, spelled }) => {
                let text = read_text(&real, path)?;
                if self.kind() == Kind::Command {
                    self.documents.retain(|given| *given != spelled);
                    self.files.insert(spelled, mark_of(&text));
                }
                Ok(text)
            }
            Err(Outside::Refused) => Err(refused()),
            Err(Outside::Unreadable(source)) => Err(Error::File {
                verb: "read",
                path: path.to_string(),
                source,
            }),
        }
    }

    /// The refusal of `what`, told to the extension's log.
    fn refused(&self, what: String) -> Error {
        let refused = Error::Refused(what);
        self.context.refuse(&refused.to_string());
        refused
    }

    fn download(&mut self, name: &str) -> Result<String, Error> {
        self.not_drawing(&format!("download {name}"))?;
        if !self
            .context
            .info
            .downloads
            .iter()
            .any(|known| known == name)
        {
            return Err(self.refused(format!("download {name}")));
        }
        let id = self.context.info.id.clone();
        let folder = self
            .uncounted(|context| context.host.services.download(&id, name))
            .map_err(Error::Service)?;
        let given = guest_text(&folder).ok_or_else(|| Error::Folder(name.to_string()))?;
        self.context.remember_download(folder);
        Ok(given)
    }

    fn apply_edits(&mut self, path: &str, edits: &[TextEdit]) -> Result<(), Error> {
        self.in_command("edits")?;
        let asked = local(path);
        let found = self.project_file(&asked).ok();
        let given = given_as(&asked, &self.documents).or_else(|| {
            let spelled = &found.as_ref()?.spelled;
            self.documents.contains(spelled).then(|| spelled.clone())
        });
        let id = &self.context.info.id;
        let services = &self.context.host.services;
        if let Some(given) = given {
            return services
                .apply_edits(id, &given, None, edits)
                .map_err(Error::Service);
        }
        // Only what it was given or read itself: the edits are about a text it has, and
        // another file is one its permissions may not let it see.
        let read = found.and_then(|found| Some((*self.files.get(&found.spelled)?, found)));
        let Some((mark, Found { real, spelled })) = read else {
            return Err(self.refused(format!("edit {path}")));
        };
        let text = read_text(&real, path)?;
        if mark_of(&text) != mark {
            return Err(Error::Changed(path.to_string()));
        }
        services
            .apply_edits(id, &spelled, Some(&text), edits)
            .map_err(Error::Service)?;
        // The next edits are about the document as these left it.
        self.files.remove(&spelled);
        self.documents.push(spelled);
        Ok(())
    }

    fn open(&self, path: &str, offset: Option<u64>) -> Result<(), Error> {
        self.in_command("opening a file")?;
        // An opened file becomes the active document, which a command reads: so the
        // project's files only, with the `files` permission, as `read-file`.
        let refused = || self.refused(format!("open {path}"));
        if !self.context.info.permissions.project_files {
            return Err(refused());
        }
        let asked = local(path);
        match self.project_file(&asked) {
            Ok(Found { spelled, .. }) => {
                let path = given_as(&asked, &self.documents).unwrap_or(spelled);
                self.context
                    .host
                    .services
                    .open(&self.context.info.id, &path, offset)
                    .map_err(Error::Service)
            }
            Err(Outside::Refused) => Err(refused()),
            Err(Outside::Unreadable(source)) => Err(Error::File {
                verb: "open",
                path: path.to_string(),
                source,
            }),
        }
    }

    /// The file of an open project the absolute path `path` names.
    fn project_file(&self, path: &Path) -> Result<Found, Outside> {
        if !path.is_absolute() {
            return Err(Outside::Refused);
        }
        let mut unreadable = None;
        for root in self.context.host.services.projects() {
            match within(&root, path) {
                Ok(found) => return Ok(found),
                Err(Outside::Unreadable(error)) => unreadable = Some(error),
                Err(Outside::Refused) => {}
            }
        }
        Err(unreadable.map_or(Outside::Refused, Outside::Unreadable))
    }

    /// Refuses `what` while the extension draws: a picture is made of the file's text, so
    /// opening a file reads no other one, asks nothing and fetches nothing.
    fn not_drawing(&self, what: &str) -> Result<(), Error> {
        if !matches!(
            self.kind(),
            Kind::Draw | Kind::Edit | Kind::Move | Kind::Panel
        ) {
            return Ok(());
        }
        Err(self.refused(format!("{what} while drawing")))
    }

    /// Refuses `what`, a function only commands have, in another call.
    fn in_command(&self, what: &str) -> Result<(), Error> {
        if self.kind() == Kind::Command {
            return Ok(());
        }
        Err(self.refused(format!("{what} outside a command")))
    }
}

impl types::Host for State {}

impl host::Host for State {
    fn platform(&mut self) -> types::Platform {
        let (os, arch) = &self.context.host.system;
        types::Platform {
            os: os.clone(),
            arch: arch.clone(),
        }
    }

    fn log(&mut self, level: types::Level, message: String) {
        self.context.log(level.into(), &message);
    }

    fn setting(&mut self, key: String) -> Option<String> {
        let own = key
            .strip_prefix(self.context.info.id.as_str())
            .is_some_and(|rest| rest.starts_with('.'));
        if !own {
            self.context
                .refuse(&format!("not permitted: setting {key}"));
            return None;
        }
        if self.kind() == Kind::Panel {
            return self
                .context
                .host
                .services
                .panel_setting(&self.context.info.id, &key);
        }
        self.context
            .host
            .services
            .setting(&self.context.info.id, &key)
    }

    fn download(&mut self, name: String) -> Answer<String> {
        State::download(self, &name).map_err(|error| error.to_string())
    }

    fn which(&mut self, project: String, name: String) -> Option<String> {
        if self.not_drawing(&format!("find {name}")).is_err() {
            return None;
        }
        if !self.context.info.permissions.programs.contains(&name) {
            self.context.refuse(&format!("not permitted: find {name}"));
            return None;
        }
        let Some(root) = self.open_project(&project) else {
            self.context
                .refuse(&format!("not permitted: find {name} in {project}"));
            return None;
        };
        let found = self.context.host.services.which(&root, &name)?;
        guest_text(&found)
    }

    fn read_file(&mut self, project: String, path: String) -> Answer<String> {
        State::read_file(self, &project, &path).map_err(|error| error.to_string())
    }

    fn active_document(&mut self) -> Option<types::Document> {
        if self.in_command("the active document").is_err() {
            return None;
        }
        let Document {
            path,
            language,
            text,
            selections,
        } = self
            .context
            .host
            .services
            .active_document(&self.context.info.id)?;
        self.documents.retain(|given| *given != path);
        self.documents.push(path.clone());
        self.files.remove(&path);
        Some(types::Document {
            path: guest_text(&path).unwrap_or_else(|| path.to_string_lossy().into_owned()),
            language,
            text,
            selections,
        })
    }

    fn apply_edits(&mut self, path: String, edits: Vec<types::TextEdit>) -> Answer<()> {
        let edits: Vec<TextEdit> = edits
            .into_iter()
            .map(|edit| TextEdit {
                start: edit.start,
                end: edit.end,
                text: edit.text,
            })
            .collect();
        State::apply_edits(self, &path, &edits).map_err(|error| error.to_string())
    }

    fn notify(
        &mut self,
        level: types::Level,
        message: String,
        buttons: Vec<String>,
    ) -> Option<u32> {
        if self.not_drawing("a notification").is_err() {
            return None;
        }
        let id = self.context.info.id.clone();
        self.uncounted(|context| {
            context
                .host
                .services
                .notify(&id, level.into(), &message, &buttons)
        })
    }

    fn pick(&mut self, title: String, items: Vec<types::PickItem>) -> Option<u32> {
        // A list takes the keyboard: it opens only where the person ran a command.
        if self.in_command("a pick list").is_err() {
            return None;
        }
        let id = self.context.info.id.clone();
        let items: Vec<PickItem> = items
            .into_iter()
            .map(|item| PickItem {
                label: item.label,
                detail: item.detail,
            })
            .collect();
        self.uncounted(|context| context.host.services.pick(&id, &title, &items))
    }

    fn open(&mut self, path: String, offset: Option<u64>) -> Answer<()> {
        State::open(self, &path, offset).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file an extension cannot read says which one and why, and a missing one keeps the system's
    /// kind.
    #[test]
    fn only_text_files_up_to_64_mb_are_read() {
        let folder = glint_platform::temp::run_dir("glint-host-read");
        std::fs::create_dir_all(folder.join("folder")).expect("a folder");
        std::fs::write(folder.join("bytes"), [b'a', 0xff]).expect("a file that is not text");
        std::fs::File::create(folder.join("large"))
            .and_then(|file| file.set_len(64 * 1024 * 1024 + 1))
            .expect("a file too large");
        let read = |name: &str| read_text(&folder.join(name), name).expect_err(name);

        let Error::File { source, path, .. } = read("missing") else {
            panic!("a missing file is the system's error");
        };
        assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(path, "missing");
        let Error::NotText { source, .. } = read("bytes") else {
            panic!("bytes that are not text are an error of their own");
        };
        assert_eq!(source.utf8_error().valid_up_to(), 1);
        for (name, words) in [
            ("bytes", "cannot read bytes: it is not text"),
            ("folder", "cannot read folder: it is not a file"),
            (
                "large",
                "cannot read large: it is larger than 64 MB, the most an extension reads",
            ),
        ] {
            assert_eq!(read(name).to_string(), words);
        }

        // A pipe has no end until someone writes to it: reading it would hold the
        // extension's thread where no time limit reaches.
        #[cfg(unix)]
        {
            use glint_platform::process::{Spawn, command};
            let made = command("mkfifo")
                .arg(folder.join("pipe"))
                .output_alone()
                .expect("mkfifo runs");
            assert!(made.status.success(), "mkfifo: {made:?}");
            assert_eq!(
                read("pipe").to_string(),
                "cannot read pipe: it is not a file"
            );
        }
        std::fs::remove_dir_all(&folder).ok();
    }
}
