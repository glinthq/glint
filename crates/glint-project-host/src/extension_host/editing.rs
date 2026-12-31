//! All tabs of an extension share a worker. Its one blocking wait is off
//! both GPUI executors, even when a command in front of it asks a question.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

use futures_channel::oneshot;
use glint_extension_host::{Answer, CallError, EditFile, Event};
use glint_text::Rope;
use gpui_kit::{App, AppContext as _, Task};

use super::{NoPicture, Shared, state};

/// An input for an editing session. A snapshot becomes a string on the worker.
pub enum EditRequest {
    /// The first picture, or a new instance.
    Open(String, Rope, bool),
    /// A change by another editor, the disk, or the document's history.
    Text(Rope),
    /// An interaction or a change of theme.
    Input(Event),
}

impl EditRequest {
    fn event(self) -> Event {
        match self {
            Self::Open(name, text, dark) => Event::Opened(EditFile {
                name,
                text: text.to_string(),
                dark,
            }),
            Self::Text(text) => Event::TextChanged(text.to_string()),
            Self::Input(event) => event,
        }
    }
}

type ResultOfEdit = Result<Option<Answer>, NoPicture>;

pub(super) struct Job {
    session: u64,
    view: String,
    request: EditRequest,
    locale: glint_l10n::Locale,
    registration: std::sync::Weak<glint_extension_host::ExtensionInfo>,
    done: oneshot::Sender<ResultOfEdit>,
}

pub(super) type Queue = mpsc::Sender<Job>;

fn stopped(locale: glint_l10n::Locale, name: &str, stop: glint_extension_host::Stop) -> String {
    use glint_extension_host::Stop;
    use glint_l10n::tr;
    match stop {
        Stop::Trap { .. } => tr!(
            locale,
            "The {name} extension stopped: it crashed.",
            name = name
        ),
        Stop::Time => tr!(
            locale,
            "The {name} extension stopped: it ran past its time.",
            name = name
        ),
        Stop::Memory { limit } => tr!(
            locale,
            "The {name} extension stopped: it used more than {size} MB of memory.",
            name = name,
            size = limit / (1024 * 1024)
        ),
    }
}

fn worker(shared: Arc<Shared>, id: String, name: String, jobs: mpsc::Receiver<Job>) {
    for job in jobs {
        let answer = shared
            .extension(&id, &name)
            .map_err(|error| NoPicture::Failed(error.to_string()))
            .and_then(|extension| {
                let closed = matches!(job.request, EditRequest::Input(Event::Closed));
                let state = shared.clone();
                let original = job.registration;
                let current = extension.info().clone();
                match extension
                    .edit_while(&job.view, job.session, job.request.event(), move || {
                        closed
                            || (original.upgrade().is_some_and(|info| *info == current)
                                && super::lock(&state.infos).get(&current.id) == Some(&current))
                    })
                    .wait()
                {
                    Ok(answer) => Ok(Some(answer)),
                    Err(CallError::SessionLost) => Ok(None),
                    Err(CallError::Stopped { stop, off: false }) => {
                        Err(NoPicture::Stopped(stopped(job.locale, &name, stop)))
                    }
                    Err(error) => Err(NoPicture::from_call(&name, error)),
                }
            });
        // A closed tab has no more use for its answer.
        job.done.send(answer).ok();
    }
}

/// A tab's channel to its view. Dropping the last tab also ends the worker.
pub struct EditSession {
    session: u64,
    view: String,
    registration: Arc<glint_extension_host::ExtensionInfo>,
    queue: Rc<Queue>,
}

impl EditSession {
    /// Creates a distinct session, sharing the extension's queue with other tabs.
    pub fn new(id: &str, name: &str, view: &str, cx: &mut App) -> Result<Self, NoPicture> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let code = state(cx);
        let registration = super::lock(&code.shared.infos)
            .get(id)
            .cloned()
            .ok_or_else(|| {
                NoPicture::Off(format!("The {name} extension is off or uninstalled."))
            })?;
        let entry = code.edits.entry(id.to_owned()).or_default();
        let queue = if let Some(queue) = entry.upgrade() {
            queue
        } else {
            let (send, recv) = mpsc::channel();
            let shared = code.shared.clone();
            let (id, name) = (id.to_string(), name.to_string());
            std::thread::Builder::new()
                .name(format!("views of {id}"))
                .spawn(move || worker(shared, id, name, recv))
                .map_err(|error| {
                    NoPicture::Failed(format!("Glint cannot start a thread: {error}"))
                })?;
            let queue = Rc::new(send);
            *entry = Rc::downgrade(&queue);
            queue
        };
        Ok(Self {
            registration: Arc::new(registration),
            session: NEXT.fetch_add(1, Ordering::Relaxed),
            view: view.into(),
            queue,
        })
    }

    fn enqueue(
        &self,
        request: EditRequest,
        locale: glint_l10n::Locale,
    ) -> oneshot::Receiver<ResultOfEdit> {
        let (done, reply) = oneshot::channel();
        // If the worker is gone the receiver reports it to the caller.
        self.queue
            .send(Job {
                locale,
                registration: Arc::downgrade(&self.registration),
                session: self.session,
                view: self.view.clone(),
                request,
                done,
            })
            .ok();
        reply
    }

    /// Sends an event without waiting. A missing answer means the instance
    /// changed and the tab must open again with a fresh document snapshot.
    pub fn send(&self, request: EditRequest, cx: &mut App) -> Task<ResultOfEdit> {
        let reply = self.enqueue(request, glint_ui::locale(cx));
        cx.background_spawn(async move {
            reply
                .await
                .unwrap_or_else(|_| Err(NoPicture::Failed("Glint is quitting".into())))
        })
    }
}

impl Drop for EditSession {
    fn drop(&mut self) {
        drop(self.enqueue(EditRequest::Input(Event::Closed), glint_l10n::Locale::En));
    }
}
