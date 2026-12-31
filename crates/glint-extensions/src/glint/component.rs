//! Checking an extension's component before it is installed or published: that this Glint gives the
//! API it was built for, and everything it imports.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_extension_host::{
    Document, Host, HostError, HostOptions, Level, LoadError, PickItem, ServiceError, Services,
    TextEdit,
};

/// Why a component is not taken.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// It cannot run in this Glint.
    #[error("{0}")]
    Load(#[from] LoadError),
    /// The engine that checks it could not start.
    #[error("{0}")]
    Host(#[from] HostError),
}

/// Answers nothing: a check compiles a component and never runs it.
struct Nobody;

impl Services for Nobody {
    fn log(&self, _: &str, _: Level, _: &str) {}
    fn setting(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn download(&self, _: &str, name: &str) -> Result<PathBuf, ServiceError> {
        Err(format!("no download {name}").into())
    }
    fn which(&self, _: &Path, _: &str) -> Option<PathBuf> {
        None
    }
    fn projects(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn active_document(&self, _: &str) -> Option<Document> {
        None
    }
    fn apply_edits(
        &self,
        _: &str,
        _: &Path,
        _: Option<&str>,
        _: &[TextEdit],
    ) -> Result<(), ServiceError> {
        Err("no document is open".into())
    }
    fn notify(&self, _: &str, _: Level, _: &str, _: &[String]) -> Option<u32> {
        None
    }
    fn pick(&self, _: &str, _: &str, _: &[PickItem]) -> Option<u32> {
        None
    }
    fn open(&self, _: &str, _: &Path, _: Option<u64>) -> Result<(), ServiceError> {
        Err("nothing is open".into())
    }
}

/// Checks that the component `wasm`, built for extension API `api`, runs in
/// this Glint. It compiles the component, so never on the UI thread; it runs
/// none of it.
pub fn check(wasm: &[u8], api: &str) -> Result<(), Error> {
    host(None)?.check(wasm, api)?;
    Ok(())
}

/// [`check`] for the extension `id` as it is installed: what it compiled is kept in `compiled`,
/// Glint's folder for compiled code, where the extension's first call finds it.
pub fn check_and_keep(id: &str, wasm: &[u8], api: &str, compiled: PathBuf) -> Result<(), Error> {
    host(Some(compiled))?.check_and_keep(id, wasm, api)?;
    Ok(())
}

/// Checks the additional WebAssembly export of a panel. The registry passes
/// no cache. Installation can keep the checked code for the first update.
pub fn check_panels(id: &str, wasm: &[u8], api: &str, cache: Option<PathBuf>) -> Result<(), Error> {
    if let Some(path) = cache {
        host(Some(path))?.check_and_keep_panels(id, wasm, api)?;
    } else {
        host(None)?.check_panels(wasm, api)?;
    }
    Ok(())
}

fn host(cache: Option<PathBuf>) -> Result<Host, HostError> {
    Host::with_options(
        Arc::new(Nobody),
        HostOptions {
            // Nothing runs, so nothing has to tick.
            manual_clock: true,
            cache,
            ..HostOptions::default()
        },
    )
}
