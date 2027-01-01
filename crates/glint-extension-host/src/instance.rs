//! A component's functions, whichever API it was built for: what each version calls by its own
//! generated types is one type here.

use wasmtime::component::{Component, Linker};
use wasmtime::{Result, Store};

use crate::state::State;
use crate::v0_1::{Answer, types};
use crate::{Api, Event, Picture, ViewFile, v0_1, v0_2, v0_3};

// The optional export is a second world. Ordinary components need neither its
// bindings nor a new version of either existing extension interface.
mod panels {
    wasmtime::component::bindgen!({
        path: "wit/panels/panel.wit",
        world: "panel",
    });
}

/// A component linked to Glint's functions, ready to start.
#[derive(Clone)]
pub(crate) enum InstancePre {
    V0_1(v0_1::BindingsPre<State>),
    V0_2(v0_2::BindingsPre<State>),
    V0_3(v0_3::BindingsPre<State>),
}

impl InstancePre {
    /// Links `component`, built for `api`. An error says that it does not have the functions
    /// of that API's world.
    pub(crate) fn new(
        linker: &Linker<State>,
        component: &Component,
        api: Api,
        panels: bool,
    ) -> Result<Self> {
        let pre = linker.instantiate_pre(component)?;
        if panels {
            if api == Api::V0_1 {
                return Err(wasmtime::Error::msg(
                    "panels need extension API 0.2 or newer",
                ));
            }
            panels::PanelPre::new(pre.clone())?;
        }
        Ok(match api {
            Api::V0_1 => InstancePre::V0_1(v0_1::BindingsPre::new(pre)?),
            Api::V0_2 => InstancePre::V0_2(v0_2::BindingsPre::new(pre)?),
            Api::V0_3 => InstancePre::V0_3(v0_3::BindingsPre::new(pre)?),
        })
    }

    pub(crate) fn instantiate(&self, store: &mut Store<State>, panel: bool) -> Result<Instance> {
        Ok(match self {
            InstancePre::V0_1(pre) => Instance::V0_1(pre.instantiate(store)?),
            InstancePre::V0_2(pre) if panel => {
                let instance = pre.instance_pre().instantiate(&mut *store)?;
                let bindings = v0_2::Bindings::new(&mut *store, &instance)?;
                Instance::V0_2(bindings, Some(panels::Panel::new(store, &instance)?))
            }
            InstancePre::V0_2(pre) => Instance::V0_2(pre.instantiate(store)?, None),
            InstancePre::V0_3(pre) if panel => {
                let instance = pre.instance_pre().instantiate(&mut *store)?;
                let bindings = v0_3::Bindings::new(&mut *store, &instance)?;
                Instance::V0_3(bindings, Some(panels::Panel::new(store, &instance)?))
            }
            InstancePre::V0_3(pre) => Instance::V0_3(pre.instantiate(store)?, None),
        })
    }
}

/// A started component.
pub(crate) enum Instance {
    V0_1(v0_1::Bindings),
    V0_2(v0_2::Bindings, Option<panels::Panel>),
    V0_3(v0_3::Bindings, Option<panels::Panel>),
}

impl Instance {
    pub(crate) fn update_panel(
        &self,
        store: &mut Store<State>,
        id: &str,
        input: &str,
    ) -> Result<Answer<String>> {
        match self {
            Self::V0_2(_, Some(panel)) | Self::V0_3(_, Some(panel)) => {
                panel.call_update_panel(store, id, input)
            }
            _ => Err(wasmtime::Error::msg("no panel export")),
        }
    }

    pub(crate) fn language_server_command(
        &self,
        store: &mut Store<State>,
        server: &str,
        project: &str,
    ) -> Result<Answer<types::Command>> {
        match self {
            Instance::V0_1(it) => it.call_language_server_command(store, server, project),
            Instance::V0_2(it, _) => it.call_language_server_command(store, server, project),
            Instance::V0_3(it, _) => it.call_language_server_command(store, server, project),
        }
    }

    pub(crate) fn initialization_options(
        &self,
        store: &mut Store<State>,
        server: &str,
        project: &str,
    ) -> Result<Answer<Option<String>>> {
        match self {
            Instance::V0_1(it) => {
                it.call_language_server_initialization_options(store, server, project)
            }
            Instance::V0_2(it, _) => {
                it.call_language_server_initialization_options(store, server, project)
            }
            Instance::V0_3(it, _) => {
                it.call_language_server_initialization_options(store, server, project)
            }
        }
    }

    pub(crate) fn workspace_configuration(
        &self,
        store: &mut Store<State>,
        server: &str,
        project: &str,
    ) -> Result<Answer<Option<String>>> {
        match self {
            Instance::V0_1(it) => {
                it.call_language_server_workspace_configuration(store, server, project)
            }
            Instance::V0_2(it, _) => {
                it.call_language_server_workspace_configuration(store, server, project)
            }
            Instance::V0_3(it, _) => {
                it.call_language_server_workspace_configuration(store, server, project)
            }
        }
    }

    pub(crate) fn run_command(
        &self,
        store: &mut Store<State>,
        id: &str,
        args: &str,
    ) -> Result<Answer<()>> {
        match self {
            Instance::V0_1(it) => it.call_run_command(store, id, args),
            Instance::V0_2(it, _) => it.call_run_command(store, id, args),
            Instance::V0_3(it, _) => it.call_run_command(store, id, args),
        }
    }

    /// The picture of `file` in `view`; `None` from a component whose API has no `draw`.
    pub(crate) fn draw(
        &self,
        store: &mut Store<State>,
        view: &str,
        file: ViewFile,
    ) -> Result<Option<Answer<Picture>>> {
        match self {
            Instance::V0_1(_) => Ok(None),
            Instance::V0_2(it, _) => {
                let ViewFile { name, text, dark } = file;
                let answer = it.call_draw(store, view, &v0_2::ViewFile { name, text, dark })?;
                Ok(Some(answer.map(|picture| Picture { svg: picture.svg })))
            }
            Instance::V0_3(it, _) => {
                let ViewFile { name, text, dark } = file;
                let answer = it.call_draw(store, view, &v0_3::EditFile { name, text, dark })?;
                Ok(Some(answer.map(|picture| Picture { svg: picture.svg })))
            }
        }
    }

    pub(crate) fn edit(
        &self,
        store: &mut Store<State>,
        view: &str,
        session: u64,
        event: &Event,
    ) -> Result<Answer<v0_3::Answer>> {
        match self {
            Instance::V0_3(it, _) => it.call_edit(store, view, session, event),
            _ => Err(wasmtime::Error::msg("no edit export")),
        }
    }
}
