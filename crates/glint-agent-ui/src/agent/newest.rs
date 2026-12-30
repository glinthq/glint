//! The answer to the newest of several askings of one question, answered off the UI
//! thread: `claude auth status`, asked as a chat opens and again after a sign-in.
//!
//! Answers come in whatever order their programs end. On a busy machine the first
//! asking can answer last, and an answer from before a sign-in would undo it. Only the
//! newest asking's answer counts; an older one that comes later is dropped.

use std::sync::{Arc, Mutex, PoisonError};

/// One question, asked again and again.
pub(crate) struct Newest<T> {
    slot: Arc<Mutex<Option<(u64, T)>>>,
    asked: u64,
}

/// Where one asking's answer goes (to another thread).
pub(crate) struct Answer<T> {
    slot: Arc<Mutex<Option<(u64, T)>>>,
    asking: u64,
}

impl<T> Default for Newest<T> {
    fn default() -> Self {
        Self {
            slot: Arc::default(),
            asked: 0,
        }
    }
}

impl<T> Newest<T> {
    /// Asks again: from now on only this asking's answer counts.
    pub(crate) fn ask(&mut self) -> Answer<T> {
        self.asked += 1;
        Answer {
            slot: self.slot.clone(),
            asking: self.asked,
        }
    }

    /// The newest asking's answer, once it has come (each answer is taken once).
    pub(crate) fn take(&mut self) -> Option<T> {
        let (asking, value) = self
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        (asking == self.asked).then_some(value)
    }
}

impl<T> Answer<T> {
    /// Gives the answer, unless a newer asking's is already waiting to be taken.
    pub(crate) fn give(self, value: T) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        if slot
            .as_ref()
            .is_none_or(|(waiting, _)| *waiting < self.asking)
        {
            *slot = Some((self.asking, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers come in any order. The one to the newest asking is taken, once; an older one never
    /// is, nor does it push a newer one out.
    #[test]
    fn only_the_newest_askings_answer_counts() {
        let mut question = Newest::default();
        let (first, second) = (question.ask(), question.ask());
        second.give("signed in");
        first.give("signed out");
        assert_eq!(
            question.take(),
            Some("signed in"),
            "the older one came last"
        );
        assert_eq!(question.take(), None, "taken already");

        let (first, second) = (question.ask(), question.ask());
        first.give("signed out");
        assert_eq!(question.take(), None, "the newest has not answered");
        second.give("signed in");
        assert_eq!(question.take(), Some("signed in"));

        let (first, second) = (question.ask(), question.ask());
        second.give("signed in");
        assert_eq!(question.take(), Some("signed in"));
        first.give("signed out");
        assert_eq!(question.take(), None, "too late");
    }
}
