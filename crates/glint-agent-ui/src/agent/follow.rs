//! Following the agent through its files.
//!
//! - **The switch** is a crosshair under the field, after the model menu, and the command
//!   `glint.agent.toggleFollow`. Each chat has its own; it is kept with the chat's state
//!   and a new chat starts with `glint.agent.followByDefault`.
//! - **While it is on**, each new step about a file asks the window to open that file
//!   ([`super::AgentEvent::Follow`]): a read when it starts, an edit or a write when its
//!   change arrives, at the first line it is about. Steps from before the switch was turned
//!   on open nothing.
//! - **A burst** of steps less than [`QUIET`] apart opens only the last one, so reads in a
//!   row do not flash tabs.
//! - **The person's own move** in the window (typing in an editor, moving its caret, picking
//!   another tab) turns it off: the window says so ([`AgentView::stop_following`]). The end
//!   of a turn does not: the next turn is followed too.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use glint_agent::tools::{self as agent_tools, ToolKind, ToolView};
use glint_agent::{Entry, EntryKind, ToolStatus};
use glint_ui::IconName;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Task, div,
};

use super::{AgentEvent, AgentView};

/// Steps closer together than this open only the last of them.
pub const QUIET: Duration = Duration::from_millis(300);

/// The crosshair's tooltip in `locale`, while the chat follows its agent (`on`) or not.
pub fn tooltip(on: bool, locale: glint_l10n::Locale) -> &'static str {
    if on {
        glint_l10n::tr!(
            locale,
            "Following the agent: Glint opens each file it reads or edits. Click to stop."
        )
    } else {
        glint_l10n::tr!(locale, "Follow the agent")
    }
}

/// A file a step is about, as the window opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowTarget {
    /// The file, absolute.
    pub path: PathBuf,
    /// The first line the step is about (1-based), when it says.
    pub line: Option<u32>,
}

/// A chat's following: whether it is on, which steps it has seen, and the step that waits
/// for the burst to end.
#[derive(Default)]
pub(super) struct Follow {
    on: bool,
    /// The steps (by their tool call's id) that opened their file already, or that were
    /// there before the switch was turned on.
    seen: HashSet<String>,
    /// The newest step's file, opened once no step comes for [`QUIET`].
    pending: Option<FollowTarget>,
    /// The wait for that; dropped (and so cancelled) by a newer step.
    timer: Option<Task<()>>,
}

impl AgentView {
    /// Whether this chat follows its agent through its files.
    pub fn is_following(&self) -> bool {
        self.follow.on
    }

    /// Turns following on or off. On, the steps the chat has already are taken as seen:
    /// only new ones open their files.
    pub fn set_following(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.follow.on == on {
            return;
        }
        self.follow.on = on;
        self.follow_thread_replaced();
        cx.emit(AgentEvent::FollowChanged { on });
        cx.notify();
    }

    /// The chat's conversation was replaced (a past chat read back, a new chat, a fork):
    /// its steps are seen, and a file waiting to open no longer does.
    pub(super) fn follow_thread_replaced(&mut self) {
        self.follow.pending = None;
        self.follow.timer = None;
        let mut seen = HashSet::new();
        if self.follow.on {
            visit_steps(self.session.thread().entries(), &mut |id, _| {
                seen.insert(id.to_string());
            });
        }
        self.follow.seen = seen;
    }

    /// `glint.agent.toggleFollow`, and a click on the crosshair.
    pub fn toggle_following(&mut self, cx: &mut Context<Self>) {
        self.set_following(!self.follow.on, cx);
    }

    /// The person moved in the window (typed in an editor, moved its caret, picked another
    /// tab): following stops. Whether it was on.
    pub fn stop_following(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.follow.on;
        self.set_following(false, cx);
        was
    }

    /// The step waiting for its burst to end (tests).
    pub fn follow_pending(&self) -> Option<&FollowTarget> {
        self.follow.pending.as_ref()
    }

    /// Looks for new steps about a file, after the thread changed. The newest waits for
    /// [`QUIET`] before its file opens; a newer one takes its place.
    pub(super) fn follow_steps(&mut self, cx: &mut Context<Self>) {
        // A file another machine's agent works on is not the one that opens here.
        if !self.follow.on || self.runs_elsewhere() {
            return;
        }
        let root = self.trace_root().map(std::path::Path::to_path_buf);
        let mut newest = None;
        let seen = &mut self.follow.seen;
        visit_steps(self.session.thread().entries(), &mut |id, call| {
            if seen.contains(id) {
                return;
            }
            if let Some(target) = target_of(call, root.as_deref()) {
                seen.insert(id.to_string());
                newest = Some(target);
            }
        });
        let Some(target) = newest else { return };
        self.follow.pending = Some(target);
        let executor = cx.background_executor().clone();
        self.follow.timer = Some(cx.spawn(async move |this, cx| {
            executor.timer(QUIET).await;
            this.update(cx, |this, cx| this.follow_quiet(cx)).ok();
        }));
    }

    /// No step came for [`QUIET`]: the window opens the newest one's file.
    fn follow_quiet(&mut self, cx: &mut Context<Self>) {
        self.follow.timer = None;
        if let Some(target) = self.follow.pending.take()
            && self.follow.on
        {
            cx.emit(AgentEvent::Follow(target));
        }
    }

    /// The crosshair under the field: faint while off, the accent while on.
    pub(super) fn render_follow_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.follow.on;
        let tooltip = tooltip(on, glint_ui::locale(cx));
        div()
            .debug_selector(move || {
                if on {
                    "agent-follow-on".into()
                } else {
                    "agent-follow-off".into()
                }
            })
            .flex_none()
            .child(
                // Off in the faint color, on in the accent's: the same switch as Smart mode.
                glint_ui::IconButton::new("agent-follow", IconName::Crosshair)
                    .toggled(false)
                    .faint_when_off()
                    .accent(on)
                    .icon_selector("agent-follow-icon")
                    .tooltip(tooltip)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_following(cx))),
            )
            .into_any_element()
    }
}

/// Every tool call of `entries`, a subagent's included, with its id.
fn visit_steps<'a>(
    entries: &'a [Entry],
    each: &mut impl FnMut(&'a str, &'a glint_agent::ToolCall),
) {
    for entry in entries {
        if let EntryKind::Tool(call) = &entry.kind {
            each(&call.tool_use_id, call);
            visit_steps(&call.children, each);
        }
    }
}

/// The file a step opens, once it is time: a read once it runs, an edit or a write once its
/// change arrived. Other steps, and ones that failed or are still being written, open none.
fn target_of(call: &glint_agent::ToolCall, root: Option<&std::path::Path>) -> Option<FollowTarget> {
    // A read of part of a file starts at its offset (1-based, as Claude Code's).
    let offset = call
        .input
        .get("offset")
        .and_then(serde_json::Value::as_u64)
        .and_then(|offset| u32::try_from(offset).ok());
    target_of_view(agent_tools::describe(call, root), call.status, offset)
}

/// [`target_of`] for a step as the chat describes it.
fn target_of_view(view: ToolView, status: ToolStatus, offset: Option<u32>) -> Option<FollowTarget> {
    let path = PathBuf::from(view.path?);
    let line = match view.kind {
        ToolKind::Read if matches!(status, ToolStatus::Running | ToolStatus::Done) => {
            offset.filter(|offset| *offset > 0)
        }
        ToolKind::Edit | ToolKind::Write if status == ToolStatus::Done => {
            view.lines.map(|(first, _)| first)
        }
        _ => return None,
    };
    Some(FollowTarget { path, line })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_agent::tools::ToolBody;

    fn view(kind: ToolKind, path: Option<&str>, lines: Option<(u32, u32)>) -> ToolView {
        ToolView {
            kind,
            title: String::new(),
            detail: None,
            path: path.map(str::to_string),
            lines,
            body: ToolBody::None,
        }
    }

    #[test]
    fn a_read_opens_when_it_runs_an_edit_when_it_is_done() {
        let read = || view(ToolKind::Read, Some("/p/a.rs"), None);
        assert_eq!(
            target_of_view(read(), ToolStatus::Preparing, Some(40)),
            None
        );
        assert_eq!(
            target_of_view(read(), ToolStatus::Running, Some(40)),
            Some(FollowTarget {
                path: PathBuf::from("/p/a.rs"),
                line: Some(40)
            })
        );
        let edit = || view(ToolKind::Edit, Some("/p/b.rs"), Some((12, 14)));
        assert_eq!(target_of_view(edit(), ToolStatus::Running, None), None);
        assert_eq!(target_of_view(edit(), ToolStatus::Failed, None), None);
        assert_eq!(
            target_of_view(edit(), ToolStatus::Done, None),
            Some(FollowTarget {
                path: PathBuf::from("/p/b.rs"),
                line: Some(12)
            })
        );
        // A search names a folder, not a file: it opens nothing.
        let search = view(ToolKind::Search, Some("/p"), None);
        assert_eq!(target_of_view(search, ToolStatus::Done, None), None);
        // Nor does a step about no file.
        assert_eq!(
            target_of_view(view(ToolKind::Read, None, None), ToolStatus::Done, None),
            None
        );
    }

    /// `glint.agent.toggleFollow` turns following on and off in the chat in front, and so does a
    /// click on the crosshair under its field, which shows the state.
    #[gpui_kit::test]
    fn follow_button_and_command(cx: &mut gpui_kit::TestAppContext) {
        use glint_tools::test_support::views;
        use gpui_kit::AppContext as _;
        use gpui_kit::test::TestWindowExt as _;
        // The view looks for the agents' programs on a thread of its own, which wakes its tasks.
        cx.executor().allow_parking();
        let (window, chat) = views::open(cx, |window, cx| {
            AgentView::new(None, "/nonexistent/claude", window, cx)
        });
        cx.update(crate::init);
        let shown = |cx: &mut gpui_kit::TestAppContext| {
            views::frame(cx, window);
            let mut drawn = gpui_kit::VisualTestContext::from_window(window, cx);
            let on = drawn.debug_bounds("agent-follow-on").is_some();
            assert_eq!(on, drawn.debug_bounds("agent-follow-off").is_none());
            assert_eq!(on, cx.update(|cx| chat.read(cx).is_following()));
            on
        };
        assert!(!shown(cx), "off at first");

        let commands = super::super::command_actions();
        let mut commands = commands.into_iter();
        let command = commands.find(|(id, _)| *id == "glint.agent.toggleFollow");
        let (_, toggle) = command.expect("the command");
        cx.update_window(window, |_, window, cx| window.dispatch_action(toggle, cx))
            .expect("the window");
        assert!(shown(cx), "the command turns it on");
        cx.update_window(window, |_, window, cx| window.click("agent-follow", cx))
            .expect("the window");
        assert!(!shown(cx), "a click on the crosshair turns it off");

        let says = |on| tooltip(on, glint_l10n::Locale::En);
        assert!(says(true).starts_with("Following the agent"));
        assert_eq!(says(false), "Follow the agent");
    }
}
