//! The tools a chat's agent gets for chats of its own, as MCP describes them, and what it
//! passes them, read strictly: a wrong call is told what is wrong with it, and nothing is
//! started or sent for it.

use std::time::Duration;

use glint_platform::num::saturate;
use serde_json::{Map, Value, json};

use super::Policy;
use super::access::Step;
use super::main_tools::{self, MainCall};
use crate::protocol::AGENT_STEP;
use crate::thread::ToolCall;

/// The longest `wait_for_chats` holds a call: agents cut a longer one off (Codex after 60
/// seconds) or move it to the background (Claude Code after two minutes).
pub const LONGEST_WAIT: Duration = Duration::from_secs(45);

/// How many characters of a reply one `read_chat` gives.
pub const READ_AT_ONCE: usize = 40_000;

/// The start of `start_chat`'s answer, before the new chat's id.
const STARTED: &str = "Started ";

/// A tool's names, as they are called.
pub const START: &str = "start_chat";
/// Writes to a child.
pub const SEND: &str = "send_to_chat";
/// Waits for children's turns to end.
pub const WAIT: &str = "wait_for_chats";
/// Reads a child's last reply.
pub const READ: &str = "read_chat";
/// Stops a child's turn.
pub const STOP: &str = "stop_chat";
/// Lists the children.
pub const LIST: &str = "list_chats";

/// An agent a chat can start: what `agent` takes, and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startable {
    /// The agent's or the profile's id, as settings name it: "claude", "codex", "work".
    pub id: String,
    /// The name a chat with it shows: "Claude", "Claude (Work)".
    pub name: String,
}

/// What `start_chat` is asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// The child's first message.
    pub prompt: String,
    /// The chat's title.
    pub title: Option<String>,
    /// An agent's or a profile's id; left out: the parent's own.
    pub agent: Option<String>,
    /// A model as the agent names it.
    pub model: Option<String>,
    /// A thinking effort as the agent names it.
    pub effort: Option<String>,
    /// How much it may do unasked, never above the parent.
    pub access: Option<Step>,
    /// Whether it works in a git worktree of its own.
    pub worktree: bool,
}

/// A tool called with arguments that hold together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// `start_chat`.
    Start(Start),
    /// `send_to_chat`.
    Send {
        /// The child's id.
        chat: String,
        /// What to write to it.
        message: String,
    },
    /// `wait_for_chats`.
    Wait {
        /// The children waited for; `None`: those that work.
        chats: Option<Vec<String>>,
        /// Until every one of them ended, not the first.
        all: bool,
        /// How long at most.
        timeout: Duration,
    },
    /// `read_chat`.
    Read {
        /// The child's id.
        chat: String,
        /// The character of the reply to read from.
        from: usize,
    },
    /// `stop_chat`.
    Stop {
        /// The child's id.
        chat: String,
    },
    /// `list_chats`.
    List,
    /// One of the tools only a project's main chat has.
    Main(MainCall),
}

/// What is wrong with a call, in words its agent can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadCall {
    /// No tool has this name.
    UnknownTool(String),
    /// The arguments are not an object.
    NotAnObject,
    /// A required argument is missing or empty.
    Missing(&'static str),
    /// An argument the tool does not take, and those it takes.
    UnknownArgument {
        /// What was passed.
        name: String,
        /// What the tool takes.
        takes: &'static [&'static str],
    },
    /// An argument of the wrong kind, and what it should be.
    Wrong {
        /// The argument.
        name: &'static str,
        /// "text", "true or false", "one of read, ask, edit".
        wants: &'static str,
    },
}

impl std::fmt::Display for BadCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BadCall::UnknownTool(name) => write!(f, "There is no tool \"{name}\" here."),
            BadCall::NotAnObject => f.write_str("The arguments must be an object."),
            BadCall::Missing(name) => write!(f, "\"{name}\" is missing or empty."),
            BadCall::UnknownArgument { name, takes: [] } => {
                write!(f, "\"{name}\" is not an argument: this tool takes none.")
            }
            BadCall::UnknownArgument { name, takes } => write!(
                f,
                "\"{name}\" is not an argument of this tool. It takes: {}.",
                takes.join(", ")
            ),
            BadCall::Wrong { name, wants } => write!(f, "\"{name}\" must be {wants}."),
        }
    }
}

impl std::error::Error for BadCall {}

/// Reads a call of the tool `name`.
pub fn read(name: &str, arguments: &Value) -> Result<Call, BadCall> {
    let takes: &'static [&'static str] = match name {
        START => &[
            "prompt", "title", "agent", "model", "effort", "access", "worktree",
        ],
        SEND => &["chat", "message"],
        WAIT => &["chats", "all", "timeout_seconds"],
        READ => &["chat", "from"],
        STOP => &["chat"],
        LIST => &[],
        _ => main_tools::takes(name).ok_or_else(|| BadCall::UnknownTool(name.to_owned()))?,
    };
    let empty = Map::new();
    let given = match arguments {
        Value::Null => &empty,
        Value::Object(given) => given,
        _ => return Err(BadCall::NotAnObject),
    };
    if let Some(name) = given.keys().find(|key| !takes.contains(&key.as_str())) {
        return Err(BadCall::UnknownArgument {
            name: name.clone(),
            takes,
        });
    }
    let arguments = Arguments(given);
    Ok(match name {
        START => Call::Start(Start {
            prompt: arguments.required("prompt")?,
            title: arguments.text("title")?,
            agent: arguments.text("agent")?,
            model: arguments.text("model")?,
            effort: arguments.text("effort")?,
            access: match arguments.text("access")?.as_deref() {
                None => None,
                Some("read") => Some(Step::Read),
                Some("ask") => Some(Step::Ask),
                Some("edit") => Some(Step::Edit),
                Some(_) => {
                    return Err(BadCall::Wrong {
                        name: "access",
                        wants: "one of \"read\", \"ask\", \"edit\"",
                    });
                }
            },
            worktree: arguments.yes("worktree")?,
        }),
        SEND => Call::Send {
            chat: arguments.required("chat")?,
            message: arguments.required("message")?,
        },
        WAIT => Call::Wait {
            chats: arguments.list("chats")?,
            all: arguments.yes("all")?,
            timeout: match arguments.number("timeout_seconds")? {
                Some(seconds) => Duration::from_secs(seconds).min(LONGEST_WAIT),
                None => LONGEST_WAIT,
            },
        },
        READ => Call::Read {
            chat: arguments.required("chat")?,
            from: arguments
                .number("from")?
                .map_or(0, |from| usize::try_from(from).unwrap_or(usize::MAX)),
        },
        STOP => Call::Stop {
            chat: arguments.required("chat")?,
        },
        LIST => Call::List,
        _ => Call::Main(main_tools::read(name, &arguments)?),
    })
}

/// A call's arguments; one that is `null` counts as left out, as some agents write it.
pub(super) struct Arguments<'a>(&'a Map<String, Value>);

impl Arguments<'_> {
    fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    /// Text; empty text counts as left out.
    pub(super) fn text(&self, name: &'static str) -> Result<Option<String>, BadCall> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(text)) => {
                Ok(Some(text.trim().to_owned()).filter(|text| !text.is_empty()))
            }
            Some(_) => Err(BadCall::Wrong {
                name,
                wants: "text",
            }),
        }
    }

    pub(super) fn required(&self, name: &'static str) -> Result<String, BadCall> {
        self.text(name)?.ok_or(BadCall::Missing(name))
    }

    fn yes(&self, name: &'static str) -> Result<bool, BadCall> {
        match self.get(name) {
            None => Ok(false),
            Some(Value::Bool(yes)) => Ok(*yes),
            Some(_) => Err(BadCall::Wrong {
                name,
                wants: "true or false",
            }),
        }
    }

    pub(super) fn number(&self, name: &'static str) -> Result<Option<u64>, BadCall> {
        let wrong = BadCall::Wrong {
            name,
            wants: "a whole number, 0 or more",
        };
        match self.get(name) {
            None => Ok(None),
            // `30.0` is how some agents write 30.
            Some(value) => match (value.as_u64(), value.as_f64()) {
                (Some(number), _) => Ok(Some(number)),
                (None, Some(number)) if number >= 0.0 && number.fract() == 0.0 => {
                    Ok(Some(saturate(number)))
                }
                _ => Err(wrong),
            },
        }
    }

    /// A list of texts, or one text for a list of one; an empty list counts as left out.
    fn list(&self, name: &'static str) -> Result<Option<Vec<String>>, BadCall> {
        let wrong = || BadCall::Wrong {
            name,
            wants: "a list of chat ids",
        };
        let list = match self.get(name) {
            None => return Ok(None),
            Some(Value::String(one)) => vec![one.trim().to_owned()],
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| item.as_str().map(|item| item.trim().to_owned()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(wrong)?,
            Some(_) => return Err(wrong()),
        };
        Ok(Some(list).filter(|list| !list.is_empty()))
    }
}

/// What the server tells an agent about itself, for a chat with `policy`; empty when the
/// chat starts no chats.
pub fn instructions(policy: Policy) -> String {
    if !policy.starts_chats() {
        return String::new();
    }
    "These tools start and run other chats in Glint, the editor this chat is in. Each is an \
     ordinary chat with an agent of its own (this one's or another), which the person sees in \
     their list, can open and can write in.\n\
     Use them only when the person asks, in a message, for work to go to another chat or \
     another agent. For parts of your own work use what you already have.\n\
     A started chat knows nothing of this one: say in the prompt all it needs, and what to \
     answer with, since only its last message comes back to you.\n\
     When a chat you started ends its turn, fails, or waits for the person, Glint writes to \
     you here. So after starting chats you can end your turn, or call wait_for_chats when you \
     have nothing else to do without their answers.\n\
     A chat may do no more without asking than this one. What it asks, the person answers in \
     that chat; you cannot."
        .to_owned()
}

/// The tools of a chat with `policy`, as `tools/list` gives them; `agents` are those it can
/// start.
pub fn list(policy: Policy, agents: &[Startable]) -> Vec<Value> {
    if !policy.starts_chats() {
        return Vec::new();
    }
    let agents = agents
        .iter()
        .map(|agent| format!("\"{}\" ({})", agent.id, agent.name))
        .collect::<Vec<_>>()
        .join(", ");
    let agent = if agents.is_empty() {
        "Which agent; left out: the same as this chat's.".to_owned()
    } else {
        format!("Which agent; left out: the same as this chat's. One of: {agents}.")
    };
    let chat = json!({ "type": "string", "description": "The chat's id, as start_chat gave it: \"chat-1\"." });
    vec![
        tool(
            START,
            "Start a chat",
            "Starts another chat in Glint and gives it a first message. Only when the person \
             asked for another chat or agent. Answers at once with the chat's id; its result \
             comes later, by itself.",
            json!({
                "prompt": { "type": "string", "description": "The chat's first message: everything it needs to know, and what to answer with at the end." },
                "title": { "type": "string", "description": "A short title for the person's list: \"Review the diff\"." },
                "agent": { "type": "string", "description": agent },
                "model": { "type": "string", "description": "A model of that agent, by its id or its name. Left out: this chat's for the same agent, else the one the person picked last." },
                "effort": { "type": "string", "description": "A thinking effort, as that agent names it." },
                "access": { "type": "string", "enum": ["read", "ask", "edit"], "description": "The most it may do without asking the person: read, ask before every change, or edit files. Never more than this chat may." },
                "worktree": { "type": "boolean", "description": "true: it works in a git worktree and a branch of its own, so its edits do not touch this folder. Left out: in this chat's folder." },
            }),
            &["prompt"],
            false,
        ),
        tool(
            SEND,
            "Write to a chat",
            "Writes to a chat you started: into its running turn where its agent takes that, \
             else after it. A chat that does nothing starts a new turn.",
            json!({
                "chat": chat,
                "message": { "type": "string", "description": "What to write." },
            }),
            &["chat", "message"],
            false,
        ),
        tool(
            WAIT,
            "Wait for chats",
            "Waits until a chat you started ends its turn or waits for the person, and gives its \
             last message. Holds for 45 seconds at most: when it answers that they still work, \
             call it again or end your turn, and Glint writes to you when one ends.",
            json!({
                "chats": { "type": "array", "items": { "type": "string" }, "description": "The chats' ids. Left out: every one that works." },
                "all": { "type": "boolean", "description": "true: until every one of them ended, not the first." },
                "timeout_seconds": { "type": "integer", "minimum": 0, "maximum": LONGEST_WAIT.as_secs(), "description": "How long to wait at most." },
            }),
            &[],
            true,
        ),
        tool(
            READ,
            "Read a chat",
            "Gives the state of a chat you started and its last message whole, a long one in \
             parts.",
            json!({
                "chat": chat,
                "from": { "type": "integer", "minimum": 0, "description": "The character to read from, as the part before said." },
            }),
            &["chat"],
            true,
        ),
        tool(
            STOP,
            "Stop a chat",
            "Stops the turn of a chat you started, as the person's Stop does. The chat stays and \
             can be written to again.",
            json!({ "chat": chat }),
            &["chat"],
            false,
        ),
        tool(
            LIST,
            "List chats",
            "Lists the chats you started, how many more may work at once, and the agents you can \
             start.",
            json!({}),
            &[],
            true,
        ),
    ]
}

pub(super) fn tool(
    name: &str,
    title: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    reads: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "title": title,
            "readOnlyHint": reads,
            "destructiveHint": false,
            "openWorldHint": false,
        },
    })
}

/// `start_chat`'s answer about the chat `id`: `about` says the rest.
pub fn started(id: &str, about: &str) -> String {
    format!("{STARTED}{id}: {about}")
}

/// The id of the chat a `start_chat` step started, read from its answer; `None` when it
/// started none.
pub fn started_in(answer: &str) -> Option<&str> {
    let at = answer.find(STARTED)? + STARTED.len();
    let id = answer[at..].split(':').next()?;
    let number = id.strip_prefix("chat-")?;
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

/// The id of the chat the step `tool` started, when it is a `start_chat` of Glint's server
/// that did: Claude Code and Codex name the server and the tool, an ACP agent gives a step a
/// title of its own.
pub fn started_by(tool: &ToolCall) -> Option<&str> {
    let is_start = match tool.name.strip_prefix("mcp__glint") {
        Some(rest) => rest.ends_with(&format!("__{START}")),
        None => {
            tool.name == AGENT_STEP
                && tool.input["title"]
                    .as_str()
                    .is_some_and(|title| title.contains(START))
        }
    };
    if !is_start {
        return None;
    }
    let result = tool.result.as_ref().filter(|result| !result.is_error)?;
    started_in(&result.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The step that started a chat is known whichever agent took it and in whatever words
    /// it puts the answer, and only that one.
    #[test]
    #[rustfmt::skip]
    fn the_step_that_started_a_chat() {
        let start = "mcp__glint__start_chat";
        let titled = |title: &str| json!({ "title": title });
        let answer = started("chat-12", "\"Look\", Claude Code, only reads.");
        let wrapped = format!("Output:\n{answer}");
        for (name, input, text, is_error, chat) in [
            (start, json!({}), answer.as_str(), false, Some("chat-12")),
            ("mcp__glint-chats-2__start_chat", json!({}), &answer, false, Some("chat-12")),
            (AGENT_STEP, titled("glint: start_chat"), &wrapped, false, Some("chat-12")),
            // Another tool that shows the same words.
            ("mcp__glint__list_chats", json!({}), &answer, false, None),
            ("Read", json!({}), &answer, false, None),
            (AGENT_STEP, titled("Read notes.txt"), &answer, false, None),
            // A call that was refused, and answers that name no chat.
            (start, json!({}), &answer, true, None),
            (start, json!({}), "4 chats work already.", false, None),
            (start, json!({}), "Started something else: chat-1", false, None),
            (start, json!({}), "Started chat-: x", false, None),
        ] {
            let mut step = ToolCall::new("t-1", name, input);
            assert_eq!(started_by(&step), None, "it still runs");
            step.result = Some(crate::ToolResult { text: text.into(), images: 0, structured: None, is_error });
            assert_eq!(started_by(&step), chat, "{name} {text}");
        }
    }

    /// What an agent asks for is read whole, or it is told what is wrong in words it can act on.
    #[test]
    #[rustfmt::skip]
    fn calls_are_read_or_told_what_is_wrong() {
        let review = Start {
            prompt: "Review the diff".into(),
            title: None,
            agent: Some("codex".into()),
            model: Some("gpt-6".into()),
            effort: Some("high".into()),
            access: Some(Step::Read),
            worktree: true,
        };
        let any = Call::Wait { chats: None, all: false, timeout: LONGEST_WAIT };
        let one = Call::Wait { chats: Some(vec!["chat-2".into()]), all: true, timeout: LONGEST_WAIT };
        let remember = MainCall::Remember { fact: "Tabs".into(), replaces: None };
        let stage = MainCall::SetTaskStage { task: 12, stage: "review".into() };
        for (tool, arguments, answer) in [
            (START, json!({ "prompt": "Review the diff", "title": null, "agent": "codex", "model": "gpt-6",
                "effort": "high", "access": "read", "worktree": true }), Ok(Call::Start(review))),
            (WAIT, Value::Null, Ok(any)),
            // Never longer than an agent lets a call run.
            (WAIT, json!({ "chats": "chat-2", "all": true, "timeout_seconds": 600 }), Ok(one)),
            (READ, json!({ "chat": "chat-1", "from": 40000.0 }), Ok(Call::Read { chat: "chat-1".into(), from: 40_000 })),
            (LIST, json!({}), Ok(Call::List)),
            ("remember", json!({ "fact": "Tabs", "replaces": null }), Ok(Call::Main(remember))),
            ("set_task_stage", json!({ "task": 12, "stage": "review" }), Ok(Call::Main(stage))),
            ("list_tasks", json!({}), Ok(Call::Main(MainCall::ListTasks))),

            (START, json!({}), Err("\"prompt\" is missing or empty.")),
            (START, json!({ "prompt": "  " }), Err("\"prompt\" is missing or empty.")),
            (START, json!({ "prompt": 5 }), Err("\"prompt\" must be text.")),
            (START, json!({ "prompt": "Go", "worktree": "yes" }), Err("\"worktree\" must be true or false.")),
            (START, json!({ "prompt": "Go", "access": "all" }), Err("\"access\" must be one of \"read\", \"ask\", \"edit\".")),
            (STOP, json!({ "chat": "chat-1", "force": true }), Err("\"force\" is not an argument of this tool. It takes: chat.")),
            (LIST, json!({ "all": true }), Err("\"all\" is not an argument: this tool takes none.")),
            (LIST, json!([]), Err("The arguments must be an object.")),
            ("delete_chat", json!({}), Err("There is no tool \"delete_chat\" here.")),
            (WAIT, json!({ "chats": [1] }), Err("\"chats\" must be a list of chat ids.")),
            (READ, json!({ "chat": "chat-1", "from": -3 }), Err("\"from\" must be a whole number, 0 or more.")),
            (SEND, json!({ "chat": "chat-1" }), Err("\"message\" is missing or empty.")),
            ("set_task_stage", json!({ "stage": "review" }), Err("\"task\" is missing or empty.")),
            ("forget", json!({ "fact": " " }), Err("\"fact\" is missing or empty.")),
            ("create_task", json!({ "title": "A", "stage": "plan" }), Err("\"stage\" is not an argument of this tool. It takes: title, text.")),
        ] {
            let read = read(tool, &arguments).map_err(|wrong| wrong.to_string());
            assert_eq!(read, answer.map_err(str::to_owned), "{tool} {arguments}");
        }
    }

    /// A chat's tools and a main chat's, whose own five stay when it may start no chats: each
    /// is described with the arguments the reader takes.
    #[test]
    fn the_lists_say_what_the_reader_takes() {
        let agents = [Startable {
            id: "codex".into(),
            name: "Codex".into(),
        }];
        let names = |tools: &[Value]| -> Vec<String> {
            let names = tools.iter().map(|tool| tool["name"].as_str().unwrap());
            names.map(str::to_owned).collect()
        };
        let mut all = vec![START, SEND, WAIT, READ, STOP, LIST];
        let ordinary = list(Policy::of_a_chat(4), &agents);
        assert_eq!(names(&ordinary), all);
        let own = [
            "remember",
            "forget",
            "list_tasks",
            "create_task",
            "set_task_stage",
        ];
        let none = Policy {
            running: 0,
            levels: 0,
        };
        assert_eq!(names(&main_tools::list(none, &[])), own);
        assert!(!main_tools::instructions(none).contains("A started chat"));
        let main = main_tools::list(Policy::of_a_main_chat(4), &agents);
        all.extend(own);
        assert_eq!(names(&main), all);

        for tool in ordinary.iter().chain(&main) {
            let name = tool["name"].as_str().unwrap();
            // An unknown argument's error lists what the reader takes.
            let mut takes: Vec<&str> = match read(name, &json!({ "?": 1 })) {
                Err(BadCall::UnknownArgument { takes, .. }) => takes.to_vec(),
                other => panic!("{name}: {other:?}"),
            };
            let schema = &tool["inputSchema"];
            let described = schema["properties"].as_object().unwrap().keys();
            let mut described: Vec<&str> = described.map(String::as_str).collect();
            described.sort_unstable();
            takes.sort_unstable();
            assert_eq!(described, takes, "{name}");
            for required in schema["required"].as_array().unwrap() {
                assert!(takes.contains(&required.as_str().unwrap()), "{name}");
            }
        }
        // An ordinary chat starts others only when asked to; a main chat decides itself.
        let words = |tools: &[Value]| tools[0].to_string();
        assert!(words(&ordinary).contains("\\\"codex\\\" (Codex)"));
        assert!(words(&ordinary).contains("Only when the person"));
        assert!(!words(&main).contains("Only when the person"));
        assert!(instructions(Policy::of_a_chat(4)).contains("only when the person asks"));
    }
}
