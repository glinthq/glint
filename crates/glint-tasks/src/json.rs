//! Task documents. Writers lock before reading and replace only the keys they own.
use crate::{Change, Error, Fields, Result, Stage, TaskFile, format::FieldValue, roles};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// The authoritative document in a task directory.
pub const FILE: &str = "task.json";
static DATA: OnceLock<PathBuf> = OnceLock::new();

/// Set the application's data directory before opening projects.
pub fn set_data_dir(path: PathBuf) {
    DATA.set(path).ok();
}

// The project's backups are found again by this name after an update of Glint, so it comes
// from a hash that stays the same across Rust versions (std's `DefaultHasher` may not).
fn backup(folder: &Path) -> Option<PathBuf> {
    // The machine that sent the task keeps it; a copy here has nothing to bring back.
    if is_copy(folder) {
        return None;
    }
    let tasks = folder.parent()?.canonicalize().ok()?;
    Some(
        DATA.get()?
            .join("task-backups")
            .join(crate::links::key(&tasks.to_string_lossy()))
            .join(folder.file_name()?),
    )
}

/// The file that makes a folder a copy of another machine's task, and says whose.
pub const ABOUT: &str = "guest.json";

/// Whether `dir` is a copy of a task another machine holds.
pub fn is_copy(dir: &Path) -> bool {
    dir.join(ABOUT).is_file()
}

/// Where a task is, when it is on another machine: the machine's id and the copy's.
pub fn away(document: &Value) -> Option<(&str, &str)> {
    let away = &document["away"];
    Some((away["machine"].as_str()?, away["guest"].as_str()?))
}

/// The file whose lock a writer of the task holds.
pub(crate) const LOCK: &str = "task.json.lock";

fn lock_file(dir: &Path) -> Result<File> {
    let path = dir.join(LOCK);
    if path.is_symlink() {
        return Err(invalid("Invalid task lock"));
    }
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| Error::File(path, e))
}

pub(crate) fn lock(dir: &Path) -> Result<File> {
    let file = lock_file(dir)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(12))
            }
            _ => {
                return Err(Error::Refused(format!(
                    "task {} is being written by {}",
                    dir.display(),
                    fs::read_to_string(dir.join("task.json.owner")).unwrap_or_default()
                )));
            }
        }
    }
    // Never truncate the lock inode. It may be a hard link to someone else's file.
    atomic(
        &dir.join("task.json.owner"),
        format!("Glint {}", std::process::id()).as_bytes(),
    )?;
    Ok(file)
}

pub(crate) fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    atomic_with(path, |out| out.write_all(data))
}

fn atomic_with(path: &Path, write: impl FnOnce(&mut File) -> std::io::Result<()>) -> Result<()> {
    let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
    if let Err(e) = fs::remove_file(&tmp)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(Error::File(tmp, e));
    }
    let mut out = File::create_new(&tmp).map_err(|e| Error::File(tmp.clone(), e))?;
    let result = (|| {
        write(&mut out)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        fs::remove_file(tmp).ok();
    }
    result.map_err(|e| Error::File(path.into(), e))
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    copy_files(from, to, false, false).map_err(|e| match e {
        Error::Io(e) => Error::File(from.into(), e),
        other => other,
    })
}
// Like `copy_tree`, but a file already at the destination stays as it is.
fn fill_tree(from: &Path, to: &Path) -> Result<()> {
    copy_files(from, to, true, false).map_err(|e| match e {
        Error::Io(e) => Error::File(from.into(), e),
        other => other,
    })
}
fn copy_files(from: &Path, to: &Path, keep: bool, backup: bool) -> Result<()> {
    if to.is_symlink() || from.is_symlink() {
        return Err(invalid("Invalid task folder"));
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if dest.is_symlink() {
            return Err(Error::Refused(dest.display().to_string()));
        }
        if ty.is_dir() {
            copy_files(&entry.path(), &dest, keep, backup)?;
        } else if ty.is_file()
            && !(keep && dest.try_exists()?)
            && entry.file_name() != LOCK
            && entry.file_name() != "task.json.owner"
            && !entry.file_name().to_string_lossy().ends_with(".tmp")
        {
            let meta = entry.metadata()?;
            if backup
                && entry.file_name() != FILE
                && let Ok(old) = dest.metadata()
                && old.is_file()
                && old.len() == meta.len()
                && old.modified()? == meta.modified()?
            {
                continue;
            }
            let data = fs::read(entry.path())?;
            if !fs::read(&dest).is_ok_and(|old| old == data) {
                atomic(&dest, &data)?;
            }
            if backup {
                File::options()
                    .write(true)
                    .open(&dest)?
                    .set_modified(meta.modified()?)?;
            }
        }
    }
    Ok(())
}

// Prune only Glint's own backup, never a working folder or a restore destination.
fn prune_backup(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(to)? {
        let entry = entry?;
        let original = from.join(entry.file_name());
        if !original.try_exists()? || original.is_symlink() {
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        } else if entry.file_type()?.is_dir() {
            prune_backup(&original, &entry.path())?;
        }
    }
    Ok(())
}

fn snapshot(dir: &Path) -> Result<()> {
    if let Some(to) = backup(dir) {
        if dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".convert-"))
        {
            return Ok(());
        }
        // A missing sibling's backup is never retired here: a write cannot tell a task the
        // person deleted from one a wipe took, and only the backup brings the latter back
        // (owner, 2026-12-18). Restore Tasks brings every missing task back.
        copy_files(dir, &to, false, true)?;
        prune_backup(dir, &to).map_err(|e| match e {
            Error::Io(e) => Error::File(to, e),
            other => other,
        })?;
    }
    Ok(())
}

/// Backs the task up when its backup is not of the `task.json` it has now: an agent in a
/// sandbox may write the task's folder and not Glint's own, so its writes leave the backup
/// behind. For Glint's reads, off the UI thread. A task somebody writes now is left for the
/// next read, and one that cannot be read keeps the backup it has. Returns whether it made one.
pub fn catch_up_backup(dir: &Path) -> Result<bool> {
    let Some(to) = backup(dir) else {
        return Ok(false);
    };
    let path = dir.join(FILE);
    let behind = || -> Result<bool> {
        let data = fs::read(&path).map_err(|e| Error::File(path.clone(), e))?;
        Ok(!fs::read(to.join(FILE)).is_ok_and(|old| old == data))
    };
    if !behind()? {
        return Ok(false);
    }
    // Only the lock itself: `lock` also writes who holds it, and every write in the folder
    // makes Glint read the tasks again.
    let file = lock_file(dir)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(false),
        Err(std::fs::TryLockError::Error(e)) => return Err(Error::File(dir.join(LOCK), e)),
    }
    // Its writer may have made the backup while this waited for the file.
    if !behind()? {
        return Ok(false);
    }
    read(dir)?;
    snapshot(dir)?;
    Ok(true)
}

/// Restore missing task directories without replacing existing tasks. A folder that lost its
/// `task.json` (`git clean -fdx` leaves a folder whose other files are in git) gets back the
/// files it is missing; the ones it has stay. Returns how many tasks came back, or `None`
/// when these tasks have no backup.
pub fn restore(tasks: &Path) -> Result<Option<usize>> {
    fs::create_dir_all(tasks)?;
    let root =
        backup(&tasks.join("task")).ok_or_else(|| Error::Refused("No backup directory".into()))?;
    let root = root
        .parent()
        .ok_or_else(|| invalid("No backup directory"))?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::File(root.into(), e)),
    };
    let mut restored = 0;
    for entry in entries {
        let entry = entry?;
        // `.deleted` holds backups an earlier build of this branch retired; it is no task.
        if !entry.file_type()?.is_dir() || entry.file_name() == ".deleted" {
            continue;
        }
        let dest = tasks.join(entry.file_name());
        if !dest.try_exists()? {
            read(&entry.path())?;
            copy_tree(&entry.path(), &dest)?;
        } else if !dest.join(FILE).try_exists()? {
            read(&entry.path())?;
            fill_tree(&entry.path(), &dest)?;
        } else {
            continue;
        }
        restored += 1;
    }
    Ok(Some(restored))
}
fn fields(v: &Value) -> Result<Fields> {
    let mut f: Fields =
        serde_json::from_value(v.clone()).map_err(|e| Error::Json(FILE.into(), e))?;
    for (k, slot) in [
        ("planner", &mut f.planner),
        ("builder", &mut f.builder),
        ("reviewer", &mut f.reviewer),
    ] {
        *slot = v["roles"][k].as_str().map(str::to_owned);
    }
    f.spec = v["docs"]["spec"].as_str().map(str::to_owned);
    Ok(f)
}
/// Read and validate the current version before any mutation.
pub fn read(dir: &Path) -> Result<Value> {
    let path = dir.join(FILE);
    let v: Value =
        serde_json::from_slice(&fs::read(&path).map_err(|e| Error::File(path.clone(), e))?)
            .map_err(|e| Error::Json(path, e))?;
    check(&v)?;
    Ok(v)
}
/// Whether `v` is a task document this version reads and changes.
pub(crate) fn check(v: &Value) -> Result<()> {
    if v["version"] != 1
        || !v["stage"].is_string()
        || !v["number"].is_u64()
        || !v["title"].is_string()
    {
        return Err(Error::Refused(
            "task.json: invalid version, identity or stage".into(),
        ));
    }
    fields(v)?;
    for k in ["roles", "docs", "activity", "run"] {
        if !v[k].is_null() && !v[k].is_object() {
            return Err(Error::Refused(format!("task.json: invalid {k}")));
        }
    }
    for k in ["steps", "review", "chats"] {
        if !v[k].is_null() && !v[k].is_array() {
            return Err(Error::Refused(format!("task.json: invalid {k}")));
        }
    }
    let events = &v["activity"]["events"];
    if !events.is_null() && !events.is_array() {
        return Err(invalid("task.json: invalid activity"));
    }
    Ok(())
}
pub(crate) fn save(dir: &Path, v: &Value) -> Result<()> {
    fields(v)?;
    atomic(
        &dir.join(FILE),
        &serde_json::to_vec_pretty(v).map_err(|e| Error::Json(dir.join(FILE), e))?,
    )?;
    backup_after_write(dir);
    Ok(())
}

// The task is already written when its backup is taken. A failed backup must not report the
// write as failed: `Glint task` would exit 2 and the agent would make the change again.
fn backup_after_write(dir: &Path) {
    if let Err(e) = snapshot(dir) {
        log::warn!("could not back up task {}: {e}", dir.display());
    }
}
/// Apply a transaction to the latest version. A no-op preserves even whitespace.
pub fn update(dir: &Path, edit: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let _lock = lock(dir)?;
    let old = read(dir)?;
    let mut v = old.clone();
    edit(&mut v)?;
    if old != v {
        save(dir, &v)?;
    }
    Ok(())
}
pub(crate) fn invalid(reason: &str) -> Error {
    Error::Refused(reason.into())
}
pub(crate) fn array<'a>(v: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if v[key].is_null() {
        v[key] = json!([]);
    }
    v[key].as_array_mut().ok_or_else(|| invalid(key))
}
pub(crate) fn record_branch(dir: &Path, branch: &str, start: &str) -> Result<()> {
    update(dir, |v| {
        // A copy on another machine is of a branch it no longer has.
        if let Some(obj) = v.as_object_mut() {
            obj.remove("away");
        }
        set_branch(v, branch, start)
    })
}
/// Says in the task that its work is on `branch`, which began at the commit `start`.
pub(crate) fn set_branch(v: &mut Value, branch: &str, start: &str) -> Result<()> {
    v["branch"] = json!(branch);
    v["branch_start"] = json!(start);
    if let Some(obj) = v.as_object_mut() {
        obj.remove("merged");
        obj.remove("pull_request");
    }
    event(v, "branch", "Glint")
}
fn event(v: &mut Value, kind: &str, actor: &str) -> Result<()> {
    event_at(v, kind, actor, crate::activity::now())
}
fn event_at(v: &mut Value, kind: &str, actor: &str, at: u64) -> Result<()> {
    let e = json!({"task":v["number"],"at":at,"kind":kind,"actor":actor,"stage":v["stage"]});
    array(&mut v["activity"], "events")?.push(e);
    Ok(())
}
/// Moves the task to `s`, for a move Glint itself makes (a loop that passed).
pub(crate) fn to_stage(v: &mut Value, s: Stage) {
    stage(v, s);
}
fn stage(v: &mut Value, s: Stage) {
    if v["stage"] != s.as_str() {
        let from = v["stage"].as_str().and_then(Stage::parse);
        v["stage"] = json!(s);
        crate::rounds::moved(v, from, s);
        if let Some(chats) = v["chats"].as_array_mut() {
            for c in chats.iter_mut().filter_map(Value::as_object_mut) {
                c.remove("stopped_at");
            }
        }
        if s == Stage::Done {
            v["done"] = json!(crate::format::today());
        } else if let Some(m) = v.as_object_mut() {
            m.remove("done");
        }
    }
}
fn doc(dir: &Path, v: &Value, key: &str) -> Result<PathBuf> {
    let path = Path::new(v["docs"][key].as_str().ok_or_else(|| invalid(key))?);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || dir.join(path).is_symlink()
    {
        return Err(invalid("Invalid task document path"));
    }
    let full = dir.join(path);
    if full.extension().is_none_or(|ext| ext != "md")
        || !full
            .parent()
            .ok_or_else(|| invalid(key))?
            .canonicalize()?
            .starts_with(dir.canonicalize()?)
    {
        return Err(invalid("Invalid task document path"));
    }
    Ok(full)
}
fn notes(dir: &Path, v: &Value, edit: impl FnOnce(&str) -> String) -> Result<()> {
    let path = doc(dir, v, "notes")?;
    let old = fs::read_to_string(&path)?;
    atomic(&path, edit(&old).as_bytes())
}
/// Apply a Work form edit without rewriting unrelated JSON fields.
pub fn change(dir: &Path, c: &Change) -> Result<()> {
    update(dir, |v| {
        match c {
            Change::StepFailed(failure) => {
                // Only a failed take turns Autostart off: a push or a gate that failed leaves it.
                if failure.step.is_taking() {
                    v["autostart"] = json!(false);
                }
                v["run"]["failed"] = failure.to_value();
                v["run"]["stopped"] = json!(false);
                if let Some(run) = v["run"].as_object_mut() {
                    run.remove("retry");
                }
                let failure = json!({"task":v["number"],"at":crate::activity::now(),"kind":"failed","why":failure.summary(),"step":failure.step.id(),"actor":"Glint"});
                array(&mut v["activity"], "events")?.push(failure);
                return Ok(());
            }
            Change::Retried => {
                if let Some(run) = v["run"].as_object_mut() {
                    run.remove("failed");
                    run.remove("retry");
                }
                return event(v, "retried", "Glint");
            }
            Change::Field(k, FieldValue::Bool(on)) if k == "autostart" => {
                v["autostart"] = json!(on);
                v["run"]["stopped"] = json!(!on);
                v["run"]["failed"] = Value::Null;
                if let Some(run) = v["run"].as_object_mut() {
                    run.remove("retry");
                }
                crate::rounds::autostart(v, *on);
                if !on {
                    return event(v, "stopped", "you");
                }
            }
            Change::Stage(s) => stage(v, *s),
            Change::Ready(b) => v["ready"] = json!(b),
            Change::Field(k, _) | Change::Remove(k) => {
                let target = match k.as_str() {
                    "planner" | "builder" | "reviewer" => &mut v["roles"],
                    "spec" => &mut v["docs"],
                    _ => &mut *v,
                };
                if let Change::Field(_, value) = c {
                    target[k] = match value {
                        FieldValue::Bool(b) => json!(b),
                        FieldValue::Text(t) => json!(t),
                        FieldValue::List(l) if k == "after" => json!(
                            l.iter()
                                .filter_map(|x| x.parse::<u32>().ok())
                                .collect::<Vec<_>>()
                        ),
                        FieldValue::List(l) => json!(l),
                    };
                } else if let Some(m) = target.as_object_mut() {
                    m.remove(k);
                }
            }
            Change::MoveFinding(text, to) => {
                let item = array(v, "review")?
                    .iter_mut()
                    .find(|f| f["text"] == *text && (f["state"] == "open" || f["state"] == "owner"))
                    .ok_or_else(|| invalid("Unknown finding"))?;
                item["state"] = json!("moved");
                item["to"] = json!(to);
            }
            _ => notes(dir, v, |text| c.apply(text))?,
        }
        let summary = c.summary();
        event(
            v,
            if matches!(c, Change::Stage(_)) {
                "stage"
            } else {
                &summary
            },
            "you",
        )
    })
}

fn default_project(dir: &Path) -> Option<&Path> {
    let base = dir.parent()?.parent()?;
    if base.ends_with(".glint") {
        base.parent()
    } else {
        Some(base)
    }
}

/// Split legacy Markdown into a task document and editable prose.
pub fn create(dir: &Path, number: u32, text: &str, links: Option<&crate::Links>) -> Result<()> {
    create_in(dir, number, text, links, default_project(dir))
}

/// Create a task whose legacy spec is relative to the project root.
pub fn create_in(
    dir: &Path,
    number: u32,
    text: &str,
    links: Option<&crate::Links>,
    project: Option<&Path>,
) -> Result<()> {
    let _lock = lock(dir)?;
    create_locked(dir, number, text, links, project, None, None)
}

/// Creates the task of an issue: `text` gives the front matter alone. The title and the description
/// are written as they came, since an issue's own headings (`## Steps`) are prose, not the sections
/// of a task, and `edit` adds the issue's keys to the same write.
pub(crate) fn create_with(dir: &Path, number: u32, text: &str, prose: Prose<'_>) -> Result<()> {
    let _lock = lock(dir)?;
    create_locked(
        dir,
        number,
        text,
        None,
        default_project(dir),
        None,
        Some(prose),
    )
}

/// What [`create_with`] writes as it came.
pub(crate) struct Prose<'a> {
    pub(crate) title: &'a str,
    pub(crate) description: &'a str,
    pub(crate) edit: &'a dyn Fn(&mut Value),
}

fn create_locked(
    dir: &Path,
    number: u32,
    text: &str,
    links: Option<&crate::Links>,
    project: Option<&Path>,
    legacy: Option<(&Path, &Path)>,
    exact: Option<Prose<'_>>,
) -> Result<()> {
    if dir.join(FILE).try_exists()? {
        return Err(invalid("Task already exists"));
    }
    let mut file = TaskFile::parse(text);
    if let Some(exact) = &exact {
        file.title = Some(exact.title.to_owned());
        file.description = exact.description.to_owned();
    }
    let mut v = serde_json::to_value(&file.fields).map_err(|e| Error::Json(dir.join(FILE), e))?;
    let Some(obj) = v.as_object_mut() else {
        return Err(invalid(FILE));
    };
    obj.retain(|_, value| !value.is_null());
    for (k, x) in &file.fields.other {
        obj.entry(k).or_insert(json!(x));
    }
    let mut roles = json!({});
    for key in ["planner", "builder", "reviewer"] {
        if let Some(a) = obj.remove(key) {
            roles[key] = a;
        }
    }
    let mut docs = json!({"description":"description.md","notes":"notes.md"});
    if let Some(spec) = obj.remove("spec")
        && let Some(path) = spec.as_str()
    {
        let depth = project
            .and_then(|root| dir.strip_prefix(root).ok())
            .map_or(2, |p| p.components().count());
        docs["spec"] = json!(format!("{}{path}", "../".repeat(depth)));
    }
    for key in ["spec", "research"] {
        let path = format!("{key}.md");
        if docs[key].is_null() && dir.join(&path).is_file() {
            docs[key] = json!(path);
        }
    }
    v["docs"] = docs;
    v["roles"] = roles;
    v["version"] = json!(1);
    v["number"] = json!(number);
    v["title"] = json!(file.title_or_slug("untitled"));
    v["steps"] = Value::Array(
        roles::steps(&file)
            .into_iter()
            .map(|s| json!({"text":s.text,"done":s.done}))
            .collect(),
    );
    v["review"] = Value::Array(
        roles::findings(&file)
            .into_iter()
            .map(|f| {
                use roles::FindingState::*;
                let state = match f.state {
                    Open => "open",
                    Fixed => "fixed",
                    OwnerOnly => "owner",
                    Moved => "moved",
                };
                if state == "moved"
                    && let Some((text, tail)) = f.text.rsplit_once(" (task ")
                    && let Ok(to) = tail.trim_end_matches(')').parse::<u32>()
                {
                    return json!({"text":text,"state":state,"to":to});
                }
                json!({"text":f.text,"state":state})
            })
            .collect(),
    );
    v["chats"] = json!([]);
    v["activity"] = json!({"events":[],"seen":0});
    v["run"] = json!({});
    if let Some(links) = links {
        // The links file has no session times. The old task's mtime is a stable
        // fallback until the app resolves a transcript by its session id.
        let (checkout, source) = legacy.unwrap_or((project.unwrap_or(dir), dir));
        let ended = source
            .join("task.md")
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339());
        for link in links.all().iter().filter(|l| l.task == number) {
            let chats = array(&mut v, "chats")?;
            chats.push(json!({"id":format!("c-{}",chats.len()+1),"agent":link.agent,"session":link.session,"role":link.role,"machine":"local","title":file.title,"folder":checkout,"ended":ended}));
        }
        if let Some(i) = links.places().iter().position(|n| *n == number) {
            v["position"] = json!(i);
        }
        if let Some(r) = links.rounds(number) {
            v["rounds_sent_back"] = json!(r.sent_back);
            v["sent_open"] = json!(r.sent_open);
        }
        v["activity"]["events"] = json!(crate::activity::Activity::beside(links.path()).of(number));
    }
    let mut prose = String::new();
    let mut keep = false;
    for line in text.split_inclusive('\n') {
        if let Some(head) = line.trim().strip_prefix("## ") {
            keep = !matches!(head.to_lowercase().as_str(), "steps" | "review");
        }
        if keep {
            prose.push_str(line);
        }
    }
    for (key, data) in [
        ("description", file.description.as_str()),
        ("notes", &prose),
    ] {
        let path = doc(dir, &v, key)?;
        if path.try_exists()? && fs::read_to_string(&path)? != data {
            return Err(Error::Refused(format!("{} already exists", path.display())));
        }
        atomic(&path, data.as_bytes())?;
    }
    if let Some(exact) = &exact {
        (exact.edit)(&mut v);
    }
    save(dir, &v)
}

/// Convert in place, retaining the exact original.
fn convert_in(
    dir: &Path,
    number: u32,
    links: &crate::Links,
    project: &Path,
    legacy: Option<(&Path, &Path)>,
) -> Result<()> {
    let _lock = lock(dir)?;
    let old = dir.join("task.md.old");
    if old.try_exists()? {
        return Err(invalid("task.md.old already exists"));
    }
    let path = dir.join("task.md");
    create_locked(
        dir,
        number,
        &fs::read_to_string(&path).map_err(|e| Error::File(path.clone(), e))?,
        Some(links),
        Some(project),
        legacy,
        None,
    )?;
    fs::rename(&path, old).map_err(|e| Error::File(path, e))?;
    backup_after_write(dir);
    Ok(())
}

// A card has room for `task.json: line 12: expected value`. The folder's whole path is the
// card's own, and serde's message already ends with "at line 12 column 5", so the line is
// said once.
fn card_text(e: &Error) -> String {
    match e {
        Error::Json(_, e) => {
            let text = e.to_string();
            let at = format!(" at line {} column {}", e.line(), e.column());
            let text = text.strip_suffix(&at).unwrap_or(&text);
            format!("{FILE}: line {}: {text}", e.line())
        }
        other => other.to_string(),
    }
}

/// Project the stored fields and Markdown into Work's read model.
pub fn task(dir: &Path) -> TaskFile {
    task_in(dir, |_, _| None)
}

pub(crate) fn task_in(dir: &Path, linked_spec: impl Fn(&str, &str) -> Option<PathBuf>) -> TaskFile {
    let mut problems = vec![];
    let mut problem = |message| problems.push(crate::Problem { line: 0, message });
    let mut broken = false;
    let v = read(dir).unwrap_or_else(|e| {
        broken = true;
        problem(card_text(&e));
        backup(dir).and_then(|b| read(&b).ok()).unwrap_or_default()
    });
    let mut load = |key: &str| match doc(dir, &v, key).and_then(|p| Ok(fs::read_to_string(p)?)) {
        Ok(text) => text,
        Err(_) => {
            if let Some(path) = v["docs"][key].as_str() {
                problem(format!("{path} is not there"));
            }
            String::new()
        }
    };
    let mut file = TaskFile::parse(&format!("# Task\n\n{}", load("notes")));
    file.description = load("description");
    file.title = v["title"].as_str().map(str::to_owned);
    file.fields = fields(&v).unwrap_or_default();
    if broken {
        file.fields.autostart = false;
    }
    for key in ["steps", "review"] {
        let mut body = String::new();
        for item in v[key].as_array().into_iter().flatten() {
            let text = item["text"].as_str().unwrap_or_default();
            if key == "steps" {
                body.push_str(&format!(
                    "- [{}] {text}\n",
                    if item["done"] == true { "x" } else { " " }
                ));
            } else {
                body.push_str(&format!(
                    "- {}: {text}{}\n",
                    item["state"].as_str().unwrap_or_default(),
                    item["to"]
                        .as_u64()
                        .map(|n| format!(" (task {n:03})"))
                        .unwrap_or_default()
                ));
            }
        }
        if !body.is_empty() {
            file.sections.push(crate::format::Section {
                heading: if key == "steps" { "Steps" } else { "Review" }.into(),
                body,
            });
        }
    }
    for key in ["research", "spec"] {
        if let Some(name) = v["docs"][key].as_str()
            && !(key == "spec"
                && v["branch"]
                    .as_str()
                    .and_then(|branch| linked_spec(branch, name))
                    .is_some_and(|p| p.is_file()))
            && !dir.join(name).is_file()
        {
            problem(format!("{name} is not there"));
        }
    }
    file.document = Some(v);
    file.problems.extend(problems);
    file
}

/// The project's settings as Glint reads them: JSON with comments and trailing commas
/// (`glint_settings::jsonc`, which this crate does not depend on).
fn project_settings(text: &str) -> Option<Value> {
    let options = jsonc_parser::ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    jsonc_parser::parse_to_serde_value::<Value>(text, &options).ok()
}

/// The folders of `project` that may hold its tasks: the one its settings name, then the usual ones.
pub fn task_roots(project: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(text) = fs::read_to_string(project.join(".glint/settings.json"))
        && let Some(settings) = project_settings(&text)
        && let Some(folder) = settings["glint.work.folder"].as_str()
        && Path::new(folder)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        roots.push(project.join(folder));
    }
    roots.extend([project.join(".glint/tasks"), project.join("tasks")]);
    roots
}

/// Locate a task from a linked checkout, including a subdirectory of it.
pub fn locate(cwd: &Path) -> Result<PathBuf> {
    for tree in cwd.ancestors() {
        if let (Some(name), Some(parent)) = (tree.file_name(), tree.parent())
            && parent.ends_with(".glint/worktrees")
            && let Some(project) = parent.parent().and_then(Path::parent)
        {
            for root in task_roots(project) {
                let dir = root.join(name);
                if dir.join(FILE).is_file() {
                    return Ok(dir);
                }
            }
        }
    }
    if let Some(repo) = glint_project::git::Repository::discover(cwd)?
        && let Some(root) = repo.common_dir().parent()
    {
        let bytes = repo.run(["branch", "--show-current"])?;
        let branch = String::from_utf8_lossy(&bytes);
        for path in task_roots(root)
            .into_iter()
            .flat_map(|dir| directories(&dir).into_values())
        {
            if !branch.trim().is_empty() && read(&path).is_ok_and(|v| v["branch"] == branch.trim())
            {
                return Ok(path);
            }
        }
    }
    Err(invalid("No task for this worktree. Set GLINT_TASK."))
}

/// A link that climbs exactly to the project root follows the task's branch.
/// A document inside the task folder stays in the main checkout.
pub fn project_spec<'a>(dir: &Path, project: &Path, link: &'a Path) -> Option<&'a Path> {
    let depth = dir.strip_prefix(project).ok()?.components().count();
    let relative = link.strip_prefix("../".repeat(depth)).ok()?;
    relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then_some(relative)
}

/// `name` as the path of a Markdown file inside the project.
pub(crate) fn project_document(name: &str) -> Result<&Path> {
    let path = Path::new(name);
    if path.extension().is_none_or(|ext| ext != "md")
        || !path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(invalid("Expected a project-relative Markdown path"));
    }
    Ok(path)
}

/// The link from a task's folder, `depth` folders below the project, to `path` in the project.
fn link_up(depth: usize, path: &Path) -> String {
    format!("{}{}", "../".repeat(depth), crate::git_path(path))
}

fn spec_link(dir: &Path, name: &str) -> Result<String> {
    let path = project_document(name)?;
    let dir = dir
        .canonicalize()
        .map_err(|e| Error::File(dir.to_path_buf(), e))?;
    let project = dir
        .ancestors()
        .skip(2)
        .find(|root| {
            !root.ends_with(".glint")
                && task_roots(root)
                    .iter()
                    .any(|tasks| Some(tasks.as_path()) == dir.parent())
        })
        .ok_or_else(|| invalid("Cannot locate the task project"))?;
    let cwd = std::env::current_dir()
        .and_then(fs::canonicalize)
        .map_err(|e| Error::File(".".into(), e))?;
    let tree = cwd.ancestors().find(|p| {
        p.parent()
            .is_some_and(|d| d == project.join(".glint/worktrees"))
    });
    let main = glint_project::git::Repository::discover(project)?;
    let here = if tree.is_none() {
        glint_project::git::Repository::discover(&cwd)?
    } else {
        None
    };
    // The agent's checkout of the same repository, wherever it is; the project may be a
    // folder inside it.
    let tree = tree.or_else(|| {
        let (main, here) = (main.as_ref()?, here.as_ref()?);
        let same =
            here.common_dir().canonicalize().ok()? == main.common_dir().canonicalize().ok()?;
        same.then(|| here.work_dir())
    });
    let inside = main
        .as_ref()
        .map(|repo| crate::index::subfolder_in(repo, project))
        .unwrap_or_default();
    let checkout = tree.map_or_else(|| project.to_path_buf(), |tree| tree.join(inside));
    let checkout = checkout.as_path();
    let file = checkout.join(path);
    let real = |p: &Path| {
        p.canonicalize()
            .map_err(|e| Error::File(p.to_path_buf(), e))
    };
    if !file.is_file() || !real(&file)?.starts_with(real(checkout)?) {
        return Err(Error::Refused(format!(
            "Expected a Markdown file in the checkout: {}",
            file.display()
        )));
    }
    let depth = dir.components().count() - project.components().count();
    Ok(link_up(depth, path))
}

/// Execute a checked agent command without starting a window. A copy of another machine's task
/// changes only through its journal, so this one refuses it.
pub fn command(dir: &Path, args: &[String], actor: &str) -> Result<String> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    if args == ["show"] {
        let legacy = dir.join("task.md");
        if !dir.join(FILE).try_exists()? && legacy.is_file() {
            return fs::read_to_string(&legacy).map_err(|e| Error::File(legacy, e));
        }
        return Ok(read(dir)?.to_string());
    }
    if is_copy(dir) {
        return Err(Error::Refused(format!(
            "{} is a copy of another machine's task",
            dir.display()
        )));
    }
    update(dir, |v| {
        apply(dir, v, &args, actor, crate::activity::now(), Given::Typed)
    })?;
    Ok(String::new())
}

/// How a command came to [`apply`].
#[derive(Clone, Copy)]
pub(crate) enum Given<'a> {
    /// Typed on this machine, now.
    Typed,
    /// Read from a journal: the command was typed on the machine the task is on and checked there.
    Journal {
        /// The text of the step it named by number.
        step: Option<&'a str>,
        /// How many folders the task's own is below the project on the machine that holds the task.
        depth: usize,
    },
}

/// Checks the command and makes it in `v`, with its line in the activity at `at`. It changes
/// nothing when it refuses. A note goes into the task's document only when it is typed: the
/// document itself comes from the other machine as every document does.
pub(crate) fn apply(
    dir: &Path,
    v: &mut Value,
    args: &[&str],
    actor: &str,
    at: u64,
    given: Given<'_>,
) -> Result<()> {
    let kind = match args {
        // A fixer works on the machine, never on where the task stands.
        ["status", _] if actor.ends_with(" fixer") => {
            return Err(Error::Refused(
                "A fixer does not move the task: fix the step and run `task retry`".into(),
            ));
        }
        // Its builder would end a loop with a word: the check ends it.
        ["status", _] if actor.ends_with(" builder") && crate::rounds::decides(v) => {
            return Err(Error::Refused(
                "The loop's check decides when this is done.".into(),
            ));
        }
        ["blocked", words] if !words.trim().is_empty() => {
            return crate::rounds::blocked(v, words);
        }
        ["status", name] => {
            let s = Stage::parse(name)
                .filter(|s| s.as_str() == *name)
                .ok_or_else(|| Error::Refused(format!("Unknown stage {name}")))?;
            stage(v, s);
            "stage"
        }
        ["spec", path] => {
            v["docs"]["spec"] = json!(match given {
                Given::Typed => spec_link(dir, path)?,
                Given::Journal { depth, .. } => link_up(depth, project_document(path)?),
            });
            "updated"
        }
        ["ready"] => {
            v["ready"] = json!(true);
            "plan-ready"
        }
        ["reviewed"] => {
            v["reviewed"] = json!(true);
            "reviewed"
        }
        // The fixer asks Glint to run the failed step again; the running Glint sees `run.retry`
        // when it reads the task.
        ["retry"] => {
            if crate::fix::Failure::from_value(&v["run"]["failed"]).is_none() {
                return Err(invalid("Nothing failed: there is no step to retry"));
            }
            v["run"]["retry"] = json!(true);
            "retry"
        }
        ["step", "add", text] if !text.trim().is_empty() => {
            array(v, "steps")?.push(json!({"text":text,"done":false}));
            "step"
        }
        ["step", n, state @ ("done" | "open")] => {
            let index = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            let step = match given {
                Given::Typed => index,
                // The owner may have moved the steps since: the text says which one it was, and
                // the number only which of two that read the same.
                Given::Journal { step, .. } => step.and_then(|text| {
                    let steps = v["steps"].as_array()?;
                    index
                        .filter(|i| steps.get(*i).is_some_and(|s| s["text"] == text))
                        .or_else(|| steps.iter().position(|s| s["text"] == text))
                }),
            }
            .and_then(|i| v["steps"].get_mut(i))
            .filter(|s| s.is_object())
            .ok_or_else(|| invalid("Unknown step"))?;
            step["done"] = json!(*state == "done");
            "step"
        }
        ["finding", state @ ("open" | "fixed" | "owner"), text] if !text.trim().is_empty() => {
            let list = array(v, "review")?;
            if let Some(item) = list
                .iter_mut()
                .find(|i| i["text"] == *text && i["state"] != "moved")
            {
                item["state"] = json!(state);
            } else {
                list.push(json!({"state":state,"text":text}));
            }
            "finding"
        }
        [key @ ("note" | "decision" | "question"), text] if !text.trim().is_empty() => {
            if matches!(given, Given::Journal { .. }) {
                return event_at(v, key, actor, at);
            }
            notes(dir, v, |old| match *key {
                "decision" => Change::Decision(text.to_string()).apply(old),
                "question" => Change::OpenQuestion(text.to_string()).apply(old),
                _ => {
                    let mut lines = old.lines().collect::<Vec<_>>();
                    let item = format!("- {text}");
                    if let Some(i) = lines.iter().position(|l| l.trim() == "## Notes") {
                        let end = i
                            + 1
                            + lines[i + 1..]
                                .iter()
                                .take_while(|l| !l.starts_with("## "))
                                .count();
                        lines.insert(end, &item);
                        format!("{}\n", lines.join("\n"))
                    } else {
                        format!("{old}\n## Notes\n\n- {text}\n")
                    }
                }
            })?;
            key
        }
        _ => return Err(invalid("Unknown task command, step or finding")),
    };
    link_documents(dir, v);
    event_at(v, kind, actor, at)
}

/// Names `spec.md` and `research.md` in the task once the files are there.
pub(crate) fn link_documents(dir: &Path, v: &mut Value) {
    for key in ["spec", "research"] {
        let path = format!("{key}.md");
        if v["docs"][key].is_null() && dir.join(&path).is_file() {
            v["docs"][key] = json!(path);
        }
    }
}

/// Prefer the end of a recorded session when displaying its age.
pub fn chat_time(chat: &Value) -> Option<std::time::SystemTime> {
    [&chat["ended"], &chat["started"]]
        .into_iter()
        .filter_map(|s| {
            s.as_str()?
                .parse::<chrono::DateTime<chrono::FixedOffset>>()
                .ok()
        })
        .map(std::time::SystemTime::from)
        .next()
}
fn append_chat(v: &mut Value, mut chat: Value) -> Result<String> {
    if !chat.is_object() {
        return Err(invalid("Invalid chat"));
    }
    let id = format!(
        "c-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    chat["id"] = json!(id);
    chat["started"] = json!(chrono::Local::now().to_rfc3339());
    chat["ended"] = Value::Null;
    if chat["machine"].is_null() {
        chat["machine"] = json!("local");
    }
    let e = json!({"task":v["number"],"at":crate::activity::now(),"kind":"started","agent":chat["agent"],"role":chat["role"].as_str().unwrap_or("manual")});
    array(v, "chats")?.push(chat);
    array(&mut v["activity"], "events")?.push(e);
    Ok(id)
}
/// Record a chat before launching its agent.
pub fn start_chat(dir: &Path, chat: Value) -> Result<String> {
    let mut id = String::new();
    update(dir, |v| {
        id = append_chat(v, chat)?;
        Ok(())
    })?;
    Ok(id)
}
/// Whether the user removed this session from the task, even across restarts.
pub fn is_unlinked(v: &Value, agent: &str, session: &str) -> bool {
    v["unlinked"].as_array().is_some_and(|list| {
        list.iter()
            .any(|pair| pair[0] == agent && pair[1] == session)
    })
}

/// Attach the agent's session or start a continuation on a profile switch.
pub fn session(dir: &Path, id: &str, agent: &str, session: &str) -> Result<String> {
    session_with_profile(dir, id, agent, session, None)
}

/// Record the profile actually used by a replacement session.
pub fn session_with_profile(
    dir: &Path,
    id: &str,
    agent: &str,
    session: &str,
    profile: Option<&str>,
) -> Result<String> {
    let mut current = id.to_owned();
    update(dir, |v| {
        let unlinked = is_unlinked(v, agent, session);
        let chats = array(v, "chats")?;
        if unlinked {
            chats.retain(|c| c["id"] != id || !c["role"].is_null() || !c["session"].is_null());
        }
        let Some(chat) = chats.iter_mut().find(|c| c["id"] == id) else {
            return Ok(());
        };
        if chat["session"].is_null() {
            if profile.is_some() {
                chat["profile"] = json!(profile);
            }
            chat["session"] = json!(session);
            chat["agent"] = json!(agent);
        } else if chat["session"] != session || chat["agent"] != agent {
            chat["ended"] = json!(chrono::Local::now().to_rfc3339());
            let mut next = chat.clone();
            if let Some(obj) = next.as_object_mut() {
                obj.remove("stopped_at");
                obj.remove("last_sentence");
            }
            next["profile"] = json!(profile);
            next["agent"] = json!(agent);
            next["session"] = json!(session);
            next["continues"] = json!(id);
            current = append_chat(v, next)?;
        } else if profile.is_some() && chat["profile"].as_str() != profile {
            // Claude Code resumes the same session under the next profile: still one chat, and its
            // record names the account that has the session now.
            chat["profile"] = json!(profile);
        }
        Ok(())
    })?;
    Ok(current)
}
/// Directories of versioned tasks, keyed by the folder's number.
pub fn directories(root: &Path) -> std::collections::BTreeMap<u32, PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.path().join(FILE).is_file())
        .filter_map(|e| Some((crate::number_of(e.file_name().to_str()?)?, e.path())))
        .collect()
}
fn position(dir: &Path, n: u32) -> f64 {
    read(dir)
        .ok()
        .and_then(|v| v["position"].as_f64())
        .unwrap_or(1_000_000_000.0 + f64::from(n))
}
/// Card order, with unplaced cards following in number order.
pub fn places(root: &Path) -> Vec<u32> {
    let mut p = directories(root)
        .into_iter()
        .map(|(n, d)| (n, position(&d, n)))
        .collect::<Vec<_>>();
    p.sort_by(|a, b| a.1.total_cmp(&b.1));
    p.into_iter().map(|(n, _)| n).collect()
}
/// Gives only the dragged card a new position, between its neighbours in `column`: the cards of
/// the column it stands in now, first card first. Cards of other columns have no say: their
/// positions can be anywhere.
pub fn place(root: &Path, n: u32, column: &[u32]) -> Result<()> {
    let dirs = directories(root);
    let Some(dir) = dirs.get(&n) else {
        return Err(invalid("Unknown card"));
    };
    let Some(i) = column.iter().position(|m| *m == n) else {
        return Err(invalid("Card missing from its column"));
    };
    let pos = |m: &u32| dirs.get(m).map(|d| position(d, *m));
    let p = match (
        column[..i].iter().rev().find_map(pos),
        column[i + 1..].iter().find_map(pos),
    ) {
        (Some(a), Some(b)) => a.midpoint(b),
        (None, Some(b)) => b - 1.,
        (Some(a), None) => a + 1.,
        _ => 0.,
    };
    update(dir, |v| {
        v["position"] = json!(p);
        Ok(())
    })
}

fn conversion_error(error: Error, folder: &Path, stage: &Path) -> Error {
    let stable = |path: PathBuf| {
        path.strip_prefix(stage)
            .map_or_else(|_| path.clone(), |suffix| folder.join(suffix))
    };
    match error {
        Error::Io(e) => Error::File(folder.into(), e),
        Error::File(p, e) => Error::File(stable(p), e),
        Error::Json(p, e) => Error::Json(stable(p), e),
        Error::Refused(why) => Error::Refused(format!(
            "{}: {}",
            folder.display(),
            why.replace(
                stage.to_string_lossy().as_ref(),
                folder.to_string_lossy().as_ref()
            )
        )),
        other => other,
    }
}

/// The folders old tasks may be in, each once.
pub(crate) fn old_folders(config: &crate::Config) -> Vec<PathBuf> {
    let mut folders = vec![config.folder.clone()];
    for folder in [crate::DEFAULT_FOLDER, crate::LEGACY_FOLDER].map(PathBuf::from) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// The tasks in `base` that [`convert_project`] takes, each with its live copy's folder: a
/// `task.md` on this machine whose `task.json` is not in the configured folder yet. The
/// notice about the old format asks the same ([`crate::place::old_format_left`]), so it never
/// offers a move that does nothing.
pub(crate) fn old_tasks(
    root: &Path,
    config: &crate::Config,
    base: &Path,
) -> Result<Vec<(crate::Task, PathBuf)>> {
    let index = crate::Index::load(
        root,
        crate::Config {
            folder: base.to_path_buf(),
            ..config.clone()
        },
    )?;
    let there = |p: &crate::Place| matches!(p, crate::Place::Machine { .. });
    Ok(index
        .tasks()
        .iter()
        .filter(|task| !task.places.iter().any(there))
        .filter_map(|task| Some((task.clone(), index.folder_of(task)?)))
        .filter(|(task, path)| {
            path.join(crate::TASK_FILE).is_file()
                && !root
                    .join(&config.folder)
                    .join(&task.name)
                    .join(FILE)
                    .is_file()
        })
        .collect())
}

/// Convert tasks kept here or only in a linked worktree. Keep each source intact.
/// Returns how many.
pub fn convert_project(root: &Path, config: &crate::Config, links: &crate::Links) -> Result<usize> {
    let dest = root.join(&config.folder);
    let mut count = 0;
    for base in old_folders(config) {
        for (task, path) in old_tasks(root, config, &base)? {
            let folder = dest.join(&task.name);
            if folder == path {
                convert_in(&folder, task.number, links, root, None)
                    .map_err(|e| conversion_error(e, &folder, &folder))?;
            } else {
                // Publish a complete copy. A failed conversion must leave the next attempt free to retry.
                fs::create_dir_all(&dest).map_err(|e| Error::File(dest.clone(), e))?;
                let stage = dest.join(format!(".convert-{}-{}", std::process::id(), task.name));
                fs::create_dir(&stage).map_err(|e| Error::File(folder.clone(), e))?;
                let result = (|| -> Result<()> {
                    copy_tree(&path, &stage)?;
                    let checkout = path
                        .ancestors()
                        .nth(base.components().count() + 1)
                        .unwrap_or(root);
                    convert_in(&stage, task.number, links, root, Some((checkout, &path)))?;
                    if folder.try_exists()? {
                        if folder.is_symlink() {
                            return Err(invalid("Task folder conflict"));
                        }
                        let _lock = lock(&folder)?;
                        if folder.join(FILE).exists() {
                            return Err(invalid("Task already exists"));
                        }
                        // The main checkout can contain tracked documentation. Keep it and
                        // archive its header separately from the live worktree's original.
                        let main = folder.join("task.md");
                        let original = folder.join("main-task.md.old");
                        if main.exists() && original.exists() {
                            return Err(invalid("Task folder conflict"));
                        }
                        let document = fs::read(stage.join(FILE))?;
                        fs::remove_file(stage.join(FILE))?;
                        for name in ["notes.md", "description.md", "task.md.old"] {
                            let target = folder.join(name);
                            if target.try_exists()?
                                && fs::read(&target)? != fs::read(stage.join(name))?
                            {
                                return Err(Error::Refused(format!(
                                    "{} already exists",
                                    target.display()
                                )));
                            }
                        }
                        for name in ["spec.md", "research.md"] {
                            let live = stage.join(name);
                            let target = folder.join(name);
                            if live.is_file() && target.try_exists()? {
                                if target.is_symlink() {
                                    return Err(invalid("Invalid document path"));
                                }
                                let previous = fs::read(&target)?;
                                let latest = fs::read(live)?;
                                if previous != latest {
                                    let archive = folder.join(format!("main-{name}.old"));
                                    if archive.try_exists()? {
                                        if archive.is_symlink() || fs::read(&archive)? != previous {
                                            return Err(invalid(
                                                "Previous document already exists",
                                            ));
                                        }
                                    } else {
                                        atomic(&archive, &previous)?;
                                    }
                                    atomic(&target, &latest)?;
                                }
                            }
                        }
                        fill_tree(&stage, &folder)?;
                        if main.exists() {
                            fs::rename(&main, &original)?;
                        }
                        if let Err(e) = atomic(&folder.join(FILE), &document) {
                            if original.exists() {
                                fs::rename(original, main)?;
                            }
                            return Err(e);
                        }
                    } else {
                        fs::rename(&stage, &folder)?;
                    }
                    Ok(())
                })();
                if stage.exists() {
                    fs::remove_dir_all(&stage).ok();
                }
                result.map_err(|e| conversion_error(e, &folder, &stage))?;
                backup_after_write(&folder);
            }
            count += 1;
        }
    }
    Ok(count)
}

/// End a chat without dropping a record that has no session yet.
pub fn end_chat(dir: &Path, id: &str) -> Result<()> {
    update(dir, |v| {
        if let Some(c) = array(v, "chats")?
            .iter_mut()
            .find(|c| c["id"] == id && c["ended"].is_null())
        {
            c["ended"] = json!(chrono::Local::now().to_rfc3339());
        }
        Ok(())
    })
}

/// Sessions of one chat share a row. Each row points to the latest session.
pub fn chains(v: &Value) -> Vec<(&Value, usize)> {
    let mut rows: Vec<(&Value, usize)> = Vec::new();
    for chat in v["chats"].as_array().into_iter().flatten() {
        if let Some(parent) = chat["continues"].as_str()
            && let Some(row) = rows.iter_mut().find(|(c, _)| c["id"] == parent)
        {
            *row = (chat, row.1 + 1);
        } else {
            rows.push((chat, 1));
        }
    }
    rows.sort_by_key(|(c, _)| match c["role"].as_str() {
        Some("planner") => 0,
        Some("builder") => 1,
        Some("reviewer") => 2,
        _ => 3,
    });
    rows
}

#[cfg(test)]
mod torn_write_tests {
    use super::*;

    #[test]
    fn a_torn_write_leaves_the_old_file() {
        let dir = glint_platform::temp::run_dir("torn");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        atomic(&path, b"{}").unwrap();
        let result = atomic_with(&path, |out| {
            out.write_all(b"{")?;
            Err(std::io::ErrorKind::Interrupted.into())
        });
        result.unwrap_err();
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    }
}
