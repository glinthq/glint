//! The person's messages sent while a turn runs: each waits in its chat's queue and goes as a turn
//! of its own when the one before ends, or is steered into the running turn, where the agent can
//! take it. One queue per chat, the same for every agent; it lives as long as the chat's
//! [`Session`](crate::Session) and is never kept on disk.

use serde::{Deserialize, Serialize};

use crate::attachment::Attachment;
use crate::thread::EntryId;

/// What Enter does with a message while a turn runs (`glint.agent.followUp`); the other
/// key (`glint.agent.sendOther`) does the other one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FollowUp {
    /// The message waits for the turn to end and starts a turn of its own.
    #[default]
    Queue,
    /// The message goes into the running turn at once.
    Steer,
}

impl FollowUp {
    /// The other way (what ⌘Enter does when Enter does this).
    pub fn other(self) -> Self {
        match self {
            Self::Queue => Self::Steer,
            Self::Steer => Self::Queue,
        }
    }
}

/// A message waiting in a chat's queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    /// Its number in this chat, which no other message of the chat has had.
    pub id: u64,
    /// What the person wrote.
    pub text: String,
    /// What goes with it.
    pub attachments: Vec<Attachment>,
}

/// What became of a message sent while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    /// It waits in the queue, under this number.
    Queued(u64),
    /// It went into the running turn and is this entry of the thread.
    Steered(EntryId),
    /// It is a command the agent takes while a turn runs, and ran.
    Ran,
}

/// A chat's queue: the messages in the order they were sent, and the one the person asked
/// to send now, which goes as soon as the turn it stopped has ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Queue {
    waiting: Vec<Queued>,
    now: Option<Queued>,
    /// The one of `waiting` that goes as soon as nothing runs, whatever the last turn came to.
    unheld: Option<u64>,
    next_id: u64,
}

impl Queue {
    /// Puts a message at the end; returns its number.
    pub(crate) fn push(&mut self, text: &str, attachments: &[Attachment]) -> u64 {
        let id = self.next_id();
        self.waiting.push(Queued {
            id,
            text: text.to_string(),
            attachments: attachments.to_vec(),
        });
        id
    }

    /// Puts a message at the front: the next to go.
    pub(crate) fn push_front(&mut self, text: &str, attachments: &[Attachment]) -> u64 {
        let id = self.next_id();
        self.waiting.insert(
            0,
            Queued {
                id,
                text: text.to_string(),
                attachments: attachments.to_vec(),
            },
        );
        id
    }

    /// Adds a message that goes as soon as nothing runs, whatever the last turn came to, and
    /// waits among the others until then. One added so before it goes first, and this one then
    /// follows as any queued message.
    pub(crate) fn push_unheld(&mut self, text: &str, attachments: &[Attachment]) -> u64 {
        let id = self.push(text, attachments);
        self.unheld.get_or_insert(id);
        id
    }

    /// The message `id` goes as soon as nothing runs, whatever the last turn came to.
    pub(crate) fn unhold(&mut self, id: u64) {
        self.unheld = Some(id);
    }

    /// Every message waits for a turn that ends well again. Returns whether one did not.
    pub(crate) fn hold(&mut self) -> bool {
        self.unheld.take().is_some()
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The messages waiting, oldest first (the one to send now is not among them).
    pub(crate) fn waiting(&self) -> &[Queued] {
        &self.waiting
    }

    /// Whether anything waits to go.
    pub(crate) fn waits(&self) -> bool {
        !self.waiting.is_empty() || self.now.is_some()
    }

    /// Takes the message `id` out of the queue.
    pub(crate) fn take(&mut self, id: u64) -> Option<Queued> {
        let index = self.waiting.iter().position(|queued| queued.id == id)?;
        self.unheld = self.unheld.filter(|unheld| *unheld != id);
        Some(self.waiting.remove(index))
    }

    /// Marks the message `id` to go as soon as nothing runs, before the others. A message
    /// marked before it and not gone yet goes back to the front of the queue.
    pub(crate) fn send_now(&mut self, id: u64) -> bool {
        let Some(message) = self.take(id) else {
            return false;
        };
        if let Some(before) = self.now.replace(message) {
            self.waiting.insert(0, before);
        }
        true
    }

    /// The next message to go: the one to send now, else, when `go_on`, the oldest.
    pub(crate) fn next(&mut self, go_on: bool) -> Option<Queued> {
        if let Some(now) = self.now.take() {
            return Some(now);
        }
        if let Some(unheld) = self.unheld.and_then(|id| self.take(id)) {
            return Some(unheld);
        }
        (go_on && !self.waiting.is_empty()).then(|| self.waiting.remove(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_keeps_its_order_and_numbers() {
        let mut queue = Queue::default();
        let a = queue.push("a", &[]);
        let b = queue.push("b", &[]);
        let c = queue.push("c", &[]);
        assert!(a < b && b < c, "numbers grow");
        assert_eq!(queue.take(b).map(|q| q.text), Some("b".into()));
        assert_eq!(queue.take(b), None, "taken once");
        assert_eq!(queue.next(false), None, "held");
        assert!(queue.send_now(c));
        assert_eq!(queue.next(false).map(|q| q.text), Some("c".into()));
        assert_eq!(queue.next(true).map(|q| q.text), Some("a".into()));
        assert_eq!(queue.next(true), None);
        let d = queue.push("d", &[]);
        assert!(d > c, "a number is never given twice");
        // Sent now one after the other: the later first, and the earlier right behind it.
        let e = queue.push("e", &[]);
        queue.push("f", &[]);
        queue.send_now(d);
        queue.send_now(e);
        let order = std::iter::from_fn(|| queue.next(true)).map(|q| q.text);
        assert_eq!(order.collect::<Vec<_>>(), ["e", "d", "f"]);
    }

    #[test]
    fn an_unheld_message_goes_first_until_it_is_held() {
        let mut queue = Queue::default();
        queue.push("a", &[]);
        queue.push_unheld("b", &[]);
        queue.push_unheld("c", &[]);
        assert_eq!(queue.waiting().len(), 3, "all of them are shown");
        assert_eq!(queue.next(false).map(|q| q.text), Some("b".into()));
        assert_eq!(queue.next(false), None, "held");
        assert_eq!(queue.next(true).map(|q| q.text), Some("a".into()));
        assert_eq!(queue.next(true).map(|q| q.text), Some("c".into()));
        let d = queue.push_unheld("d", &[]);
        assert!(queue.hold());
        assert_eq!(queue.next(false), None, "held");
        assert_eq!(queue.take(d).map(|q| q.text), Some("d".into()));
        // One taken out goes nowhere, and holds up nobody.
        let e = queue.push_unheld("e", &[]);
        queue.take(e);
        assert!(!queue.hold());
        assert_eq!(queue.next(false), None);
    }
}
