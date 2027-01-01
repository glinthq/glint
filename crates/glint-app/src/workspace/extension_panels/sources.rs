//! Build bounded snapshots from live, trusted sources. Keep native identities
//! on this side of the boundary. Display names never identify an action.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::{Workspace, windows};
use glint_agent_ui::agent::{Activity, AgentView, chats_list, panel::Question};
use glint_extensions::glint::manifest::{PanelAccess, PanelContribution};
use glint_extensions::glint::panel::View;
use glint_tabs::items::extension_panel::Target;
use glint_work::host::work_asks::WorkTasks as _;
use glint_work_ui::{Turn, TurnGroup, list::chats_of};
use gpui_kit::{AnyWindowHandle, App, EntityId, WeakEntity};
use serde_json::{Value, json};

/// The chat list already tracks title, agent, family and activity. These
/// remaining changes may leave a badge unchanged. Watching just them keeps
/// streaming text and caret updates out of the panel's event queue.
#[derive(PartialEq)]
pub(super) struct ChatChanges {
    tickets: Vec<u64>,
    forms: usize,
    offline: bool,
    pull: Option<(u64, glint_github::PullState)>,
}

impl ChatChanges {
    pub fn of(chat: &AgentView) -> Self {
        let thread = chat.session().thread();
        Self {
            tickets: thread
                .pending_permissions()
                .iter()
                .map(|p| p.ticket())
                .collect(),
            forms: thread.pending_mcp_questions().len(),
            offline: chat.lost_machine(),
            pull: chat.pull_request().map(|pr| (pr.number, pr.state)),
        }
    }
}

/// Only views whose workspace both trusts the folder and allows this
/// extension may contribute sources or display the result. Cached access
/// drives drawing. An action or data transfer also checks the current
/// file, including during the file watcher's debounce interval.
pub(super) fn allowed(ws: &Workspace, extension: &str, cx: &App) -> bool {
    ws.host().read(cx).folder_trusted()
        && ws.tooling.panel_extensions.contains(extension)
        && !glint_project_host::extension_host::is_off(extension, cx)
        && ws
            .root(cx)
            .and_then(|root| glint_base::config::panel_exclusions(&root, cx))
            .is_some_and(|disabled| !disabled.iter().any(|id| id == extension))
}

#[derive(Clone)]
pub(super) enum Owner {
    Chat(WeakEntity<AgentView>),
    Task {
        window: AnyWindowHandle,
        workspace: WeakEntity<Workspace>,
        host: u64,
        folder: PathBuf,
        number: u32,
    },
}

#[derive(Clone)]
pub(super) struct Endpoint {
    pub owner: Owner,
    pub target: Target,
    pub project: PathBuf,
}

impl Endpoint {
    pub fn same(&self, other: &Self) -> bool {
        if self.project != other.project {
            return false;
        }
        match (&self.owner, &other.owner) {
            (Owner::Chat(a), Owner::Chat(b)) => {
                a == b
                    && match (&self.target.question, &other.target.question) {
                        (Some(a), Some(b)) => a.same_request(b),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (
                Owner::Task {
                    host: a,
                    folder: f,
                    number: x,
                    ..
                },
                Owner::Task {
                    host: b,
                    folder: g,
                    number: y,
                    ..
                },
            ) => a == b && f == g && x == y,
            _ => false,
        }
    }
}

#[derive(Default)]
pub(super) struct Sources {
    pub chats: Vec<Value>,
    pub tasks: Vec<Value>,
    pub targets: HashMap<String, Endpoint>,
    // A window can change its folder while a question from the old one
    // remains open in a second window. A new Work host means a new folder.
    pub windows: HashMap<AnyWindowHandle, u64>,
    /// The folders those windows show. Nothing of another folder may stay in a view.
    pub projects: HashSet<PathBuf>,
    pub partial: bool,
    pub loading: bool,
    bytes: usize,
}

/// A label has to fit in one Glint row. Discard control characters before
/// passing it to a component so it can also use it verbatim in the result.
fn label(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(120).collect()
}

fn project_name(root: &Path) -> String {
    root.file_name()
        .and_then(|f| f.to_str())
        .map(label)
        .unwrap_or_default()
}

/// A non-authoritative key for preferences across launches. Delivery always
/// uses the live entity and the host-issued request ticket, never this hash.
/// Extensions save it, so it must stay the same in every later Glint.
fn key(parts: &[&str]) -> String {
    glint_tasks::links::key(&parts.join("\0"))
}

/// One spelling of a folder for a key: without the `..` and the last separator that a command
/// line leaves in it, and with a capital letter of the drive. Links are not followed: that takes
/// the disk, and this runs for every chat and task.
fn spelled(folder: &Path) -> String {
    let mut plain = PathBuf::new();
    let folder = if folder.components().any(|part| part == Component::ParentDir) {
        for part in folder.components() {
            let named = matches!(plain.components().next_back(), Some(Component::Normal(_)));
            if part == Component::ParentDir && named {
                plain.pop();
            } else {
                plain.push(part);
            }
        }
        plain.as_path()
    } else {
        folder
    };
    let text = folder.to_string_lossy();
    let text = text.trim_end_matches(std::path::is_separator);
    match text.split_once(':') {
        Some((drive, rest)) if drive.len() == 1 => {
            format!("{}:{rest}", drive.to_ascii_uppercase())
        }
        _ => text.to_owned(),
    }
}

fn project_key(root: &Path) -> String {
    key(&[&spelled(root)])
}

pub(super) fn milliseconds(t: SystemTime) -> u64 {
    u64::try_from(t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()).unwrap_or(u64::MAX)
}

fn task_id(root: &Path, folder: &Path, n: u32) -> String {
    let place = key(&[&spelled(root), &spelled(folder)]);
    format!("task-{place}-{n}")
}

impl Sources {
    pub fn collect(extension: &str, panel: &PanelContribution, cx: &App) -> Self {
        let mut out = Self::default();
        let mut links = HashMap::new();
        let read_tasks = panel.access.contains(&PanelAccess::Tasks);
        let read_chats = panel.access.contains(&PanelAccess::Chats);
        let mut windows = windows::open_windows(cx);
        // Only a running board knows the live review and queue. Prefer it
        // over a passive read, then over a window still reading the folder.
        if read_tasks {
            windows.sort_by_key(|(_, ws)| {
                let work = &ws.read(cx).work;
                (work.tasks_read().is_none(), work.panel_snapshot().is_none())
            });
        }
        for (window, ws) in windows {
            let workspace = ws.read(cx);
            if !allowed(workspace, extension, cx) {
                continue;
            }
            out.windows.insert(window, workspace.work.id());
            let Some(root) = workspace.root(cx) else {
                continue;
            };
            if !out.projects.insert(root.clone()) || !read_tasks {
                continue;
            }
            if let Some(snapshot) = workspace
                .work
                .panel_snapshot()
                .filter(|s| s.project.as_deref() == Some(root.as_path()))
            {
                let task_links = workspace.work.panel_chat_links();
                let rows = workspace.work_chats(cx);
                out.partial |= snapshot.problem.is_some();
                for task in snapshot.tasks.iter().take(512) {
                    let number = task.number();
                    let id = task_id(&root, &snapshot.folder, number);
                    let title = label(&task.task.title);
                    let title = if title.is_empty() {
                        format!("#{number}")
                    } else {
                        title
                    };
                    let turn = Turn::of(task, &chats_of(number, &rows, &task_links), snapshot);
                    let status = match turn.group() {
                        TurnGroup::Waiting => "waiting",
                        TurnGroup::Working => "working",
                        TurnGroup::Queued => "queued",
                        TurnGroup::NotStarted => "idle",
                        TurnGroup::Done => "done",
                    };
                    let pr = snapshot
                        .reviews
                        .get(&number)
                        .and_then(|review| review.pull_request.as_ref());
                    let check = task.branch.as_ref().and_then(|branch| branch.checks);
                    let source = json!({
                        "id":id, "number":number, "project":project_name(&root), "projectId":project_key(&root),
                        "title":title,
                        "status":status,"stage":task.stage().as_str(),"ready":task.task.file.fields.ready,
                        "reviewed":task.task.file.fields.reviewed,"template":task.is_template(),
                        "created":task.task.file.fields.created.as_deref().map(label),"updatedAt":task.updated.map(milliseconds),
                        "machine":task.machine().map(|id| key(&[id])),
                        "pullRequest":pr.map(|pr|json!({"number":pr.number,"state":pr.state,"checks":check}))
                    });
                    if !out.room(&source) {
                        break;
                    }
                    out.tasks.push(source);
                    out.targets.insert(
                        id,
                        Endpoint {
                            owner: Owner::Task {
                                window,
                                workspace: ws.downgrade(),
                                host: workspace.work.id(),
                                folder: snapshot.folder.clone(),
                                number,
                            },
                            project: root.clone(),
                            target: Target {
                                title,
                                agent: None,
                                question: None,
                                chat: None,
                            },
                        },
                    );
                }
                out.partial |= snapshot.tasks.len() > 512;
                if read_chats {
                    links.insert(root, (snapshot.folder.clone(), task_links));
                }
            } else {
                out.loading = true;
                out.partial = true;
            }
        }
        if read_chats && let Some(registry) = chats_list::chats_read(cx) {
            let live = registry.live();
            let mut families = HashMap::new();
            for chat in &live {
                if let Some(snap) = registry.snapshot(chat)
                    && let Some(project) = &snap.project
                    && out.projects.contains(project)
                    && let Some(family) = &snap.family
                {
                    families.insert(family.clone(), chat_id(chat.entity_id()));
                }
            }
            for chat in live {
                let Some(snapshot) = registry.snapshot(&chat) else {
                    continue;
                };
                let Some(root) = &snapshot.project else {
                    continue;
                };
                if snapshot.blank || !out.projects.contains(root) {
                    continue;
                }
                let parent = snapshot.child.as_ref().and_then(|(f, _)| families.get(f));
                let task = links.get(root).and_then(|(folder, known)| {
                    known
                        .task_of_row(&registry.row(&chat, snapshot))
                        .map(|n| task_id(root, folder, n))
                });
                let data = chat.read(cx);
                let agent = snapshot.agent;
                let name = snapshot
                    .title
                    .as_deref()
                    .map(label)
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| agent.label().to_string());
                let endpoint = Endpoint {
                    owner: Owner::Chat(chat.downgrade()),
                    project: root.clone(),
                    target: Target {
                        title: name.clone(),
                        agent: Some(agent),
                        question: None,
                        chat: Some(chat.downgrade()),
                    },
                };
                let id = chat_id(chat.entity_id());
                let thread = data.session().thread();
                let forms = thread.pending_mcp_questions().len();
                let requests = thread.pending_permissions();
                let state = match snapshot.activity {
                    _ if forms > 0 || !requests.is_empty() => "waiting",
                    Activity::Waiting => "waiting",
                    Activity::Working => "working",
                    Activity::Finished => "finished",
                    Activity::Idle => "idle",
                };
                let mut questions = Vec::new();
                let mut targets = Vec::new();
                if !requests.is_empty() && !data.lost_machine() {
                    let offered = data.panel_questions();
                    out.partial |= offered.len() > 16;
                    for q in offered.into_iter().take(16) {
                        let qid = format!("{id}-{}", key(&[&q.ticket().to_string()]));
                        questions
                            .push(json!({"id":qid,"items":q.items,"acceptsText":q.accepts_text}));
                        targets.push((qid, q));
                    }
                }
                let remote = data.remote().map(|r| key(&[&r.id]));
                let pr = data.pull_request().map(
                    |p| json!({"number":p.number,"state":format!("{:?}",p.state).to_lowercase()}),
                );
                let source = json!({
                    "id":id,"session":snapshot.session.as_ref().map(|session| {
                        let machine = remote.as_deref().unwrap_or_default();
                        key(&[&spelled(root), agent.as_str(), session, machine])
                    }),
                    "project":project_name(root),"projectId":project_key(root),"agent":agent.as_str(),
                    "title":name,"status":state,"task":task.filter(|k|out.targets.contains_key(k)),
                    "parent":parent,"main":snapshot.main.is_some(),"terminal":snapshot.terminal.is_some(),
                    "machine":remote,"offline":data.lost_machine(),
                    "startedAt":snapshot.working_since.map(milliseconds),
                    "updatedAt":registry.place(&chat).map(milliseconds),
                    "questions":questions,"permissionCount":requests.iter().filter(|p|!p.is_question()).count(),
                    "formCount":forms,"pullRequest":pr
                });
                if !out.room(&source) {
                    break;
                }
                for (key, q) in targets {
                    let mut question = endpoint.clone();
                    if panel.access.contains(&PanelAccess::Reply) {
                        question.target.question = Some(q)
                    }
                    out.targets.insert(key, question);
                }
                out.chats.push(source);
                out.targets.insert(id, endpoint);
            }
        }
        out
    }

    pub fn still_allowed(&self, extension: &str, cx: &App) -> bool {
        let mut count = 0;
        for (handle, ws) in windows::open_windows(cx) {
            if let Some(host) = self.windows.get(&handle) {
                let workspace = ws.read(cx);
                if workspace.work.id() != *host || !allowed(workspace, extension, cx) {
                    return false;
                }
                count += 1;
            }
        }
        count == self.windows.len()
    }

    fn room(&mut self, source: &Value) -> bool {
        self.bytes += source.to_string().len();
        if self.bytes > 3 * 1024 * 1024 || self.chats.len() + self.tasks.len() >= 1024 {
            self.partial = true;
            false
        } else {
            true
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.chats == other.chats
            && self.tasks == other.tasks
            && self.partial == other.partial
            && self.loading == other.loading
            && self.windows == other.windows
            && self.targets.len() == other.targets.len()
            && self
                .targets
                .iter()
                .all(|(key, t)| other.targets.get(key).is_some_and(|v| v.same(t)))
    }

    /// The folders whose chats or tasks an extension was told about.
    pub fn told_of(&self) -> HashSet<PathBuf> {
        self.targets.values().map(|t| t.project.clone()).collect()
    }

    /// Whether the view on the screen, about the folders `shown`, can stay while the extension
    /// draws the next one. Text about a folder that is closed or withdrew its access can be
    /// anywhere in the view. Tasks that are still being read are not an empty list either.
    pub fn keep_view_of(&self, old: &Self, shown: &HashSet<PathBuf>) -> bool {
        let a_task_is_gone = old.targets.iter().any(|(id, was)| {
            matches!(was.owner, Owner::Task { .. }) && !self.targets.contains_key(id)
        });
        !self.windows.is_empty()
            && shown.is_subset(&self.projects)
            && !(self.loading && a_task_is_gone)
    }

    /// Takes out of a view made for `old` the rows whose chat or task is gone. A question that
    /// was answered leaves its row to the chat, so the list stays where it was.
    pub fn take_out_gone(&self, view: &mut View, old: &Self) {
        let now = |id: &str| -> Option<String> {
            if self.targets.contains_key(id) {
                return Some(id.to_owned());
            }
            let Owner::Chat(chat) = &old.targets.get(id)?.owner else {
                return None;
            };
            Some(chat_id(chat.entity_id())).filter(|id| self.targets.contains_key(id))
        };
        for section in &mut view.sections {
            section.rows.retain_mut(|row| {
                let Some(was) = row.target.take() else {
                    return true;
                };
                row.target = now(&was);
                if row.target.as_ref() != Some(&was) {
                    row.reply = None;
                }
                row.target.is_some()
            });
        }
        for filter in &mut view.filters {
            filter.target = filter.target.take().and_then(|id| now(&id));
        }
    }

    pub fn may_answer(&self, target: &str, question: &Question) -> bool {
        self.targets
            .get(target)
            .and_then(|x| x.target.question.as_ref())
            .is_some_and(|now| now.same_request(question))
    }
}

fn chat_id(chat: EntityId) -> String {
    format!("chat-{}", chat.as_u64())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Extensions keep these keys in their own state: a value that changes with a later Glint
    /// would take the person's preferences away.
    #[test]
    fn the_keys_an_extension_saves_never_change() {
        let root = Path::new("/projects/example");
        assert_eq!(project_key(root), "5d101c0d86540685");
        assert_eq!(
            task_id(root, Path::new("tasks"), 7),
            "task-3a6439c4bcb4963f-7"
        );
        assert_ne!(key(&["a", "bc"]), key(&["ab", "c"]));
    }

    #[test]
    fn a_path_from_a_command_line_gives_the_same_keys() {
        let (root, slash) = (
            Path::new("/projects/example"),
            Path::new("/projects/example/"),
        );
        assert_eq!(project_key(slash), project_key(root));
        assert_eq!(
            task_id(slash, Path::new("tasks/"), 7),
            task_id(root, Path::new("tasks"), 7)
        );
        assert_eq!(
            project_key(Path::new("/projects/site/../example")),
            // The separators are the system's own once a part is taken out.
            project_key(&root.components().collect::<PathBuf>())
        );
        assert_eq!(
            spelled(Path::new("../tasks")),
            spelled(Path::new("a/../../tasks"))
        );
        assert_eq!(spelled(Path::new("c:\\example")), "C:\\example");
        assert_eq!(spelled(Path::new("/a:b/c")), "/a:b/c");
    }
}
