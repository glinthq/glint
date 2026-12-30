//! The tools only a project's main chat gets, on the same server as those that start chats: the
//! project's memory and its tasks. What they do is the app's.

use serde_json::{Value, json};

use super::Policy;
use super::tools::{self, Arguments, BadCall, Startable, tool};

/// Adds a line to the project's memory, or replaces one.
pub const REMEMBER: &str = "remember";
/// Takes a line out of the project's memory.
pub const FORGET: &str = "forget";
/// Lists the project's tasks.
pub const LIST_TASKS: &str = "list_tasks";
/// Makes a task.
pub const CREATE_TASK: &str = "create_task";
/// Moves a task to another stage.
pub const SET_TASK_STAGE: &str = "set_task_stage";

/// The stages a task moves through, as `Glint task status` names them.
const STAGES: [&str; 5] = ["inbox", "plan", "in-progress", "review", "done"];

/// A tool of the main chat's called with arguments that hold together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MainCall {
    /// `remember`.
    Remember {
        /// The fact.
        fact: String,
        /// The line it takes the place of, as it stands or a part only it has.
        replaces: Option<String>,
    },
    /// `forget`.
    Forget {
        /// The line, as it stands or a part only it has.
        fact: String,
    },
    /// `list_tasks`.
    ListTasks,
    /// `create_task`.
    CreateTask {
        /// The task's title.
        title: String,
        /// What is to be done.
        text: String,
    },
    /// `set_task_stage`.
    SetTaskStage {
        /// The task's number.
        task: u32,
        /// The stage, unchecked: Work says which there are.
        stage: String,
    },
}

/// The arguments the tool `name` takes; `None`: it is none of these.
pub(super) fn takes(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        REMEMBER => &["fact", "replaces"],
        FORGET => &["fact"],
        LIST_TASKS => &[],
        CREATE_TASK => &["title", "text"],
        SET_TASK_STAGE => &["task", "stage"],
        _ => return None,
    })
}

/// Reads a call of the tool `name`, one [`takes`] knows.
pub(super) fn read(name: &str, arguments: &Arguments) -> Result<MainCall, BadCall> {
    Ok(match name {
        REMEMBER => MainCall::Remember {
            fact: arguments.required("fact")?,
            replaces: arguments.text("replaces")?,
        },
        FORGET => MainCall::Forget {
            fact: arguments.required("fact")?,
        },
        CREATE_TASK => MainCall::CreateTask {
            title: arguments.required("title")?,
            text: arguments.text("text")?.unwrap_or_default(),
        },
        SET_TASK_STAGE => MainCall::SetTaskStage {
            task: arguments
                .number("task")?
                .and_then(|number| u32::try_from(number).ok())
                .ok_or(BadCall::Missing("task"))?,
            stage: arguments.required("stage")?,
        },
        _ => MainCall::ListTasks,
    })
}

/// What the server tells the main chat about itself. How it works is in its role
/// ([`crate::main_chat`]); this is only what the tools are.
pub fn instructions(policy: Policy) -> String {
    let mut text = String::from(
        "These tools are for coordinating the project in Glint, the editor this chat is in: its \
         memory and its tasks",
    );
    if policy.starts_chats() {
        text.push_str(
            ", and chats of your own. Each chat you start is an ordinary chat with an agent of \
             its own, which the person sees in their list, can open and can write in.\n\
             A started chat knows nothing of this one: say in the prompt all it needs, and what \
             to answer with, since only its last message comes back to you.\n\
             A chat may do no more without asking than this one. What it asks, the person \
             answers in that chat; you cannot",
        );
    }
    text.push_str(
        ".\nGlint writes to you here when a chat you started ends its turn, fails or waits for \
         the person, and when a task you made needs the person, is done or has failed. End your \
         turn instead of waiting.",
    );
    text
}

/// The tools of a main chat with `policy`: those for chats, where it may start them, and its
/// own.
pub fn list(policy: Policy, agents: &[Startable]) -> Vec<Value> {
    let mut list = tools::list(policy, agents);
    for tool in &mut list {
        // An ordinary chat starts others only when asked to; this one hands work out.
        if tool["name"] == tools::START {
            tool["description"] = json!(
                "Starts another chat in Glint and gives it a first message. Answers at once with \
                 the chat's id; its result comes later, by itself."
            );
        }
    }
    let line =
        "The line, as it stands in the memory or a part only it has. Left out: a line is added.";
    list.extend([
        tool(
            REMEMBER,
            "Remember",
            "Keeps a fact about the project in its memory, a line of .glint/memory.md, which the \
             person can read and edit and which later sessions and the chats you start are given. \
             For what the person decides or prefers; never for passwords, keys or other secrets.",
            json!({
                "fact": { "type": "string", "description": "The fact, in one line." },
                "replaces": { "type": "string", "description": line },
            }),
            &["fact"],
            false,
        ),
        tool(
            FORGET,
            "Forget",
            "Takes a line out of the project's memory.",
            json!({
                "fact": { "type": "string", "description": "The line, as it stands in the memory or a part only it has." },
            }),
            &["fact"],
            false,
        ),
        tool(
            LIST_TASKS,
            "List tasks",
            "Lists the project's tasks that are not done: number, title, stage and whose turn it \
             is. The last ones done are listed after them.",
            json!({}),
            &[],
            true,
        ),
        tool(
            CREATE_TASK,
            "Create a task",
            "Makes a task in the project's Work, in Inbox, where the person sees it. Only for work \
             the person asked for. Answers with its number.",
            json!({
                "title": { "type": "string", "description": "A short title: \"Move the settings to JSON\"." },
                "text": { "type": "string", "description": "What is to be done and why, with all the person said of it, in Markdown." },
            }),
            &["title"],
            false,
        ),
        tool(
            SET_TASK_STAGE,
            "Move a task",
            "Moves a task to another stage of Work. Only when the person asked for that move of that \
             task: in-progress approves its plan and an agent builds it, review says it is built, \
             done closes it. Never as your own idea, nor because its work looks finished. When the stage \
             says more than was done, move it and say so.",
            json!({
                "task": { "type": "integer", "minimum": 1, "description": "The task's number: 12." },
                "stage": { "type": "string", "enum": STAGES, "description": "The stage." },
            }),
            &["task", "stage"],
            false,
        ),
    ]);
    list
}
