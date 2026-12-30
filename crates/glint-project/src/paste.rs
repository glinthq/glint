//! Cut, copy and paste of files and folders: which entries go where, and doing it.
//!
//! [`plan`] decides, without touching the disk, what a paste of `sources` into a folder does
//! with each entry: copy it (under a free name when the name is taken), move it, leave it
//! where it is, or ask because a moved entry's name is taken. [`run`] then carries the plan
//! out. Both take absolute paths, not tree nodes, because the clipboard outlives a tree and
//! crosses project windows, and [`run`] is blocking so a caller can put a large copy on a
//! background thread.
//!
//! ```no_run
//! use glint_project::paste::{self, Mode, Resolution};
//! use std::path::{Path, PathBuf};
//! let sources = vec![PathBuf::from("/project/src/main.rs")];
//! let steps = paste::plan(&sources, Path::new("/project/out"), Mode::Copy)?;
//! // Ask the person about a clash (only moves have them); skip it here.
//! let done = paste::run(&steps, |_| Resolution::Skip);
//! assert_eq!(done.pasted, vec![PathBuf::from("/project/out/main.rs")]);
//! # Ok::<(), glint_project::Error>(())
//! ```

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};
use crate::fs_ops;

/// The [`Error::InvalidName`] reason [`plan`] gives for a folder pasted into itself or a
/// folder inside it.
pub const INTO_ITSELF: &str = "cannot paste a folder into itself";

/// Whether a paste copies the entries or moves them (after Cut).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Copy: the sources stay.
    Copy,
    /// Move: the sources go (Cut, then Paste).
    Move,
}

/// What a paste does with one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Copy `from` to `to` (a free name was picked when the entry's own name is taken).
    Copy {
        /// The source.
        from: PathBuf,
        /// Where the copy goes.
        to: PathBuf,
    },
    /// Move `from` to `to`.
    Move {
        /// The source.
        from: PathBuf,
        /// The new place.
        to: PathBuf,
    },
    /// Move `from` to `to`, where an entry of that name already is: the person decides
    /// (see [`Resolution`]).
    Clash {
        /// The source.
        from: PathBuf,
        /// The place, taken.
        to: PathBuf,
    },
    /// Nothing to do: a cut entry pasted into the folder it is in.
    Stay {
        /// The entry.
        path: PathBuf,
    },
}

/// The person's answer for a [`Step::Clash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Move the old entry to the Trash (or delete it) and move the new one in. When the new
    /// one cannot be moved, the old one stays.
    Replace {
        /// Delete the old entry permanently instead of moving it to the Trash.
        permanently: bool,
    },
    /// Leave both where they are.
    Skip,
}

/// What [`run`] did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Where each pasted entry is now, in the plan's order.
    pub pasted: Vec<PathBuf>,
    /// Each moved entry: its old and new path (open tabs follow these).
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// The first failure; the steps before it are done, the ones after it were still tried.
    pub error: Option<Error>,
}

/// Plans a paste of `sources` into the folder `dest`.
///
/// Sources that no longer exist are left out, and so is any source inside another source
/// (copying `src/` and `src/a.rs` copies `src/` once). A folder pasted into itself or a
/// folder inside it is an error and nothing is planned. An empty plan means nothing is
/// left to paste.
pub fn plan(sources: &[PathBuf], dest: &Path, mode: Mode) -> Result<Vec<Step>> {
    let dest_meta = dest.metadata().map_err(|e| Error::io(dest, e))?;
    if !dest_meta.is_dir() {
        return Err(Error::InvalidName {
            name: dest.display().to_string(),
            reason: "not a directory",
        });
    }
    let existing: Vec<&PathBuf> = sources
        .iter()
        .filter(|p| p.symlink_metadata().is_ok())
        .collect();
    let topmost: Vec<&PathBuf> = existing
        .iter()
        .copied()
        .filter(|p| !existing.iter().any(|q| *q != *p && p.starts_with(q)))
        .fold(Vec::new(), |mut out, p| {
            if !out.contains(&p) {
                out.push(p);
            }
            out
        });
    for source in &topmost {
        if dest.starts_with(source) {
            return Err(Error::InvalidName {
                name: file_name(source),
                reason: INTO_ITSELF,
            });
        }
    }
    let mut steps = Vec::with_capacity(topmost.len());
    for from in topmost {
        let name = file_name(from);
        let to = dest.join(&name);
        let same_place = from.parent() == Some(dest);
        // Only an entry the person did not pick may be replaced: never one of the pasted
        // entries themselves, one an earlier step puts there, or a folder that holds a
        // pasted entry. Those get a free name instead, so nothing of theirs is lost.
        let own = |to: &Path| {
            planned(&steps, to)
                || sources
                    .iter()
                    .any(|s| s.starts_with(to) && s.symlink_metadata().is_ok())
        };
        let step = match mode {
            Mode::Move if same_place => Step::Stay { path: from.clone() },
            Mode::Move if own(&to) => Step::Move {
                from: from.clone(),
                to: free_copy_name(dest, &name, &steps),
            },
            Mode::Move if exists(&to) => Step::Clash {
                from: from.clone(),
                to,
            },
            Mode::Move => Step::Move {
                from: from.clone(),
                to,
            },
            Mode::Copy => {
                let to = if exists(&to) || planned(&steps, &to) {
                    free_copy_name(dest, &name, &steps)
                } else {
                    to
                };
                Step::Copy {
                    from: from.clone(),
                    to,
                }
            }
        };
        steps.push(step);
    }
    Ok(steps)
}

/// Carries out `steps` (from [`plan`]), asking `resolve` for each [`Step::Clash`]. Blocking:
/// a copy of a large folder takes as long as the disk does.
pub fn run(steps: &[Step], mut resolve: impl FnMut(&Step) -> Resolution) -> Outcome {
    let mut outcome = Outcome::default();
    for step in steps {
        let done = match step {
            Step::Copy { from, to } => fs_ops::copy(from, to).map(|()| Some(to.clone())),
            Step::Move { from, to } => move_entry(from, to).map(|()| {
                outcome.moved.push((from.clone(), to.clone()));
                Some(to.clone())
            }),
            Step::Clash { from, to } => match resolve(step) {
                Resolution::Skip => Ok(None),
                Resolution::Replace { permanently } => {
                    replace_entry(from, to, permanently).map(|leftover| {
                        if outcome.error.is_none() {
                            outcome.error = leftover;
                        }
                        outcome.moved.push((from.clone(), to.clone()));
                        Some(to.clone())
                    })
                }
            },
            Step::Stay { path } => Ok(Some(path.clone())),
        };
        match done {
            Ok(Some(path)) => outcome.pasted.push(path),
            Ok(None) => {}
            Err(err) => {
                if outcome.error.is_none() {
                    outcome.error = Some(err);
                }
            }
        }
    }
    outcome
}

/// Whether any step of `steps` needs the person's answer.
pub fn has_clash(steps: &[Step]) -> bool {
    steps.iter().any(|s| matches!(s, Step::Clash { .. }))
}

/// Moves `from` to `to`; across file systems (another disk, another volume) the rename the
/// system refuses becomes a copy and a delete.
fn move_entry(from: &Path, to: &Path) -> Result<()> {
    match fs_ops::rename(from, to) {
        Err(Error::Io { source, .. }) if is_cross_device(&source) => {
            fs_ops::copy(from, to)?;
            fs_ops::delete(from)
        }
        other => other,
    }
}

/// Moves `from` to `to` in place of the entry there, which goes to the Trash or is deleted.
/// On an error the new entry is where it was, and so is the old one, unless it reached the
/// Trash. `Ok(Some(_))`: the new entry is in place, but something of the old one or of the
/// source could not be deleted.
fn replace_entry(from: &Path, to: &Path, permanently: bool) -> Result<Option<Error>> {
    // The new entry comes beside the old one first. What can refuse the move (the source is
    // gone or locked, the disk is full) and what takes long (a copy from another disk) is over
    // before the old entry is touched.
    let incoming = name_beside(to);
    let copied = match fs_ops::rename(from, &incoming) {
        Ok(()) => false,
        Err(Error::Io { source, .. }) if is_cross_device(&source) => {
            fs_ops::copy(from, &incoming).inspect_err(|_| discard(&incoming))?;
            true
        }
        Err(err) => return Err(err),
    };
    let swapped = if permanently {
        swap_in(&incoming, to).map(Some)
    } else {
        fs_ops::move_to_trash(to)
            .and_then(|()| place(&incoming, to))
            .map(|()| None)
    };
    let aside = match swapped {
        Ok(aside) => aside,
        Err(err) => {
            if copied {
                discard(&incoming);
            } else {
                put_back(&incoming, from)?;
            }
            return Err(err);
        }
    };
    // Only part of a folder may go; what stays is under its temporary name, which the error
    // gives.
    let old = aside.and_then(|aside| fs_ops::delete(&aside).err());
    let source = copied.then(|| fs_ops::delete(from).err()).flatten();
    Ok(old.or(source))
}

/// Puts `incoming` at `to` and the entry that was there aside, whole; returns where that is.
fn swap_in(incoming: &Path, to: &Path) -> Result<PathBuf> {
    let aside = name_beside(to);
    fs_ops::rename(to, &aside)?;
    match place(incoming, to) {
        Ok(()) => Ok(aside),
        Err(err) => {
            put_back(&aside, to)?;
            Err(err)
        }
    }
}

/// Renames `incoming` to `to`. The error names `to`: the temporary name is gone by the time a
/// person reads it.
fn place(incoming: &Path, to: &Path) -> Result<()> {
    fs_ops::rename(incoming, to).map_err(|err| match err {
        Error::Io { source, .. } => Error::io(to, source),
        other => other,
    })
}

/// Renames an entry from its temporary place back to `home`. The error names the temporary
/// place, where the entry still is.
fn put_back(temporary: &Path, home: &Path) -> Result<()> {
    fs_ops::rename(temporary, home).map_err(|err| {
        log::warn!("{} stays at {}: {err}", home.display(), temporary.display());
        Error::io(temporary, io::Error::other(err.to_string()))
    })
}

/// A free name beside `to` for an entry that is there for a moment.
fn name_beside(to: &Path) -> PathBuf {
    // Counted for the whole process: two pastes at once never pick one name.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = to.with_file_name(format!(".glint-paste-{}-{n}.tmp", std::process::id()));
        if !exists(&candidate) {
            return candidate;
        }
    }
}

/// Deletes a copy that did not reach its place, or the part of it that was made.
fn discard(path: &Path) {
    if exists(path)
        && let Err(err) = fs_ops::delete(path)
    {
        log::warn!("could not remove {}: {err}", path.display());
    }
}

/// `EXDEV` on Unix, `ERROR_NOT_SAME_DEVICE` on Windows.
fn is_cross_device(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::CrossesDevices
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn planned(steps: &[Step], to: &Path) -> bool {
    steps.iter().any(|s| match s {
        Step::Copy { to: t, .. } | Step::Move { to: t, .. } | Step::Clash { to: t, .. } => t == to,
        Step::Stay { path } => path == to,
    })
}

/// A free `name copy.ext` in `dir`, also free of what `steps` will create there.
fn free_copy_name(dir: &Path, name: &str, steps: &[Step]) -> PathBuf {
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            dir.join(format!("{stem} copy{ext}"))
        } else {
            dir.join(format!("{stem} copy {n}{ext}"))
        };
        if !exists(&candidate) && !planned(steps, &candidate) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;

    fn setup() -> TempDir {
        let tmp = TempDir::new("paste");
        tmp.write("src/main.rs", "fn main() {}");
        tmp.write("src/inner/a.rs", "a");
        tmp.write("README.md", "readme");
        fs::create_dir(tmp.path().join("out")).expect("mkdir");
        tmp
    }

    #[test]
    fn a_replace_that_fails_keeps_the_old_file() {
        let tmp = setup();
        let root = tmp.path();
        tmp.write("out/README.md", "the old text");
        let steps = plan(&[root.join("README.md")], &root.join("out"), Mode::Move).expect("plan");
        fs::remove_file(root.join("README.md"))
            .expect("the source goes while the question is open");
        let done = run(&steps, |_| Resolution::Replace { permanently: true });
        assert!(done.error.is_some());
        assert!(root.join("out/README.md").exists(), "the old file is gone");
        assert_eq!(fs::read_dir(root.join("out")).expect("list").count(), 1);
        // To the Trash, too: the old file is not in it.
        let done = run(&steps, |_| Resolution::Replace { permanently: false });
        assert!(done.error.is_some());
        assert_eq!(
            fs::read_to_string(root.join("out/README.md")).expect("read"),
            "the old text"
        );
    }

    /// An entry put aside goes back only to a free name; the error says where it is.
    #[test]
    fn an_entry_that_cannot_go_back_is_named() {
        let tmp = setup();
        let home = tmp.path().join("README.md");
        let aside = name_beside(&home);
        fs::write(&aside, "the old text").expect("write");
        let err = put_back(&aside, &home).expect_err("the name is taken");
        let shown = aside.display().to_string();
        assert!(err.to_string().contains(&shown), "{err}");
        assert_eq!(fs::read_to_string(&aside).expect("read"), "the old text");
    }

    /// The other way round: the old entry cannot be removed, so the new one is back where it
    /// was and nothing is left beside the old one.
    #[test]
    fn a_replace_that_cannot_remove_the_old_puts_the_new_back() {
        let tmp = setup();
        let root = tmp.path();
        tmp.write("out/README.md", "the old text");
        let steps = plan(&[root.join("README.md")], &root.join("out"), Mode::Move).expect("plan");
        let done = run(&steps, |_| {
            fs::remove_file(root.join("out/README.md")).expect("the old goes by itself");
            Resolution::Replace { permanently: true }
        });
        assert!(done.error.is_some());
        assert!(done.moved.is_empty() && done.pasted.is_empty());
        assert_eq!(
            fs::read_to_string(root.join("README.md")).expect("read"),
            "readme"
        );
        assert_eq!(fs::read_dir(root.join("out")).expect("list").count(), 0);
    }

    /// How it is pasted, what, and into which folder of `setup`; then what the plan says: `a -> b`
    /// goes there, `a ? b` asks, `a stays`; or why there is none.
    const PLANS: &str = "
copy  README.md, src                 out        README.md -> out/README.md, src -> out/src
move  README.md, src                 out        README.md -> out/README.md, src -> out/src
copy  src/inner/a.rs, src, src       out        src -> out/src
copy  gone.txt                       out        nothing
copy  src/main.rs                    src        src/main.rs -> src/main copy.rs
move  src/main.rs                    src        src/main.rs stays
copy  README.md                      old        README.md -> old/README copy.md
move  README.md                      old        README.md ? old/README.md
copy  src/main.rs, old/main.rs       .          src/main.rs -> main.rs, old/main.rs -> main copy.rs
move  src/main.rs, old/main.rs       .          src/main.rs -> main.rs, old/main.rs -> main copy.rs
move  old/main.rs, src/main.rs       old        old/main.rs stays, src/main.rs -> old/main copy.rs
move  same/same                      .          same/same -> same copy
copy  src                            src        cannot paste a folder into itself
move  src                            src/inner  cannot paste a folder into itself
copy  src                            README.md  not a directory
copy  src                            gone       does not exist
";

    /// A name that is taken is never written over: a copy gets a free one, a move asks. Nobody is
    /// asked about what they paste themselves, for to replace that would lose it.
    #[test]
    fn a_plan_says_where_each_entry_goes() {
        let tmp = setup();
        tmp.write("old/README.md", "the old text");
        tmp.write("old/main.rs", "the old text");
        tmp.write("same/same/keep.txt", "");
        let root = tmp.path();
        for row in PLANS.lines().filter(|row| !row.is_empty()) {
            let columns = row
                .split("  ")
                .map(str::trim)
                .filter(|cell| !cell.is_empty());
            let [mode, sources, dest, want] = columns.collect::<Vec<_>>()[..] else {
                panic!("{row}")
            };
            let mode = if mode == "copy" {
                Mode::Copy
            } else {
                Mode::Move
            };
            let sources: Vec<PathBuf> = sources.split(", ").map(|rel| root.join(rel)).collect();
            let dest = if dest == "." {
                root.into()
            } else {
                root.join(dest)
            };
            let steps = match plan(&sources, &dest, mode) {
                Ok(steps) => steps,
                Err(error) => {
                    assert!(error.to_string().contains(want), "{row}: {error}");
                    continue;
                }
            };
            let short = |path: &Path| {
                let rel = path.strip_prefix(root).unwrap().components();
                let names: Vec<_> = rel.map(|name| name.as_os_str().to_string_lossy()).collect();
                names.join("/")
            };
            let said: Vec<String> = steps
                .iter()
                .map(|step| match step {
                    Step::Copy { from, to } | Step::Move { from, to } => {
                        assert_eq!(matches!(step, Step::Copy { .. }), mode == Mode::Copy);
                        format!("{} -> {}", short(from), short(to))
                    }
                    Step::Clash { from, to } => format!("{} ? {}", short(from), short(to)),
                    Step::Stay { path } => format!("{} stays", short(path)),
                })
                .collect();
            let nothing = if said.is_empty() { "nothing" } else { "" };
            assert_eq!(said.join(", ") + nothing, want, "{row}");
            assert_eq!(has_clash(&steps), want.contains('?'), "{row}");
        }
    }

    #[test]
    fn a_copy_keeps_the_source_and_goes_on_after_a_failure() {
        let tmp = setup();
        let at = |rel: &str| tmp.path().join(rel);
        let ask = |step: &Step| panic!("a copy asks about {step:?}");
        let copy = |from: &[&str], to: &str| {
            let from: Vec<PathBuf> = from.iter().map(|rel| at(rel)).collect();
            plan(&from, &at(to), Mode::Copy).unwrap()
        };
        let steps = copy(&["README.md", "src"], "out");
        let done = run(&steps, ask);
        assert!(done.error.is_none() && done.moved.is_empty());
        assert_eq!(done.pasted, [at("out/README.md"), at("out/src")]);
        assert_eq!(fs::read_to_string(at("out/src/inner/a.rs")).unwrap(), "a");
        assert!(at("README.md").exists() && at("src/inner/a.rs").exists());
        // The next free name, and the next.
        for name in ["src/main copy.rs", "src/main copy 2.rs"] {
            assert_eq!(run(&copy(&["src/main.rs"], "src"), ask).pasted, [at(name)]);
        }
        // One of them goes while the paste runs.
        let steps = copy(&["README.md", "src"], "out");
        fs::remove_file(at("README.md")).unwrap();
        let done = run(&steps, ask);
        assert!(done.error.is_some_and(|error| error.is_not_found()));
        assert_eq!(done.pasted, [at("out/src copy")]);
    }

    #[test]
    fn a_move_asks_before_it_replaces() {
        let tmp = setup();
        let at = |rel: &str| tmp.path().join(rel);
        let read = |rel: &str| fs::read_to_string(at(rel)).unwrap();
        tmp.write("out/README.md", "the old text");
        let steps = plan(&[at("README.md"), at("src")], &at("out"), Mode::Move).unwrap();
        let mut asked = Vec::new();
        let done = run(&steps, |step| {
            asked.push(step.clone());
            Resolution::Skip
        });
        assert_eq!(asked, steps[..1]);
        assert!(done.error.is_none());
        assert_eq!(done.pasted, [at("out/src")]);
        assert_eq!(done.moved, [(at("src"), at("out/src"))]);
        assert!(!at("src").exists() && at("out/src/inner/a.rs").exists());
        let both = (read("README.md"), read("out/README.md"));
        assert_eq!(both, ("readme".into(), "the old text".into()));

        let replace = Resolution::Replace { permanently: true };
        let done = run(&steps[..1], |_| replace);
        assert!(done.error.is_none());
        assert_eq!(done.pasted, [at("out/README.md")]);
        assert_eq!(done.moved, [(at("README.md"), at("out/README.md"))]);
        assert_eq!(read("out/README.md"), "readme");
        assert!(!at("README.md").exists());
        let left = fs::read_dir(at("out")).unwrap().count();
        assert_eq!(left, 2, "nothing is left beside them");
    }
}
