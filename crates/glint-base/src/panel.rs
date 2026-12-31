//! Values shared by the panel renderer and the window. A guest describes a
//! view. The only authority a row has is a reference to one of this call's
//! sources, resolved again by the window when the person clicks.

use glint_extensions::glint::manifest;
use glint_extensions::glint::panel::STATE_BYTES;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, OnceLock, PoisonError, Weak,
    atomic::{AtomicU64, Ordering},
};

#[cfg(test)]
mod tests;

/// A signal for extensions which subscribe to task and window changes.
pub struct SourcesChanged;
impl gpui_kit::Global for SourcesChanged {}

/// Whether any installed extension is contributing panels.
pub fn active(cx: &gpui_kit::App) -> bool {
    cx.has_global::<SourcesChanged>()
}

/// Work can update without a change to the title bar's count. A panel
/// observes the signal and reads only after the update has settled.
pub fn sources_changed(cx: &mut gpui_kit::App) {
    if cx.has_global::<SourcesChanged>() {
        cx.set_global(SourcesChanged)
    }
}

/// Coalesces repeated source changes while a panel is busy. Every gesture
/// carries a fresh snapshot too, so a queued gesture subsumes a refresh.
#[derive(Default)]
pub struct Mailbox {
    changed: bool,
    pending: VecDeque<Value>,
}

impl Mailbox {
    /// Whether a completed call has a successor to run.
    pub fn has_work(&self) -> bool {
        self.changed || !self.pending.is_empty()
    }

    /// Request the latest source snapshot.
    pub fn changed(&mut self) {
        self.changed = true;
    }
    /// Queues a gesture. A full queue gives backpressure to the caller.
    pub fn push(&mut self, event: Value) -> bool {
        if self.pending.len() >= 32 {
            return false;
        }
        self.pending.push_back(event);
        true
    }
    /// Takes one event to run, if there is work.
    pub fn take(&mut self) -> Option<Value> {
        let needs = std::mem::take(&mut self.changed);
        self.pending
            .pop_front()
            .or_else(|| needs.then(|| json!({"type":"sync"})))
    }
}

/// The panel's data lives outside both the project and the installed extension.
/// Construct paths from validated ids only, including on linked installs.
#[derive(Clone, Debug)]
pub struct StateFile {
    path: PathBuf,
    writes: Arc<Mutex<u64>>,
    generation: u64,
}

// Keep a path's lock alive through outstanding writes, even if the
// extension was disabled and a new session has replaced the old one.
type StateWriters = std::collections::HashMap<PathBuf, Weak<Mutex<u64>>>;

impl StateFile {
    /// The store for this extension and panel under the application's data root.
    pub fn new(root: &Path, extension: &str, panel: &str) -> Option<Self> {
        if !manifest::is_panel_id(panel, extension) {
            return None;
        }
        // Encoding distinguishes two command names that differ only in case
        // even on a case-insensitive volume.
        use std::fmt::Write as _;
        let mut dir = root.join("panel-state").join(extension);
        for part in panel.as_bytes().chunks(48) {
            let mut encoded = String::with_capacity(part.len() * 2);
            for byte in part {
                write!(&mut encoded, "{byte:02x}").ok()?;
            }
            dir.push(encoded);
        }
        static WRITERS: OnceLock<Mutex<StateWriters>> = OnceLock::new();
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let path = dir.join("state.json");
        let mut writers = WRITERS
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        writers.retain(|_, value| value.strong_count() > 0);
        let writer = writers.entry(path.clone()).or_default();
        let writes = writer.upgrade().unwrap_or_else(|| {
            let lock = Arc::new(Mutex::new(0));
            *writer = Arc::downgrade(&lock);
            lock
        });
        Some(Self {
            path,
            writes,
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Reads the saved JSON on a background thread, with a hard size bound.
    pub fn read(&self) -> Result<Value, StateError> {
        use std::io::Read as _;
        let _writer = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
            Err(e) => return Err(self.error(e)),
        };
        let mut bytes = Vec::new();
        file.take(u64::try_from(STATE_BYTES + 1).unwrap_or(u64::MAX))
            .read_to_end(&mut bytes)
            .map_err(|e| self.error(e))?;
        self.check(bytes.len())?;
        serde_json::from_slice(&bytes).map_err(|e| self.error(std::io::Error::other(e)))
    }

    /// Atomically replaces this panel's JSON, off the UI thread.
    pub fn save(&self, value: &Value) -> Result<(), StateError> {
        let text = value.to_string();
        self.check(text.len())?;
        let mut latest = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        if *latest > self.generation {
            return Ok(());
        }
        glint_settings::edit::write_atomic(&self.path, &text).map_err(|e| self.error(e))?;
        *latest = self.generation;
        Ok(())
    }

    fn check(&self, len: usize) -> Result<(), StateError> {
        if len <= STATE_BYTES {
            return Ok(());
        }
        Err(self.error(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "panel data exceeds 64 KB",
        )))
    }

    fn error(&self, source: std::io::Error) -> StateError {
        StateError {
            path: self.path.clone(),
            source,
        }
    }
}

/// A panel's local data could not be read or written.
#[derive(Debug)]
pub struct StateError {
    path: PathBuf,
    source: std::io::Error,
}
impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.source)
    }
}
impl std::error::Error for StateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}
