//! Notifications: the record behind the title-bar bell and the notification center: what was said,
//! what is unread, and which toasts deserve the room (at most three; fleet-ux-spec §5). The kit
//! draws the toasts and counts their time (`glint_app::notices::Toasts`).

use gpui_kit::SharedString;

/// Severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    /// Neutral information.
    Info,
    /// Something finished well.
    Success,
    /// Degraded but working.
    Warning,
    /// Something failed.
    Error,
}

/// One action button on a notification (runs a command id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationAction {
    /// Button label.
    pub label: SharedString,
    /// Command id to run.
    pub command: SharedString,
    /// What the command acts on (a file path for "Reload" / "Keep Mine").
    pub argument: Option<SharedString>,
}

impl NotificationAction {
    /// Whether a press on it does what a press on `other` does, whatever each is called.
    pub fn does_as(&self, other: &NotificationAction) -> bool {
        self.command == other.command && self.argument == other.argument
    }
}

/// A notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    /// Severity.
    pub level: Level,
    /// Title line.
    pub title: SharedString,
    /// Optional detail.
    pub message: Option<SharedString>,
    /// Optional action (the primary button).
    pub action: Option<NotificationAction>,
    /// Optional second button (a choice such as Reload / Keep Mine).
    pub secondary: Option<NotificationAction>,
    /// Optional third button, after the second (Dismiss of a crash notice). Boxed: few
    /// notifications have one, and events that carry a notification stay small.
    pub tertiary: Option<Box<NotificationAction>>,
    /// Whether its message changes while it stands ([`Self::changing`]).
    pub changes: bool,
}

/// The command of a button that only removes its notification (Dismiss).
pub const DISMISS_COMMAND: &str = "glint.notifications.dismiss";

impl Notification {
    /// A notification with a title.
    pub fn new(level: Level, title: impl Into<SharedString>) -> Self {
        Self {
            level,
            title: title.into(),
            message: None,
            action: None,
            secondary: None,
            tertiary: None,
            changes: false,
        }
    }

    /// Info.
    pub fn info(title: impl Into<SharedString>) -> Self {
        Self::new(Level::Info, title)
    }

    /// Success.
    pub fn success(title: impl Into<SharedString>) -> Self {
        Self::new(Level::Success, title)
    }

    /// Warning.
    pub fn warning(title: impl Into<SharedString>) -> Self {
        Self::new(Level::Warning, title)
    }

    /// Error.
    pub fn error(title: impl Into<SharedString>) -> Self {
        Self::new(Level::Error, title)
    }

    /// Adds a detail line.
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Its message changes while it stands ([`Notifications::replace`]): in its toast that is one
    /// line, however long it is, and the button keeps its place.
    pub fn changing(mut self) -> Self {
        self.changes = true;
        self
    }

    /// Adds an action button.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        command: impl Into<SharedString>,
    ) -> Self {
        self.action = Some(NotificationAction {
            label: label.into(),
            command: command.into(),
            argument: None,
        });
        self
    }

    /// Adds an action button whose command acts on `argument`.
    pub fn action_with(
        mut self,
        label: impl Into<SharedString>,
        command: impl Into<SharedString>,
        argument: impl Into<SharedString>,
    ) -> Self {
        self.action = Some(NotificationAction {
            label: label.into(),
            command: command.into(),
            argument: Some(argument.into()),
        });
        self
    }

    /// Adds a second button.
    pub fn secondary(
        mut self,
        label: impl Into<SharedString>,
        command: impl Into<SharedString>,
    ) -> Self {
        self.secondary = Some(NotificationAction {
            label: label.into(),
            command: command.into(),
            argument: None,
        });
        self
    }

    /// Adds a third button.
    pub fn tertiary(
        mut self,
        label: impl Into<SharedString>,
        command: impl Into<SharedString>,
    ) -> Self {
        self.tertiary = Some(Box::new(NotificationAction {
            label: label.into(),
            command: command.into(),
            argument: None,
        }));
        self
    }

    /// Its buttons, the primary one first.
    pub fn buttons(&self) -> impl Iterator<Item = &NotificationAction> {
        [
            self.action.as_ref(),
            self.secondary.as_ref(),
            self.tertiary.as_deref(),
        ]
        .into_iter()
        .flatten()
    }

    /// Adds a second button whose command acts on `argument`.
    pub fn secondary_with(
        mut self,
        label: impl Into<SharedString>,
        command: impl Into<SharedString>,
        argument: impl Into<SharedString>,
    ) -> Self {
        self.secondary = Some(NotificationAction {
            label: label.into(),
            command: command.into(),
            argument: Some(argument.into()),
        });
        self
    }
}

/// A notification in the center.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Id.
    pub id: u64,
    /// Content.
    pub notification: Notification,
    /// When it arrived (Unix seconds).
    pub created: u64,
    /// Seen in the center.
    pub read: bool,
    /// The person closed its toast. One that only made room for newer toasts, or for the
    /// center, is not closed.
    pub closed: bool,
}

/// A visible toast.
#[derive(Clone, Debug)]
pub struct Toast {
    /// Notification id.
    pub id: u64,
}

/// At most this many toasts are visible: as many as the kit shows.
pub use glint_kit::toast::MAX_TOASTS;
/// The center keeps this many notifications.
pub const MAX_ENTRIES: usize = 100;

/// Notification center + toasts.
#[derive(Clone, Debug, Default)]
pub struct Notifications {
    entries: Vec<Entry>,
    toasts: Vec<Toast>,
    next_id: u64,
}

impl Notifications {
    /// Adds a notification (newest first) and shows it as a toast.
    pub fn push(&mut self, notification: Notification) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.entries.insert(
            0,
            Entry {
                id,
                notification,
                created: crate::persistence::now_secs(),
                read: false,
                closed: false,
            },
        );
        self.entries.truncate(MAX_ENTRIES);
        self.toasts.insert(0, Toast { id });
        // Over the limit, the least important toast goes (the oldest among equals):
        // a burst of info toasts never pushes an error or an actionable one away.
        while self.toasts.len() > MAX_TOASTS {
            let victim = self
                .toasts
                .iter()
                .enumerate()
                .min_by_key(|(ix, toast)| (self.priority(toast.id), std::cmp::Reverse(*ix)))
                .map(|(ix, _)| ix);
            match victim {
                Some(ix) => {
                    self.toasts.remove(ix);
                }
                None => break,
            }
        }
        id
    }

    /// How much a toast deserves to stay on screen.
    fn priority(&self, id: u64) -> u8 {
        let Some(entry) = self.get(id) else { return 0 };
        let n = &entry.notification;
        let level = match n.level {
            Level::Error => 3,
            Level::Warning => 2,
            _ => 0,
        };
        level + u8::from(n.action.is_some())
    }

    /// Entries, newest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A notification by id.
    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Visible toasts, newest first.
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// Unread count (the bell badge).
    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|e| !e.read).count()
    }

    /// Marks everything read (opening the center) and hides the toasts.
    pub fn mark_all_read(&mut self) {
        for entry in &mut self.entries {
            entry.read = true;
        }
        self.toasts.clear();
    }

    /// Shows `notification` in place of notification `id` (a clone's progress), keeping
    /// its toast where it is. Nothing happens when `id` is gone.
    pub fn replace(&mut self, id: u64, notification: Notification) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.notification = notification;
        }
    }

    /// Leaves the notification `id` in the center as what was said, without its buttons.
    pub fn take_buttons(&mut self, id: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            let said = &mut entry.notification;
            said.action = None;
            said.secondary = None;
            said.tertiary = None;
        }
    }

    /// `pressed` is done with: every notification that offers it stays without its buttons.
    pub fn answered(&mut self, pressed: &NotificationAction) {
        let asked: Vec<u64> = self
            .entries
            .iter()
            .filter(|entry| entry.notification.buttons().any(|b| b.does_as(pressed)))
            .map(|entry| entry.id)
            .collect();
        for id in asked {
            self.take_buttons(id);
        }
    }

    /// Removes one notification.
    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
        self.toasts.retain(|t| t.id != id);
    }

    /// Hides a toast (the notification stays in the center).
    pub fn dismiss_toast(&mut self, id: u64) {
        // The kit also says "closed" of a toast that left the screen by itself.
        let shown = self.toasts.iter().any(|t| t.id == id);
        self.toasts.retain(|t| t.id != id);
        if let Some(entry) = self.entries.iter_mut().find(|e| shown && e.id == id) {
            entry.closed = true;
        }
    }

    /// Removes everything.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.toasts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three toasts are in sight at most, the newest ones, but an error and a question outstay
    /// what only informs. The record keeps every entry until it is removed, and says which toast
    /// the person closed. The bell reads them all and hides the toasts.
    #[test]
    fn three_toasts_show_and_the_record_keeps_every_entry() {
        let mut n = Notifications::default();
        let first = n.push(Notification::info("first"));
        let error = n.push(Notification::error("failed"));
        n.push(Notification::info("asks").action("Yes", "x.yes"));
        n.push(Notification::info("second"));
        n.push(Notification::info("third"));
        let toasts = |n: &Notifications| {
            let entries = n.toasts().iter().filter_map(|toast| n.get(toast.id));
            let titles = entries.map(|entry| entry.notification.title.to_string());
            titles.collect::<Vec<_>>()
        };
        assert_eq!(toasts(&n), ["third", "asks", "failed"]);
        assert_eq!((n.entries().len(), n.unread()), (5, 5));

        n.dismiss_toast(error);
        // This one only made room: nobody closed it.
        n.dismiss_toast(first);
        assert_eq!(toasts(&n), ["third", "asks"]);
        let closed = n.entries().iter().filter(|entry| entry.closed);
        assert_eq!(closed.map(|entry| entry.id).collect::<Vec<_>>(), [error]);

        n.mark_all_read();
        assert!(toasts(&n).is_empty());
        assert_eq!((n.entries().len(), n.unread()), (5, 0));
        n.remove(error);
        assert_eq!((n.entries().len(), n.get(error).is_none()), (4, true));
        n.clear();
        assert!(n.entries().is_empty());
    }
}
