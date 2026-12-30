//! The chat's goal over its field: one line with the goal, how it goes and what ends it, the same
//! for Claude Code and Codex. It is there only while a goal is.
//!
//! - **Clear** acts at once and asks nothing: the goal's words are in the notice it leaves. The
//!   running turn goes on; Claude Code takes the clearing after it, and until then **Undo**
//!   takes it back.
//! - **A click on the goal** opens it in full under the line, in this window alone. Esc folds it
//!   before it stops a turn, as it closes the side questions, with a command of its own.
//! - **In a narrow panel** how it goes gives way first, then the word "Goal" ([`fit_parts`]).
//!   What is not in the line is in its tooltip.

use std::time::{Duration, Instant, SystemTime};

use glint_agent::goal::{Goal, GoalState};
use glint_agent::thread::short_tokens;
use glint_agent::{Agent, GoalClearing};
use glint_kit::button::Button;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr, trn};
use glint_ui::{IconName, icon, text_width};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px, rems,
};

use super::AgentView;

/// In the chat's key context while the goal is open in full: Escape there is Fold Goal
/// (`goalTextVisible` in `keymap.json`).
pub const KEY_CONTEXT: &str = "goalTextVisible";

/// The commands of the goal that ⇧⌘P lists where the chat in front has a use for them
/// ([`AgentView::offers_goal_command`]).
pub const COMMANDS: [&str; 4] = [
    "glint.agent.clearGoal",
    "glint.agent.keepGoal",
    "glint.agent.resumeGoal",
    "glint.agent.toggleGoal",
];

/// How much of the window's height the goal gets at most, opened.
const HEIGHT_SHARE: f32 = 0.4;

/// The line's space at its sides, and between its parts.
const PAD: Pixels = px(10.);
const GAP: Pixels = px(6.);
const ICON: Pixels = px(12.);
/// The kit's `xsmall` ghost button around its label: borders and padding.
const BUTTON_CHROME: Pixels = px(10.);
/// The goal's words keep at least this much of the line, or something else gives way.
const LEAST_GOAL: Pixels = px(72.);

/// How much of a goal its tooltip shows.
const TIP_CHARS: usize = 200;

/// What the chat keeps for drawing the line.
#[derive(Default)]
pub(super) struct ChatGoal {
    /// Draws the line again when its minutes change.
    wake: Option<Task<()>>,
}

/// The line in one window.
#[derive(Default)]
pub(super) struct Panel {
    /// The goal is open in full.
    open: bool,
    scroll: ScrollHandle,
}

/// How the goal goes, as the line says it in place of the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    /// The agent works on it, for so long since it was set.
    Works(Duration),
    /// Nothing runs: the person's next message sets it going.
    NextMessage,
    /// A permission or a question.
    WaitsForPerson,
    Paused,
    Blocked,
    Limit,
    Budget,
    /// Cleared, once Claude Code's turn is over.
    ClearsAfterTurn,
}

impl Goes {
    fn text(self, locale: Locale) -> String {
        match self {
            Self::Works(since) => since_text(since, locale),
            Self::NextMessage => tr!(locale, "Goes on with your next message").to_string(),
            Self::WaitsForPerson => tr!(locale, "Waiting for you").to_string(),
            Self::Paused => tr!(locale, "Paused", in "goal").to_string(),
            Self::Blocked => tr!(locale, "Blocked", in "goal").to_string(),
            Self::Limit => tr!(locale, "Limit reached").to_string(),
            Self::Budget => tr!(locale, "Budget used up").to_string(),
            Self::ClearsAfterTurn => tr!(locale, "Clears when this turn ends").to_string(),
        }
    }
}

/// "12 min", "2h 5m": whole minutes, at least one.
fn since_text(since: Duration, locale: Locale) -> String {
    let minutes = (since.as_secs() / 60).max(1);
    match (minutes / 60, minutes % 60) {
        (0, m) => trn!(locale, m, "{n} min", "{n} min"),
        (h, 0) => tr!(locale, "{h}h", h = h),
        (h, m) => tr!(locale, "{h}h {m}m", h = h, m = m),
    }
}

/// How often the agent looked whether the goal is reached: "3 turns".
pub(super) fn turns_text(turns: u32, locale: Locale) -> String {
    trn!(locale, turns, "{n} turn", "{n} turns")
}

/// The line as a window shows it (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalText {
    /// The goal's first line.
    pub goal: String,
    /// The word "Goal" is there.
    pub word: bool,
    /// How the goal goes, where there is room to say it.
    pub goes: Option<String>,
    /// What its tooltip says, a line each.
    pub tip: Vec<String>,
    /// The whole goal, while it is open.
    pub opened: Option<String>,
}

/// Which of the line's parts there is `room` for, besides the goal's words and the buttons,
/// which are `buttons` wide with their gaps: the word "Goal", and how the goal goes.
fn fit_parts(room: Pixels, word: Pixels, goes: Pixels, buttons: Pixels) -> (bool, bool) {
    let least = ICON + GAP + LEAST_GOAL + buttons;
    if least + word + GAP + goes + GAP <= room {
        (true, true)
    } else {
        (least + word + GAP <= room, false)
    }
}

/// The goal's words in its tooltip: 200 characters, then "…".
fn short(text: &str) -> String {
    match text.char_indices().nth(TIP_CHARS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

impl AgentView {
    /// Whether the chat can have a goal: Claude Code's and Codex's do. A terminal chat's program
    /// keeps its own.
    pub fn takes_goals(&self) -> bool {
        !self.is_terminal() && matches!(self.session.agent(), Agent::Claude | Agent::Codex)
    }

    /// Whether the goal's command `id`, one of [`COMMANDS`], has something to do or to say now:
    /// Clear says that there is no goal, the others need what they act on.
    pub fn offers_goal_command(&self, id: &str) -> bool {
        let goal = self.session.open_goal();
        self.takes_goals()
            && match id {
                "glint.agent.clearGoal" => true,
                "glint.agent.keepGoal" => {
                    self.session.goal_clearing() == Some(GoalClearing::AfterTurn)
                }
                "glint.agent.resumeGoal" => goal.is_some_and(|g| g.state == GoalState::Paused),
                "glint.agent.toggleGoal" => goal.is_some(),
                _ => false,
            }
    }

    /// Runs the goal's command `id` from ⇧⌘P.
    pub fn run_goal_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.offers_goal_command(id) {
            return;
        }
        match id {
            "glint.agent.clearGoal" => self.clear_goal(cx),
            "glint.agent.keepGoal" => self.keep_goal(cx),
            "glint.agent.resumeGoal" => self.resume_goal(cx),
            _ => self.toggle_goal(window, cx),
        }
    }

    /// Clear (`glint.agent.clearGoal`): the goal goes, at once or after Claude Code's running
    /// turn, which goes on. Without a goal the chat says so.
    pub fn clear_goal(&mut self, cx: &mut Context<Self>) {
        if !self.takes_goals() {
            return;
        }
        let had = self.session.open_goal().is_some();
        self.session.clear_goal(Instant::now());
        self.sync(cx);
        // The answer to a command from the palette is at the end of the conversation.
        if !had {
            self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        }
        cx.notify();
    }

    /// Shows a goal, and that it is being cleared, with no agent behind it (screenshots).
    pub fn stand_in_goal(&mut self, goal: Goal, cleared: bool, cx: &mut Context<Self>) {
        self.session.stand_in_goal(goal, cleared);
        cx.notify();
    }

    /// Undo (`glint.agent.keepGoal`): the goal whose clearing waits for the turn's end stays.
    pub fn keep_goal(&mut self, cx: &mut Context<Self>) {
        self.session.keep_goal();
        cx.notify();
    }

    /// Resume (`glint.agent.resumeGoal`): Codex goes on with a paused goal.
    pub fn resume_goal(&mut self, cx: &mut Context<Self>) {
        self.session.resume_goal(Instant::now());
        self.sync(cx);
        cx.notify();
    }

    /// Opens the goal in full under the line, or folds it (`glint.agent.toggleGoal`).
    pub fn toggle_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.surface_of(window, cx);
        let panel = &mut self.surfaces[at].goal;
        panel.open = !panel.open;
        cx.notify();
    }

    /// Esc (`glint.agent.foldGoal`): folds the goal opened in full. `false`: it is not open.
    pub fn fold_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let at = self.surface_of(window, cx);
        let was_open = std::mem::take(&mut self.surfaces[at].goal.open);
        if was_open {
            cx.notify();
        }
        was_open && self.session.open_goal().is_some()
    }

    /// Whether the goal is open in full in the window being drawn.
    pub(super) fn goal_is_open(&self) -> bool {
        self.surface().goal.open && self.session.open_goal().is_some()
    }

    /// Once the goal is over, the next one starts folded.
    pub(super) fn sync_goal(&mut self) {
        if self.session.open_goal().is_none() {
            self.goal_replaced();
        }
    }

    /// Another goal may be in this one's place: it starts folded.
    pub(super) fn goal_replaced(&mut self) {
        for surface in &mut self.surfaces {
            surface.goal = Panel::default();
        }
    }

    /// How the goal goes.
    fn goal_goes(&self, goal: &Goal) -> Goes {
        let thread = self.session.thread();
        if self.session.goal_clearing() == Some(GoalClearing::AfterTurn) {
            return Goes::ClearsAfterTurn;
        }
        if !thread.pending_permissions().is_empty() || !thread.pending_mcp_questions().is_empty() {
            return Goes::WaitsForPerson;
        }
        match goal.state {
            GoalState::Paused => Goes::Paused,
            GoalState::Blocked => Goes::Blocked,
            GoalState::UsageLimited => Goes::Limit,
            GoalState::BudgetLimited => Goes::Budget,
            GoalState::Active | GoalState::Reached if self.is_working() => {
                let since = SystemTime::now().duration_since(goal.since);
                Goes::Works(since.unwrap_or_default())
            }
            GoalState::Active | GoalState::Reached => Goes::NextMessage,
        }
    }

    /// The line's buttons in this state, by their labels.
    fn goal_buttons(goes: Goes, locale: Locale) -> Vec<(GoalButton, &'static str)> {
        match goes {
            Goes::ClearsAfterTurn => vec![(GoalButton::Undo, tr!(locale, "Undo"))],
            Goes::Paused => vec![
                (GoalButton::Resume, tr!(locale, "Resume")),
                (GoalButton::Clear, tr!(locale, "Clear", in "goal")),
            ],
            _ => vec![(GoalButton::Clear, tr!(locale, "Clear", in "goal"))],
        }
    }

    /// What the tooltip says: the goal, what the line has no room for, the turns or the tokens
    /// it took, and why it was not reached the last time.
    fn goal_tip(goal: &Goal, hidden: Option<&str>, locale: Locale) -> Vec<String> {
        let mut lines = vec![short(goal.text.trim())];
        lines.extend(hidden.map(str::to_string));
        if let Some(turns) = goal.turns {
            lines.push(turns_text(turns, locale));
        } else if goal.tokens > 0 {
            lines.push(tr!(
                locale,
                "{tokens} tokens",
                tokens = short_tokens(goal.tokens)
            ));
        }
        if let Some(reason) = &goal.reason {
            lines.push(tr!(locale, "Last check: {reason}", reason = short(reason)));
        }
        lines
    }

    /// The parts of the line, laid out for the room it had when it was last drawn in the
    /// surface `at`.
    fn goal_parts(&self, at: usize, window: &Window, cx: &App) -> Option<(GoalText, Goes)> {
        let goal = self.session.open_goal()?;
        let surface = self.surfaces.get(at)?;
        let locale = glint_ui::locale(cx);
        let size = glint_theme::theme(cx).font.ui_size_sm;
        let goes = self.goal_goes(goal);
        let goes_text = goes.text(locale);
        let label = rems(0.75).to_pixels(window.rem_size());
        let buttons: Pixels = Self::goal_buttons(goes, locale)
            .iter()
            .map(|(_, text)| GAP + BUTTON_CHROME + text_width(text, label, window))
            .sum();
        let room = surface.row_widths.borrow().get("goal").copied();
        let (word, says) = fit_parts(
            room.unwrap_or(Pixels::MAX) - PAD * 2.,
            text_width(tr!(locale, "Goal"), size, window),
            text_width(&goes_text, size, window),
            buttons,
        );
        let hidden = (!says).then_some(goes_text.as_str());
        let text = GoalText {
            goal: goal.text.trim().lines().next().unwrap_or_default().into(),
            word,
            tip: Self::goal_tip(goal, hidden, locale),
            goes: says.then_some(goes_text),
            opened: surface.goal.open.then(|| goal.text.trim().to_string()),
        };
        Some((text, goes))
    }

    /// The line over the field as it is in `window`; `None`: the chat has no goal, or was not
    /// drawn there.
    pub fn goal_line(&self, window: &Window, cx: &App) -> Option<GoalText> {
        let own = window.window_handle();
        let at = self.surfaces.iter().position(|s| s.window == own)?;
        self.goal_parts(at, window, cx).map(|(text, _)| text)
    }

    /// Draws the line again once its minutes change.
    fn wake_at_minute(&mut self, goes: Goes, cx: &mut Context<Self>) {
        let Goes::Works(since) = goes else {
            self.goal.wake = None;
            return;
        };
        if self.goal.wake.is_some() {
            return;
        }
        let left = Duration::from_secs(60 - since.as_secs() % 60);
        let timer = cx.background_executor().timer(left);
        self.goal.wake = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            timer.await;
            // The chat may be gone by then.
            this.update(cx, |this, cx| {
                this.goal.wake = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The line at the top of the field's frame, and the goal in full under it.
    pub(super) fn render_goal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some((text, goes)) = self.goal_parts(self.drawing, window, cx) else {
            self.goal.wake = None;
            return None;
        };
        self.wake_at_minute(goes, cx);
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let going = self.session.goal_clearing() == Some(GoalClearing::Now);
        let buttons = Self::goal_buttons(goes, locale);
        let widths = self.surface().row_widths.clone();
        let view = cx.entity_id();
        let measure = gpui_kit::canvas(
            move |bounds, window, cx| {
                let width = bounds.size.width;
                if widths.borrow_mut().insert("goal", width) != Some(width) {
                    cx.notify(view);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let tip = text.tip;
        // The kit's button around the words, as a compaction's line has: its own padding is
        // taken back, so that the icon stands over the text of the lines under it.
        let words = div()
            .id("agent-goal-words")
            .debug_selector(|| "agent-goal-words".into())
            .flex_1()
            .min_w_0()
            .tip(move |_, _| {
                let lines = tip.clone();
                glint_ui::tooltip_element(move |_, _| {
                    let lines = lines.clone().into_iter();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(lines.map(|line| div().child(SharedString::from(line))))
                })
            })
            .child(
                Button::new("agent-goal-open")
                    .ghost()
                    .xsmall()
                    .w_full()
                    .px_0()
                    .justify_start()
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_goal(window, cx)))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(GAP)
                            .text_size(t.font.ui_size_sm)
                            .child(icon(IconName::Target, ICON, t.text.muted))
                            .when(text.word, |row| {
                                row.child(
                                    div()
                                        .debug_selector(|| "agent-goal-word".into())
                                        .flex_none()
                                        .text_color(t.text.muted)
                                        .child(tr!(locale, "Goal")),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.text.primary)
                                    .child(SharedString::from(text.goal)),
                            ),
                    ),
            );
        let line = div()
            .debug_selector(|| "agent-goal".into())
            .relative()
            .flex()
            .items_center()
            .gap(GAP)
            .px(PAD)
            .pt(px(6.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(measure)
            .child(words)
            .children(text.goes.map(|goes| {
                div()
                    .debug_selector(|| "agent-goal-goes".into())
                    .flex_none()
                    .whitespace_nowrap()
                    .child(SharedString::from(goes))
            }))
            .children(buttons.into_iter().map(|(button, label)| {
                let name = button.name();
                div().debug_selector(move || name.into()).flex_none().child(
                    Button::new(name)
                        .ghost()
                        .xsmall()
                        .label(label)
                        .disabled(going)
                        .on_click(cx.listener(move |this, _, _, cx| match button {
                            GoalButton::Clear => this.clear_goal(cx),
                            GoalButton::Undo => this.keep_goal(cx),
                            GoalButton::Resume => this.resume_goal(cx),
                        })),
                )
            }));
        let opened = text.opened.map(|goal| {
            div()
                .id("agent-goal-text")
                .debug_selector(|| "agent-goal-text".into())
                .w_full()
                .max_h(window.viewport_size().height * HEIGHT_SHARE)
                .overflow_y_scroll()
                .track_scroll(&self.surface().goal.scroll)
                .px(PAD)
                .pt(px(4.))
                .pb(px(6.))
                // Without it the goal reads as the draft in the field under it.
                .border_b_1()
                .border_color(t.border.subtle)
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.primary)
                .child(SharedString::from(goal))
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(line)
                .children(opened)
                .into_any_element(),
        )
    }
}

/// A button of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GoalButton {
    Clear,
    Undo,
    Resume,
}

impl GoalButton {
    fn name(self) -> &'static str {
        match self {
            Self::Clear => "agent-goal-clear",
            Self::Undo => "agent-goal-undo",
            Self::Resume => "agent-goal-resume",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_gives_way_then_the_word() {
        let parts = |room| fit_parts(px(room), px(24.), px(40.), px(50.));
        // 12 + 6 + 72 + 50, then 24 + 6, then 40 + 6.
        assert_eq!(parts(216.), (true, true));
        assert_eq!(parts(215.), (true, false));
        assert_eq!(parts(170.), (true, false));
        assert_eq!(parts(169.), (false, false));
    }

    #[test]
    fn a_long_goal_is_cut_in_its_tooltip() {
        assert_eq!(short(&"й".repeat(200)), "й".repeat(200));
        assert_eq!(short(&"й".repeat(201)), format!("{}…", "й".repeat(200)));
    }

    #[test]
    fn time_since_it_was_set() {
        let text = |seconds| since_text(Duration::from_secs(seconds), Locale::En);
        assert_eq!(text(5), "1 min");
        assert_eq!(text(12 * 60 + 59), "12 min");
        assert_eq!(text(2 * 3600), "2h");
        assert_eq!(text(2 * 3600 + 5 * 60), "2h 5m");
    }
}
