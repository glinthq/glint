//! API v0.2: the world `glint:extension@0.2.0` (`wit/v0.2/extension.wit`). It is v0.1 with one call
//! more, `draw`, so its values are v0.1's own and its host functions are v0.1's.

use wasmtime::component::Linker;

use crate::state::State;
use crate::v0_1::{HostFunctions, types};

mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.2/extension.wit",
        world: "extension",
        with: { "glint:extension/types": crate::v0_1::bindings::glint::extension::types },
    });
}

pub(crate) use bindings::Extension as Bindings;
pub(crate) use bindings::ExtensionPre as BindingsPre;
pub(crate) use bindings::glint::extension::views::ViewFile;

use bindings::glint::extension::{host, views};

/// Adds Glint's API v0.2 to `linker`.
pub(crate) fn add_to_linker(linker: &mut Linker<State>) -> wasmtime::Result<()> {
    Bindings::add_to_linker::<State, wasmtime::component::HasSelf<State>>(linker, |state| state)
}

impl views::Host for State {}

impl host::Host for State {
    fn platform(&mut self) -> types::Platform {
        HostFunctions::platform(self)
    }

    fn log(&mut self, level: types::Level, message: String) {
        HostFunctions::log(self, level, message);
    }

    fn setting(&mut self, key: String) -> Option<String> {
        HostFunctions::setting(self, key)
    }

    fn download(&mut self, name: String) -> Result<String, String> {
        HostFunctions::download(self, name)
    }

    fn which(&mut self, project: String, name: String) -> Option<String> {
        HostFunctions::which(self, project, name)
    }

    fn read_file(&mut self, project: String, path: String) -> Result<String, String> {
        HostFunctions::read_file(self, project, path)
    }

    fn active_document(&mut self) -> Option<types::Document> {
        HostFunctions::active_document(self)
    }

    fn apply_edits(&mut self, path: String, edits: Vec<types::TextEdit>) -> Result<(), String> {
        HostFunctions::apply_edits(self, path, edits)
    }

    fn notify(
        &mut self,
        level: types::Level,
        message: String,
        buttons: Vec<String>,
    ) -> Option<u32> {
        HostFunctions::notify(self, level, message, buttons)
    }

    fn pick(&mut self, title: String, items: Vec<types::PickItem>) -> Option<u32> {
        HostFunctions::pick(self, title, items)
    }

    fn open(&mut self, path: String, offset: Option<u64>) -> Result<(), String> {
        HostFunctions::open(self, path, offset)
    }
}
