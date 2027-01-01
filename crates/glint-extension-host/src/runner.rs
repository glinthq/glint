//! An extension's own thread: it loads the component on the first call, keeps one instance, runs
//! the calls that reach it over a channel one at a time, and checks what the extension answers.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use wasmtime::Store;

use crate::clock::ticks;
use crate::instance::{Instance, InstancePre};
use crate::limits::{LARGEST_PICTURE, Stopping};
use crate::paths::{guest_text, local};
use crate::state::{Context, Kind, State};
use crate::v0_1::types;
use crate::{
    Answer, Api, CallError, Event, Hook, Level, LoadError, Origin, Phase, Picture, ServerCommand,
    ServerHooks, Stop, ViewFile, environment, load,
};

/// What an extension's handle and its thread share.
pub(crate) struct Shared {
    pub(crate) context: Arc<Context>,
    /// Off until Glint restarts: it stopped too often.
    pub(crate) off: AtomicBool,
    /// When it stopped, within the window.
    stops: Mutex<VecDeque<Instant>>,
    pub(crate) origin: Mutex<Option<Origin>>,
}

impl Shared {
    pub(crate) fn new(context: Arc<Context>) -> Self {
        Self {
            context,
            off: AtomicBool::new(false),
            stops: Mutex::new(VecDeque::new()),
            origin: Mutex::new(None),
        }
    }
}

/// A call for the thread to run.
pub(crate) type Job = Box<dyn FnOnce(&mut Runner) + Send>;

/// The thread's state.
pub(crate) struct Runner {
    shared: Arc<Shared>,
    pre: Option<InstancePre>,
    instance: Option<(Store<State>, Instance)>,
}

/// A path as the extension gets it.
fn text(path: &Path) -> Result<String, CallError> {
    guest_text(path)
        .ok_or_else(|| CallError::Refused(format!("{} is not a UTF-8 path", path.display())))
}

impl Runner {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            pre: None,
            instance: None,
        }
    }

    fn context(&self) -> &Context {
        &self.shared.context
    }

    /// The component, ready to instantiate: loaded on the first call, from the cache
    /// in Glint's folder for compiled code, or compiled.
    fn loaded(&mut self) -> Result<InstancePre, CallError> {
        if let Some(pre) = &self.pre {
            return Ok(pre.clone());
        }
        let context = self.shared.context.clone();
        let info = &context.info;
        let started = Instant::now();
        let (component, origin, api) = load::load(
            &context.host.engine,
            context.host.cache.as_deref(),
            &info.id,
            &info.dir.join(&info.wasm),
            &info.api,
        )?;
        let pre = InstancePre::new(
            &context.host.linker,
            &component,
            api,
            !info.panels.is_empty(),
        )
        .map_err(|error| {
            CallError::Load(LoadError::Invalid {
                message: error.to_string(),
            })
        })?;
        let took = started.elapsed().as_millis();
        context.log(
            Level::Info,
            &match origin {
                Origin::Compiled => format!("compiled its code in {took} ms"),
                Origin::Cache => format!("read its compiled code from the cache in {took} ms"),
            },
        );
        *self
            .shared
            .origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(origin);
        self.pre = Some(pre.clone());
        Ok(pre)
    }

    /// Runs `call` in the extension's instance (made first when there is none) as a call
    /// of `kind`, under its time and memory limits. A trap drops the instance: the next
    /// call starts a new one.
    fn call<R>(
        &mut self,
        kind: Kind,
        call: impl FnOnce(&mut Store<State>, &Instance) -> wasmtime::Result<R>,
    ) -> Result<R, CallError> {
        if self.shared.off.load(Ordering::SeqCst) {
            return Err(CallError::Off);
        }
        let pre = self.loaded()?;
        let host = self.shared.context.host.clone();
        let budget = ticks(match kind {
            Kind::Command => host.limits.command,
            // An edit, an outside change too, may have to draw the whole
            // file again. Only a move must keep up with the hand.
            Kind::Draw | Kind::Edit => host.limits.draw,
            Kind::Hook | Kind::Start | Kind::Panel | Kind::Move => host.limits.hook,
        });
        let _running = host.clock.running();
        // A panel never inherits the heap of a command or another project, nor
        // can a later command read the data passed to it.
        let isolated = kind == Kind::Panel;
        let prior = if isolated { None } else { self.instance.take() };
        let (mut store, instance) = match prior {
            Some(instance) => instance,
            None => {
                let mut store = Store::new(&host.engine, State::new(self.shared.context.clone()));
                store.limiter(|state| &mut state.limiter);
                store.epoch_deadline_callback(|hook| hook.data().deadline());
                // What the component does as it starts is part of the call that started it: a
                // drawing gets no more by asking early.
                let starting = match kind {
                    Kind::Draw | Kind::Edit | Kind::Move | Kind::Panel => kind,
                    Kind::Command | Kind::Hook | Kind::Start => Kind::Start,
                };
                store.data_mut().begin(starting, budget);
                store.set_epoch_deadline(budget);
                let made = pre.instantiate(&mut store, isolated);
                store.data_mut().flush_output();
                match made {
                    Ok(instance) => (store, instance),
                    Err(error) => return Err(self.stopped(&error)),
                }
            }
        };
        store.data_mut().begin(kind, budget);
        store.set_epoch_deadline(budget);
        let result = call(&mut store, &instance);
        store.data_mut().flush_output();
        match result {
            Ok(value) => {
                if !isolated {
                    self.instance = Some((store, instance));
                }
                Ok(value)
            }
            Err(error) => Err(self.stopped(&error)),
        }
    }

    /// Records a stop, and says whether it leaves the extension off.
    fn stopped(&self, error: &wasmtime::Error) -> CallError {
        let limits = self.context().host.limits;
        let stop = classify(error, limits.memory);
        self.context()
            .log(Level::Error, &format!("stopped: {}", error_text(error)));
        let now = Instant::now();
        let mut stops = self
            .shared
            .stops
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while stops
            .front()
            .is_some_and(|at| now.duration_since(*at) >= limits.stop_window)
        {
            stops.pop_front();
        }
        stops.push_back(now);
        let off = stops.len() >= limits.stops;
        if off {
            self.shared.off.store(true, Ordering::SeqCst);
            self.context()
                .host
                .services
                .stopped(&self.context().info.id);
            self.context().log(
                Level::Error,
                "stopped three times in ten minutes: off until Glint restarts",
            );
        }
        CallError::Stopped { stop, off }
    }

    /// The server `id` of the extension, when it lists `hook`.
    fn server(&self, id: &str, hook: Hook) -> Result<ServerHooks, CallError> {
        let info = &self.context().info;
        info.servers
            .iter()
            .find(|server| server.id == id && server.hooks.contains(&hook))
            .cloned()
            .ok_or_else(|| {
                CallError::Refused(format!(
                    "The {} extension has no {} hook for the server {id}.",
                    info.name,
                    hook.name()
                ))
            })
    }

    pub(crate) fn language_server_command(
        &mut self,
        server: &str,
        project: &Path,
    ) -> Result<ServerCommand, CallError> {
        let hooks = self.server(server, Hook::Command)?;
        let project_text = text(project)?;
        let answer = self.call(Kind::Hook, |store, instance| {
            instance.language_server_command(store, server, &project_text)
        })?;
        let command = answer.map_err(CallError::Failed)?;
        self.checked_program(&hooks, project, command)
    }

    pub(crate) fn json_hook(
        &mut self,
        server: &str,
        project: &Path,
        hook: Hook,
    ) -> Result<Option<serde_json::Value>, CallError> {
        let hooks = self.server(server, hook)?;
        let project_text = text(project)?;
        let answer = self.call(Kind::Hook, |store, instance| match hook {
            Hook::WorkspaceConfiguration => {
                instance.workspace_configuration(store, server, &project_text)
            }
            _ => instance.initialization_options(store, server, &project_text),
        })?;
        let what = match hook {
            Hook::WorkspaceConfiguration => "a workspace configuration",
            _ => "initialization options",
        };
        answer
            .map_err(CallError::Failed)?
            .map(|json| {
                serde_json::from_str(&json).map_err(|error| {
                    CallError::invalid_json(
                        format!(
                            "The {} hook gave {what} that are not JSON: {error}",
                            hooks.name
                        ),
                        error,
                    )
                })
            })
            .transpose()
    }

    pub(crate) fn run_command(
        &mut self,
        id: &str,
        args: &serde_json::Value,
    ) -> Result<(), CallError> {
        let info = &self.context().info;
        if !info.commands.iter().any(|command| command == id) {
            return Err(CallError::Refused(format!(
                "The {} extension has no command {id}.",
                info.name
            )));
        }
        let args = args.to_string();
        self.call(Kind::Command, |store, instance| {
            instance.run_command(store, id, &args)
        })?
        .map_err(CallError::Failed)
    }

    pub(crate) fn update_panel(
        &mut self,
        id: &str,
        input: &serde_json::Value,
        allowed: impl Fn() -> bool,
    ) -> Result<serde_json::Value, CallError> {
        if !allowed() {
            return Err(CallError::Off);
        }
        let info = &self.context().info;
        if !info.panels.iter().any(|known| known == id) {
            return Err(CallError::Refused(format!(
                "The {} extension has no panel {id}.",
                info.name
            )));
        }
        let input = input.to_string();
        if input.len() > 4 * 1024 * 1024 {
            return Err(CallError::Refused(format!(
                "The input of panel {id} exceeds 4 MB."
            )));
        }
        let text = self
            .call(Kind::Panel, |store, instance| {
                allowed()
                    .then(|| instance.update_panel(store, id, &input))
                    .transpose()
            })?
            .ok_or(CallError::Off)?
            .map_err(|why| {
                if why.len() <= 4096 {
                    CallError::Failed(why)
                } else {
                    CallError::unusable(format!("Panel {id} returned an oversized error."))
                }
            })?;
        if text.len() > 1024 * 1024 {
            return Err(CallError::unusable(format!(
                "Panel {id} returned more than 1 MB."
            )));
        }
        serde_json::from_str(&text).map_err(|error| {
            CallError::invalid_json(format!("Panel {id} returned invalid JSON: {error}"), error)
        })
    }

    pub(crate) fn draw(&mut self, view: &str, file: ViewFile) -> Result<Picture, CallError> {
        let info = &self.context().info;
        let name = info.name.clone();
        let no_view = || CallError::Refused(format!("The {name} extension has no view {view}."));
        if !info.views.iter().any(|known| known == view) {
            return Err(no_view());
        }
        let picture = self
            .call(Kind::Draw, |store, instance| {
                instance.draw(store, view, file)
            })?
            // The manifest is read against its API, so only a host given another one is here.
            .ok_or_else(no_view)?
            .map_err(CallError::Failed)?;
        if picture.svg.len() > LARGEST_PICTURE {
            return Err(CallError::unusable(format!(
                "The {name} extension gave a picture larger than {} MB, the most Glint shows.",
                LARGEST_PICTURE / (1024 * 1024)
            )));
        }
        Ok(picture)
    }

    pub(crate) fn edit(
        &mut self,
        view: &str,
        session: u64,
        event: Event,
        allowed: impl Fn() -> bool,
    ) -> Result<Answer, CallError> {
        let revoked = || CallError::Refused("This view is no longer open.".into());
        if !allowed() {
            return Err(revoked());
        }
        let info = &self.context().info;
        if Api::parse(&info.api)? != Api::V0_3
            || !info.views.iter().any(|known| known == view)
            || !info.editable_views.iter().any(|known| known == view)
        {
            return Err(CallError::Refused(format!(
                "The {} extension has no editable view {view}.",
                info.name
            )));
        }
        let kind = if matches!(event, Event::Opened(_)) {
            Kind::Draw
        } else {
            // A stop in another tab (or even in a command) can have replaced
            // this instance between two calls. Never send half a gesture.
            let active = self
                .instance
                .as_ref()
                .and_then(|(store, _)| store.data().sessions.get(&session));
            if active.map(String::as_str) != Some(view) {
                return Err(CallError::SessionLost);
            }
            match &event {
                Event::Pointer(pointer) if matches!(pointer.phase, Phase::Move) => Kind::Move,
                _ => Kind::Edit,
            }
        };
        let answer = self
            .call(kind, |store, instance| {
                // The first call may have compiled a large component since
                // the check above. Do not deliver a revoked snapshot.
                if !allowed() {
                    return Ok(None);
                }
                let sessions = &mut store.data_mut().sessions;
                match event {
                    Event::Opened(_) => {
                        sessions.insert(session, view.to_owned());
                    }
                    Event::Closed => {
                        sessions.remove(&session);
                    }
                    _ => {}
                }
                instance.edit(store, view, session, &event).map(Some)
            })?
            .ok_or_else(revoked)?
            .map_err(CallError::Failed)?;
        // There is no general clipboard import. An unsolicited payload
        // must never overwrite what the person has on the clipboard.
        if answer.clipboard.as_ref().is_some_and(|data| {
            !matches!(event, Event::Copy | Event::Cut)
                || data.len() > crate::limits::LARGEST_PICTURE
        }) || (matches!(event, Event::Copy) && !answer.edits.is_empty())
            || (matches!(event, Event::Cut)
                && !answer.edits.is_empty()
                && answer.clipboard.is_none())
        {
            return Err(CallError::unusable(format!(
                "Invalid clipboard reply from {view}."
            )));
        }
        if !answer.is_drawable() {
            return Err(CallError::unusable(format!(
                "The view {view} returned invalid drawing data."
            )));
        }
        Ok(answer)
    }

    /// The program a `command` hook asked for, if the extension may run it: a name in
    /// `permissions.programs` (found by [`crate::Services::which`]), a path where such
    /// a name was found, or a path inside one of its downloads.
    fn checked_program(
        &self,
        server: &ServerHooks,
        project: &Path,
        command: types::Command,
    ) -> Result<ServerCommand, CallError> {
        let context = self.context();
        let permissions = &context.info.permissions;
        let services = &context.host.services;
        let refused = || {
            let sentence = format!(
                "The {} hook asked to run {}, which the extension may not run.",
                server.name, command.program
            );
            context.log(Level::Warning, &sentence);
            CallError::Refused(sentence)
        };
        for (name, value) in &command.env {
            if !environment::is_name(name)
                || value.contains('\0')
                || environment::loads_other_code(name)
            {
                let sentence = format!(
                    "The {} hook asked to run {} with {name} set, which the extension may not do.",
                    server.name, command.program
                );
                context.log(Level::Warning, &sentence);
                return Err(CallError::Refused(sentence));
            }
        }
        if let Some(argument) = command.args.iter().find(|arg| arg.contains('\0')) {
            return Err(CallError::unusable(format!(
                "The {} hook gave an argument Glint cannot pass on: {argument:?}",
                server.name
            )));
        }
        let asked = local(&command.program);
        let asked = asked.as_path();
        let bare = asked.components().count() == 1
            && asked
                .file_name()
                .is_some_and(|name| name == asked.as_os_str());
        let program = if bare {
            if !permissions.programs.contains(&command.program) {
                return Err(refused());
            }
            services.which(project, &command.program).ok_or_else(|| {
                CallError::unusable(format!(
                    "The {} hook asked to run {}, which was not found.",
                    server.name, command.program
                ))
            })?
        } else {
            if !asked.is_absolute() {
                return Err(refused());
            }
            let real = asked.canonicalize().map_err(|_| refused())?;
            let in_download = context
                .download_folders()
                .iter()
                .filter_map(|folder| folder.canonicalize().ok())
                .any(|folder| real.starts_with(folder));
            let found = || {
                permissions
                    .programs
                    .iter()
                    .filter_map(|name| services.which(project, name))
                    .filter_map(|path: PathBuf| path.canonicalize().ok())
                    .any(|path| path == real)
            };
            if !in_download && !found() {
                return Err(refused());
            }
            real
        };
        Ok(ServerCommand {
            program,
            args: command.args,
            env: command.env,
        })
    }
}

/// Why wasmtime stopped a call.
fn classify(error: &wasmtime::Error, memory: u64) -> Stop {
    let stopping = error.downcast_ref::<Stopping>().copied().or_else(|| {
        error
            .chain()
            .find_map(|cause| cause.downcast_ref::<Stopping>().copied())
    });
    match stopping {
        Some(Stopping::Time) => Stop::Time,
        Some(Stopping::Memory) => Stop::Memory { limit: memory },
        None => Stop::Trap {
            message: error_text(error),
        },
    }
}

/// An error with its causes, on one line.
fn error_text(error: &wasmtime::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}
