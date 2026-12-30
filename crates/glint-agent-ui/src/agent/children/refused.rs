//! Why a tool of Glint's server did not do what it was called for, in words its agent reads
//! and can act on.

use std::fmt;

use glint_agent::NoModel;
use glint_agent::children::access::Step;
use glint_agent::children::family::TooMany;
use glint_project::git::worktree::WorktreeError;

use crate::agent::worktree::Ended;

/// The setting that says how many chats of one chat's may work at once.
const LIMIT_KEY: &str = "glint.agent.maxChildChats";

/// Why a call was refused. Chats are named as the answers name them ([`super::calls`]).
#[derive(Debug)]
pub(super) enum Refused {
    /// The chat that calls has no tab and no agent any more.
    Closed,
    /// It may not start chats.
    MayNot,
    /// The tool is a project's main chat's.
    NotMain,
    /// It never started one.
    NoChats,
    /// It started none with this id.
    NoSuchChat { id: String, yours: Vec<String> },
    /// As many of its chats work as may.
    NoRoom(TooMany),
    /// Neither an agent nor a profile is called so.
    NoAgent { name: String, known: Vec<String> },
    /// The agent has no model called so.
    NoModel(NoModel),
    /// The agent has no mode that does as little by itself as `at_most`.
    NoMode { agent: String, at_most: Step },
    /// The chat is in a mode of its agent's own, and `agent` can be neither in the same nor
    /// held to `at_most`.
    OwnMode { agent: String, mode: String },
    /// No window of Glint's is open.
    NoWindow,
    /// No worktree can be made for the new chat.
    NoWorktree(WorktreeError),
    /// The chat it started is not open any more.
    ChatClosed(String),
    /// The person gave the chat it started more rights than it has itself.
    MayDoMore(String),
    /// The worktree of the chat it started is no longer its own.
    Ended(Ended),
    /// The person is picking an earlier message of the chat it started to go on from.
    GoingBack,
    /// `read_chat` asks for more of a message than there is.
    NothingFrom {
        id: String,
        from: usize,
        whole: usize,
    },
    /// The turn that waited is over.
    TurnEnded,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Closed => f.write_str("This chat is closed in Glint."),
            Refused::MayNot => {
                f.write_str("This chat may not start or run other chats (glint.agent.childChats).")
            }
            Refused::NotMain => f.write_str(
                "Only the project's main chat keeps its memory and its tasks. Say in your answer \
                 what is worth keeping or doing.",
            ),
            Refused::NoChats => f.write_str("You have started no chats. start_chat starts one."),
            Refused::NoSuchChat { id, yours } => {
                write!(
                    f,
                    "You started no chat \"{id}\". Yours are: {}.",
                    yours.join(", ")
                )
            }
            Refused::NoRoom(TooMany { working }) => write!(
                f,
                "{working} chats you started still work, and no more may at once ({LIMIT_KEY}). \
                 Wait for one with wait_for_chats, or stop one, then call again: nothing was \
                 started."
            ),
            Refused::NoAgent { name, known } => write!(
                f,
                "Glint has no agent \"{name}\". It has: {}. Nothing was started.",
                known.join(", ")
            ),
            Refused::NoModel(why) => write!(f, "{why} Nothing was started."),
            Refused::NoMode { agent, at_most } => write!(
                f,
                "{agent} has no mode that does as little without asking as this chat may ({}). \
                 Nothing was started.",
                step_words(*at_most)
            ),
            Refused::OwnMode { agent, mode } => write!(
                f,
                "This chat is in its agent's own mode \"{mode}\", and Glint cannot tell what that \
                 lets it do without asking. So it starts chats of its own agent in the same mode \
                 (leave out \"agent\" and \"access\"), and of others only where they just read, \
                 which {agent} has no mode for. Nothing was started."
            ),
            Refused::NoWindow => f.write_str("Glint has no window open to start a chat in."),
            Refused::NoWorktree(why) => write!(f, "No worktree can be made here: {why}"),
            Refused::ChatClosed(chat) => write!(
                f,
                "{chat} is closed in Glint: the person closed it, or Glint was started again. \
                 read_chat gives its last message. To go on with it, start a new chat and say \
                 what it needs."
            ),
            Refused::MayDoMore(chat) => write!(
                f,
                "{chat} may do more without asking than this chat now: the person changed one of \
                 them. Only the person can write to it until then."
            ),
            Refused::Ended(ended) => f.write_str(&ended.text()),
            Refused::GoingBack => {
                f.write_str("The person is taking it back to an earlier message.")
            }
            Refused::NothingFrom { id, from, whole } => write!(
                f,
                "The last message of {id} has {whole} characters: there is nothing from {from} \
                 on."
            ),
            Refused::TurnEnded => f.write_str(
                "Your turn has ended. Glint writes to you when a chat you started ends.",
            ),
        }
    }
}

impl std::error::Error for Refused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Refused::NoWorktree(why) => Some(why),
            Refused::NoRoom(why) => Some(why),
            Refused::NoModel(why) => Some(why),
            _ => None,
        }
    }
}

/// What a chat at `step` does without asking, in words.
pub(super) fn step_words(step: Step) -> &'static str {
    match step {
        Step::Read => "only reads",
        Step::Ask => "asks the person before it changes anything",
        Step::Edit => "edits files without asking",
        Step::Sandbox => "edits files and runs commands in its sandbox without asking",
        Step::Auto => "decides itself what to ask the person",
        Step::All => "asks nothing",
    }
}
