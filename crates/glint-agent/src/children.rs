//! Chats an agent starts: one chat's agent (the parent) starts, steers, waits for, reads and stops
//! ordinary Glint chats (its children), through tools Glint gives it over MCP.
//!
//! This module holds what needs no window: the MCP server the tools come from
//! ([`server`]), the tools and their arguments ([`tools`]), what a chat may do with chats
//! ([`Policy`]), how much a child may do unasked ([`access`]), the texts Glint writes
//! between a chat and its children ([`letters`]) and the record of who started whom and
//! what is still to be told ([`family`]). The chats themselves are the app's.

pub mod access;
pub mod family;
pub mod letters;
pub mod main_tools;
pub mod server;
pub mod tools;

/// What a chat may do with chats, kept in its family's record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// How many of its children may work at once.
    pub running: usize,
    /// How many levels of chats it may start: `0` gives it no tools, `1` children that
    /// start none.
    pub levels: usize,
}

impl Policy {
    /// An ordinary chat's: `running` children at once (`glint.agent.maxChildChats`), which
    /// start no chats themselves.
    pub fn of_a_chat(running: usize) -> Self {
        Policy { running, levels: 1 }
    }

    /// A project's main chat's: its children may start one chat each, and those none.
    pub fn of_a_main_chat(running: usize) -> Self {
        Policy { running, levels: 2 }
    }

    /// The policy of a child of a chat with this one: one level fewer, and one chat at a time.
    pub fn of_its_children(self) -> Self {
        Policy {
            running: self.running.min(1),
            levels: self.levels.saturating_sub(1),
        }
    }

    /// Whether the chat gets the tools at all.
    pub fn starts_chats(self) -> bool {
        self.levels > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat that an ordinary chat started starts none of its own, so it gets no tools for it; one
    /// a main chat started may, one level down.
    #[test]
    fn a_child_of_an_ordinary_chat_starts_none() {
        let policy = Policy::of_a_chat(4);
        assert!(policy.starts_chats());
        let child = policy.of_its_children();
        assert!(!child.starts_chats());
        assert!(tools::list(child, &[]).is_empty());
        assert_eq!(tools::instructions(child), "");
        // Never below nothing.
        assert_eq!(child.of_its_children().levels, 0);
        let of_main = Policy::of_a_main_chat(4).of_its_children();
        assert_eq!((of_main.running, of_main.levels), (1, 1));
        assert!(!of_main.of_its_children().starts_chats());
    }
}
