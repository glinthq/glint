//! The agent chat (⌘L): a coding agent installed on this machine — Claude Code
//! or OpenAI Codex — behind Glint's own interface, after shadcn's AI elements.
//!
//! - **Agent**: the first button under the field names the agent the chat
//!   talks to and picks another. A blank chat switches; a chat with a
//!   conversation keeps its agent (the conversation is that agent's), so the
//!   other one opens in a tab of its own. Both show the same thread: Codex's
//!   commands, file changes and questions are told in the chat's terms
//!   ([`glint_agent::codex`]).
//! - **Thread** (Chat): the person's messages in bubbles at the right, the
//!   agent's replies as Markdown that streams in; the list follows the reply
//!   while the reader stays at its end.
//! - **Trace**: every step of the agent is one line — an icon and a sentence
//!   that says what happened ("Thought for 5s", "Read src/main.rs", "Edited
//!   lib.rs +4 −2", "Running cargo test" shimmering while it runs, failures in
//!   red). The steps between two messages fold into one line that says what
//!   they did ("Edited caret.rs, ran 3 commands · 5 steps"), or the step in
//!   hand while the agent is in them; a click opens them. A line with detail
//!   opens and closes it on a click: a command as a terminal shows it (in the
//!   shell's colors) with its output, a to-do list, a subagent's own steps, a
//!   change to a file. A change
//!   (Edited, Created) shows opened: a header with the file's icon, name and
//!   the lines it spans, which opens the file there, over the diff in the
//!   file's syntax colors. A line only about a file (Read) opens the file.
//! - **Confirmation**: when the agent needs permission, a card above the field
//!   shows what it wants to do with Allow / Always allow / Deny; its questions
//!   show their options; a plan shows with Approve / Keep planning.
//! - **Prompt input**: Enter sends, Shift+Enter breaks the line; the send
//!   button becomes Stop while a turn runs. Under the field: the agent, how
//!   much it may do without asking (Ask, Auto-edit, Plan, Full access; Codex
//!   has the same four steps as its sandbox and approvals) and the model (the
//!   agent's own list).
//! - **Attachments**: pictures, files and folders go with a message — dropped
//!   on the chat from Finder, pasted into the field (a copied picture or copied
//!   files), or picked with the **+** button (Add Files or Photos ⌘U, Add
//!   Folder, Slash Commands). They show as chips over the field (× removes) and
//!   in the sent message's bubble. Pictures the API reads go as images; the
//!   rest as `@path` references Claude Code resolves.
//! - **Dictation** (macOS; no microphone elsewhere yet): the microphone left of
//!   Send records; macOS recognizes the words ([`Dictation`]) and they come
//!   into the field as they are spoken. A
//!   bar shows the loudness, the time and the language; Enter (or ✓) keeps the
//!   words, Esc (or ×) puts the field back.
//! - **Sign in**: when the CLI is signed out or its session has expired, a card
//!   offers Sign In: Glint runs `claude auth login`, the browser opens the
//!   sign-in page, and when that is done the failed message is sent again. If
//!   the page shows a code instead of returning by itself, it is pasted into
//!   the card. Codex signs in with ChatGPT the same way: its server gives the
//!   page to open and says when the person is done. Glint never sees the
//!   password or the credentials.
//! - **Install**: when the agent's CLI is not on this machine, a card says so
//!   with the command that installs it (copied, or run in the terminal), a
//!   link to its makers' install guide and Check Again.
//! - **Several chats** run side by side, each in a tab of its own, as Cursor's chat tabs, which
//!   names it: New Chat (⌘N) opens a new tab, this chat goes on working in its own; a past chat
//!   opens in the tab showing it already, else here while this chat is blank, else in a new
//!   tab. The host does the tabs ([`AgentEvent::OpenChat`]) and lists the project's past chats
//!   ([`FolderChats`]).
//!
//! The view draws [`glint_agent::Session`]; nothing here knows the wire format.

use glint_kit::tooltip::TooltipTrigger as _;
use glint_platform::num::step_round;
use glint_theme::Platform;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use folder_chats::{FolderChats, read_chats_ahead};
use glint_agent::auth::{self, AuthStatus, Login, LoginEvent, LoginMethod};
use glint_agent::codex;
use glint_agent::history::{self, SessionSummary};
use glint_agent::links::LinkTarget;
use glint_agent::search;
pub use ready::CardText;
pub use runs::{
    CompareRow, KeptRuns, MAX_RUNS, MIN_RUNS, RunMember, RunPick, RunState, RunsLineText,
    RunsRequest, RunsStripText, forget_run_groups, group_exists, group_member, set_kept_runs,
};
pub use setup::{SetupPhase, SetupStepText};
pub use sign_in::AcpSignInState;

mod branch;
pub mod chat_search;
pub mod chats_list;
pub mod checks;
pub mod children;
mod clock;
mod codex_commands;
mod colors;
pub mod compare;
mod find;
mod findings_card;
pub mod finished;
mod folder_chats;
pub mod follow;
pub mod give;
pub mod goal;
pub use goal::{GoalText, KEY_CONTEXT as GOAL_KEY_CONTEXT};
pub mod handoff;
mod machine;
mod machine_chat;
mod machine_files;
mod machine_kept;
pub use machine_chat::WhereLine;
mod machine_work;
pub use machine_kept::AwayLine;
pub use machine_work::WorkThere;
pub mod main_chat;
pub mod mcp;
mod mcp_chat;
pub use mcp_chat::SignInCard;
mod message;
mod newest;
pub mod paired;
mod pictures;

pub mod panel;
pub mod pins;
pub mod places;
pub mod preview;
pub mod pull_request;
mod question;
pub mod queue;
mod ready;
pub mod removal;
pub mod rewind;
mod runs;
mod setup;
mod side;
pub use side::SidePanelText;
pub use trash::{Remover, to_the_trash, trash};
mod sign_in;
pub mod skills;
pub mod slash;
mod step;
pub mod switch;
pub mod terminal_chat;
mod trash;
mod trust;
pub mod usage;
pub mod width;
mod workflow;
pub mod worktree;
pub use checks::{ChecksRow, ChipChecks, FixCi, MergeWait};
pub use find::FIND_KEY_CONTEXT;
pub use findings_card::{IssueRow, IssuesCard, IssuesFile};
use glint_agent::acp::launch::Missing;
use glint_agent::children::{letters, tools as child_tools};
use glint_agent::tools::{
    self as agent_tools, DiffKind, DiffLine, Todo, TodoState, ToolBody, ToolKind, ToolView,
};
use glint_agent::{
    Agent, Attachment, AttachmentKind, ChangeMark, Changed, Decision, EFFORT_LEVELS, Entry,
    EntryId, EntryKind, Level, ModelInfo, PendingPermission, PermissionMode, Session, Signal,
    ToolCall, ToolStatus, acp, claude_models, effort_label,
};
use glint_kit::attachment::AttachmentGroup;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::code_block::{
    CodeBlock as KitCodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton,
};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::input::Input;
use glint_kit::input_group::InputGroupTextarea;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::message_scroller::{MessageScroller, MessageScrollerButton, MessageScrollerState};
use glint_kit::shimmer::ShimmerText;
use glint_kit::tokens;
use glint_kit::trace::Trace;
use glint_media::dictation::{self, Dictation, Language, Phase, Snapshot};
use glint_syntax::{HighlightKind, LanguageId, ParseControl, ParseError, Rope, SyntaxTree};
use glint_tools::agents::{self, agent_mark, brand};
use glint_ui::Says as _;
use glint_ui::markdown::{self, Growing, Opens};
use glint_ui::menu::{action_row, described, dimmed_row, note};
use glint_ui::{Card, EmptyState, FileIcon, IconName, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState, TextareaState};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::base::text::TextViewState;
use gpui_kit::base::{ElementExt as _, SelectableText, TextView};
use gpui_kit::{
    Action, Anchor, AnyElement, App, AppContext as _, AsyncApp, ClipboardItem, Context, Entity,
    EventEmitter, ExternalPaths, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla,
    InteractiveElement, IntoElement, KeyBinding, KeyContext, ParentElement, PathPromptOptions,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, StyleRefinement, Styled,
    Subscription, Task, TestSupportExt as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
    px,
};
pub use pull_request::{GitHubLink, PULL_EVERY, PullPlace, PullRequestFields};
use serde_json::{Value, json};
use step::Line;
pub use worktree::{Ended, MenuRow, Place, WorktreeCardText, WorktreeInfo, WorktreeOptions};

/// A bar on the field's top edge (what the worktree changed, the dev servers, the runs):
/// a tab with its top corners rounded as the field's, its bottom running
/// `theme.radius.lg` on under the field, which the chat draws over it.
pub(crate) fn tab_bar(
    id: &'static str,
    t: &glint_theme::Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(10.))
        .pr(px(6.))
        .pt(px(5.))
        .pb(px(5.) + t.radius.lg)
        .rounded_t(t.radius.lg)
        .border_1()
        .border_b_0()
        .border_color(t.border.strong)
        .bg(t.surface.editor)
        .text_size(t.font.ui_size_sm)
}

/// A menu's rows, built for its button and for the row's "…" alike.
pub(crate) type MenuItems =
    Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Key context of the chat.
pub const KEY_CONTEXT: &str = "AgentChat";

/// How tall the field's slash list grows before it scrolls: about ten rows.
const SLASH_LIST_HEIGHT: f32 = 320.;

/// How far the pointer may move between a press and its release and still be
/// a click: a hand never holds the mouse quite still.
const CLICK_SLOP: gpui_kit::Pixels = px(4.);

/// Keeps a click in the conversation a click. The replies' text can be
/// selected, and the text view takes any move of a pressed pointer, even by
/// a pixel, for a selection — an empty one — and with a selection it follows
/// no link: a link took several tries, until a click happened to hold still.
///
/// While a press that began in `bounds` stays within [`CLICK_SLOP`] of where
/// it went down, the pointer's moves are kept from the text. Past that it is
/// a drag: the text gets the moves and selects from where the press began.
fn keep_clicks(
    bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    press: Rc<Cell<Option<gpui_kit::Point<gpui_kit::Pixels>>>>,
    window: &mut Window,
) {
    use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    window.on_mouse_event({
        let press = press.clone();
        move |event: &MouseDownEvent, phase, _, _| {
            if phase.capture() {
                let click = event.button == MouseButton::Left
                    && event.click_count == 1
                    && bounds.contains(&event.position);
                press.set(click.then_some(event.position));
            }
        }
    });
    window.on_mouse_event({
        let press = press.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if !phase.capture() {
                return;
            }
            let Some(down) = press.get() else {
                return;
            };
            let still = event.pressed_button == Some(MouseButton::Left)
                && (event.position.x - down.x).abs() <= CLICK_SLOP
                && (event.position.y - down.y).abs() <= CLICK_SLOP;
            if still {
                // Still a click: nothing under it starts selecting.
                cx.stop_propagation();
            } else {
                press.set(None);
            }
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
        // After everything else has had the release.
        if phase.bubble() {
            press.set(None);
        }
    });
}

gpui_kit::actions!(
    glint_agent_chat,
    [
        /// Start a new chat (`glint.agent.newChat`).
        NewChat,
        /// Stop the running turn (`glint.agent.stop`).
        StopTurn,
        /// Focus the message field (`glint.agent.focusInput`).
        FocusPrompt,
        /// Pick files or pictures to send (`glint.agent.attachFiles`).
        AttachFiles,
        /// Pick a folder to send (`glint.agent.attachFolder`).
        AttachFolder,
        /// Start dictating, or finish (`glint.agent.dictate`).
        Dictate,
        /// A new chat with Worktree picked (`glint.agent.newWorktreeChat`).
        NewWorktreeChat,
        /// A new chat with a machine picked (`glint.agent.newMachineChat`).
        NewMachineChat,
        /// A new chat with Several Agents picked (`glint.agent.newRuns`).
        NewRuns,
        /// Review the chat's worktree in a Changes tab (`glint.agent.reviewWorktree`).
        ReviewWorktree,
        /// Run the project's setup again in the chat's worktree (`glint.agent.runWorktreeSetup`).
        RunWorktreeSetup,
        /// Open the Compare tab of the chat's group of runs (`glint.agent.compareRuns`).
        CompareRuns,
        /// Open the merge card (`glint.agent.mergeWorktree`).
        MergeWorktree,
        /// Remove the chat's worktree (`glint.agent.removeWorktree`).
        RemoveWorktree,
        /// Open the worktree in a new window (`glint.agent.openWorktreeInNewWindow`).
        OpenWorktreeInNewWindow,
        /// Reveal the worktree's folder (`glint.agent.revealWorktree`).
        RevealWorktree,
        /// Open the pull-request card, or the push form (`glint.agent.openPullRequest`).
        OpenPullRequest,
        /// Open the push form of the branch's pull request (`glint.agent.pushToPullRequest`).
        PushToPullRequest,
        /// Open the branch's pull request on GitHub (`glint.agent.viewPullRequest`).
        ViewPullRequest,
        /// Hand the pull request's failed checks to the agent (`glint.agent.fixChecks`).
        FixChecks,
        /// Turn Auto-fix on or off for the chat (`glint.agent.toggleAutoFix`).
        ToggleAutoFix,
        /// Open the card that merges the pull request (`glint.agent.mergePullRequest`).
        MergePullRequestWhenReady,
        /// Cancel the merge when ready that waits (`glint.agent.cancelAutoMerge`).
        CancelAutoMerge,
        /// Open the chat's find bar (`glint.agent.find`).
        FindInChat,
        /// Go to the next match in the chat (`glint.agent.findNext`).
        FindNextInChat,
        /// Go to the previous match in the chat (`glint.agent.findPrevious`).
        FindPreviousInChat,
        /// Close the chat's find bar (`glint.agent.closeFind`).
        CloseFindInChat,
        /// Ask the agent to find issues in the chat's changes (`glint.review.findIssues`).
        FindIssues,
        /// Send every open finding of the chat's last Find Issues
        /// (`glint.review.fixAllFindings`).
        FixAllFindings,
        /// Edit the message under the keyboard, else the last one (`glint.agent.editMessage`).
        EditMessage,
        /// Go back to just before the message under the keyboard, else the last one
        /// (`glint.agent.rewind`).
        RewindToMessage,
        /// Fork the chat after the turn of the message under the keyboard, else the last one
        /// (`glint.agent.fork`).
        ForkChat,
        /// While a turn runs, send the field's text the other way than Enter: steer or queue
        /// (`glint.agent.sendOther`).
        SendOther,
        /// Stop the turn and send the oldest queued message (`glint.agent.sendQueuedNow`).
        SendQueuedNow,
        /// Take the last queued message back into the empty field
        /// (`glint.agent.editQueued`).
        EditQueued,
        /// Open the popover of the plan's limits (`glint.agent.showUsage`).
        ShowUsage,
        /// List the agents the chat can continue in (`glint.agent.continueIn`).
        ContinueInAgent,
        /// Follow the agent through its files, or stop (`glint.agent.toggleFollow`).
        ToggleFollow,
        /// Turn ultracode on or off for the chat (`glint.agent.toggleUltracode`).
        ToggleUltracode,
        /// Stop the chat's workflows that run (`glint.agent.stopWorkflow`).
        StopWorkflow,
        /// Go to the chat that started this one (`glint.agent.openParentChat`).
        OpenParentChat,
        /// Ask a question beside the chat (`glint.agent.sideQuestion`).
        AskSideQuestion,
        /// Close the panel of the side questions (`glint.agent.closeSideQuestion`).
        CloseSideQuestion,
        /// Clear the chat's goal (`glint.agent.clearGoal`).
        ClearGoal,
        /// Fold the goal opened in full over the field (`glint.agent.foldGoal`).
        FoldGoal,
        /// Take back a clear that waits for the turn's end (`glint.agent.keepGoal`).
        KeepGoal,
        /// Set a paused goal going again (`glint.agent.resumeGoal`).
        ResumeGoal,
        /// Open the goal in full over the field, or fold it (`glint.agent.toggleGoal`).
        ToggleGoal,
    ]
);

/// Command ids and their actions.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("glint.agent.newChat", Box::new(NewChat)),
        ("glint.agent.stop", Box::new(StopTurn)),
        ("glint.agent.showUsage", Box::new(ShowUsage)),
        ("glint.agent.focusInput", Box::new(FocusPrompt)),
        ("glint.agent.attachFiles", Box::new(AttachFiles)),
        ("glint.agent.attachFolder", Box::new(AttachFolder)),
        ("glint.agent.dictate", Box::new(Dictate)),
        ("glint.agent.newWorktreeChat", Box::new(NewWorktreeChat)),
        ("glint.agent.newMachineChat", Box::new(NewMachineChat)),
        ("glint.agent.newRuns", Box::new(NewRuns)),
        ("glint.agent.reviewWorktree", Box::new(ReviewWorktree)),
        ("glint.agent.runWorktreeSetup", Box::new(RunWorktreeSetup)),
        ("glint.agent.compareRuns", Box::new(CompareRuns)),
        ("glint.agent.mergeWorktree", Box::new(MergeWorktree)),
        ("glint.agent.removeWorktree", Box::new(RemoveWorktree)),
        (
            "glint.agent.openWorktreeInNewWindow",
            Box::new(OpenWorktreeInNewWindow),
        ),
        ("glint.agent.revealWorktree", Box::new(RevealWorktree)),
        ("glint.agent.openPullRequest", Box::new(OpenPullRequest)),
        ("glint.agent.pushToPullRequest", Box::new(PushToPullRequest)),
        ("glint.agent.viewPullRequest", Box::new(ViewPullRequest)),
        ("glint.agent.fixChecks", Box::new(FixChecks)),
        ("glint.agent.toggleAutoFix", Box::new(ToggleAutoFix)),
        (
            "glint.agent.mergePullRequest",
            Box::new(MergePullRequestWhenReady),
        ),
        ("glint.agent.cancelAutoMerge", Box::new(CancelAutoMerge)),
        ("glint.agent.find", Box::new(FindInChat)),
        ("glint.agent.findNext", Box::new(FindNextInChat)),
        ("glint.agent.findPrevious", Box::new(FindPreviousInChat)),
        ("glint.agent.closeFind", Box::new(CloseFindInChat)),
        ("glint.review.findIssues", Box::new(FindIssues)),
        ("glint.review.fixAllFindings", Box::new(FixAllFindings)),
        ("glint.agent.editMessage", Box::new(EditMessage)),
        ("glint.agent.rewind", Box::new(RewindToMessage)),
        ("glint.agent.fork", Box::new(ForkChat)),
        ("glint.agent.sendOther", Box::new(SendOther)),
        ("glint.agent.sendQueuedNow", Box::new(SendQueuedNow)),
        ("glint.agent.editQueued", Box::new(EditQueued)),
        ("glint.agent.continueIn", Box::new(ContinueInAgent)),
        ("glint.agent.toggleFollow", Box::new(ToggleFollow)),
        ("glint.agent.toggleUltracode", Box::new(ToggleUltracode)),
        ("glint.agent.stopWorkflow", Box::new(StopWorkflow)),
        ("glint.agent.openParentChat", Box::new(OpenParentChat)),
        ("glint.agent.sideQuestion", Box::new(AskSideQuestion)),
        ("glint.agent.closeSideQuestion", Box::new(CloseSideQuestion)),
        ("glint.agent.clearGoal", Box::new(ClearGoal)),
        ("glint.agent.foldGoal", Box::new(FoldGoal)),
        ("glint.agent.keepGoal", Box::new(KeepGoal)),
        ("glint.agent.resumeGoal", Box::new(ResumeGoal)),
        ("glint.agent.toggleGoal", Box::new(ToggleGoal)),
    ]
}

/// Default keys: ⌘N starts a new chat and Esc stops the turn, inside the chat; ⌘F finds in
/// it, ⌘G and ⇧⌘G (F3 and ⇧F3) go round the matches, and Esc in the find bar closes it. ⌘;
/// asks a question beside the chat, and Esc closes its panel, then folds the goal opened in
/// full, before it stops the turn.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let in_find_bar = format!("{KEY_CONTEXT} && {}", find::FIND_KEY_CONTEXT);
    let beside = format!("{KEY_CONTEXT} && {}", side::KEY_CONTEXT);
    let goal_open = format!("{KEY_CONTEXT} && {}", goal::KEY_CONTEXT);
    vec![
        KeyBinding::new(platform.pick("cmd-n", "ctrl-n"), NewChat, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", StopTurn, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", FoldGoal, Some(&goal_open)),
        KeyBinding::new("escape", CloseSideQuestion, Some(&beside)),
        KeyBinding::new(
            platform.pick("cmd-;", "ctrl-;"),
            AskSideQuestion,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("cmd-u", "ctrl-u"),
            AttachFiles,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("cmd-f", "ctrl-f"),
            FindInChat,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("cmd-g", "f3"),
            FindNextInChat,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("shift-cmd-g", "shift-f3"),
            FindPreviousInChat,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("escape", CloseFindInChat, Some(&in_find_bar)),
    ]
}

/// What a chat's tab tells about it, so a chat at work in a tab out of sight
/// can be followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Nothing going on, or the last turn was seen.
    Idle,
    /// A turn is running.
    Working,
    /// A turn waits for the person: a permission, a question.
    Waiting,
    /// A turn ended while the chat was out of sight.
    Finished,
}

/// How a chat runs: what a chat opened from it starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatPreferences {
    /// The agent it talks to.
    pub agent: Agent,
    /// How much the agent may do without asking.
    pub mode: PermissionMode,
    /// The model (an alias or an id; empty: the CLI's default).
    pub model: String,
    /// The effort level, when one was picked.
    pub effort: Option<String>,
    /// Fast mode: faster output where the model has it; `None`: not picked, so as the agent
    /// has it.
    pub fast: Option<bool>,
    /// Ultracode, as the chat asks Claude Code for it; `None`: as Claude Code's own settings say.
    pub ultracode: Option<bool>,
}

/// A model and an effort: what the model menu picks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoice {
    /// The model (an alias or an id; empty or `"default"`: the agent's own).
    pub model: String,
    /// The effort level (`None`: the model's default).
    pub effort: Option<String>,
}

impl ModelChoice {
    /// The model to keep: `None` for the agent's own default.
    pub fn named_model(&self) -> Option<&str> {
        Some(self.model.as_str()).filter(|model| !model.is_empty() && *model != "default")
    }
}

/// The model and the effort picked last for each agent, the same for every
/// chat of the app: a chat with no conversation starts with them, here and
/// after a restart (`glint.agent.claudeModel`, `glint.agent.claudeEffort` and
/// Codex's two; see [`AgentEvent::ModelPicked`]).
#[derive(Clone, Debug, Default)]
struct LastPicked(HashMap<Agent, ModelChoice>);

impl gpui_kit::Global for LastPicked {}

/// What a chat with `agent` starts with from here on: the settings' word
/// when a chat opens, the model menu's when the person picks.
pub fn set_last_picked(agent: Agent, choice: ModelChoice, cx: &mut App) {
    cx.default_global::<LastPicked>().0.insert(agent, choice);
}

/// The model and the effort picked last for `agent` (the agent's defaults
/// while none was).
pub fn last_picked(agent: Agent, cx: &App) -> ModelChoice {
    cx.try_global::<LastPicked>()
        .and_then(|picked| picked.0.get(&agent).cloned())
        .unwrap_or_default()
}

/// The mode picked last for each agent, the same for every chat of the app: a new chat
/// starts in it, here and after a restart (`glint.agent.claudeMode` and Codex's and
/// Cursor's; see [`AgentEvent::ModePicked`]).
#[derive(Clone, Debug, Default)]
struct LastMode(HashMap<Agent, PermissionMode>);

impl gpui_kit::Global for LastMode {}

/// What a new chat with `agent` starts in from here on: the settings' word when a chat
/// opens, the mode menu's when the person picks. `None` forgets it (ask).
pub fn set_last_mode(agent: Agent, mode: Option<PermissionMode>, cx: &mut App) {
    let last = &mut cx.default_global::<LastMode>().0;
    match mode {
        Some(mode) => last.insert(agent, mode),
        None => last.remove(&agent),
    };
}

/// The mode picked last for `agent`, if one was.
pub fn last_mode(agent: Agent, cx: &App) -> Option<PermissionMode> {
    cx.try_global::<LastMode>()
        .and_then(|last| last.0.get(&agent).copied())
}

/// Ultracode as picked last (`glint.agent.claudeUltracode`), the same for every chat of the
/// app: a new Claude Code chat starts with it, here and after a restart.
#[derive(Clone, Copy, Debug, Default)]
struct LastUltracode(Option<bool>);

impl gpui_kit::Global for LastUltracode {}

/// What a new Claude Code chat asks for from here on: the settings' word when a chat opens,
/// the model menu's when the person picks. `None` leaves it to Claude Code's own settings.
pub fn set_last_ultracode(choice: Option<bool>, cx: &mut App) {
    cx.default_global::<LastUltracode>().0 = choice;
}

/// Fast mode in a chat's saved state. Glint 0.10.0 and before wrote `false` for a chat in which
/// it was never picked too, so one turned off is a word of its own.
fn saved_fast(picked: Option<bool>) -> Value {
    match picked {
        Some(true) => json!(true),
        Some(false) => json!("off"),
        None => Value::Null,
    }
}

/// Fast mode as [`saved_fast`] wrote it.
fn restored_fast(state: &Value) -> Option<bool> {
    match &state["fast"] {
        Value::Bool(true) => Some(true),
        Value::String(off) if off == "off" => Some(false),
        _ => None,
    }
}

/// Ultracode as picked last, if it was.
pub fn last_ultracode(cx: &App) -> Option<bool> {
    cx.try_global::<LastUltracode>().and_then(|last| last.0)
}

/// Starts `session` with the model, the effort and ultracode picked last for its agent.
fn start_as_picked(session: &mut Session, cx: &App) {
    session.set_ultracode_choice(last_ultracode(cx));
    let choice = last_picked(session.agent(), cx);
    if let Some(model) = choice.named_model() {
        session.set_model(model);
    }
    session.set_effort(choice.effort.as_deref());
}

/// What the chat asks of the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// The agent (or the person's command) could not write a worktree card's commit message: a
    /// toast with the reason, and Sign In when that is it.
    MessageFailed {
        /// Who was asked.
        author: glint_git_ui::git::write_message::Author,
        /// Its reason ("not signed in", "took too long").
        reason: String,
        /// Signing in helps.
        sign_in: bool,
    },
    /// The person turned on asking Anthropic for the plan's usage between turns: the host writes
    /// `glint.agent.usageLimits` = `ask`.
    UsageLimitsAsk,
    /// Agent Profiles… in the usage popover: the host opens the profiles page.
    ShowProfiles,
    /// Show the MCP Servers window (`glint.mcp.showServers`: Manage MCP Servers…).
    McpShowServers,
    /// Add an MCP server (`glint.mcp.addServer`).
    McpAddServer,
    /// Import MCP servers from other apps (`glint.mcp.importServers`).
    McpImportServers,
    /// Use a token for the MCP server of this name (`glint.mcp.useToken`: the sign-in
    /// card's Use a Token…).
    McpUseToken(String),
    /// Add an agent from the ACP registry (`glint.agent.addAgent`: the Agents
    /// picker's registry tab).
    AddAgent,
    /// Trust the chat's folder (`glint.trustWorkspace`): its ACP agent starts only in a
    /// trusted folder. The host tells the chat once it is trusted
    /// ([`AgentView::folder_trust_changed`]).
    TrustFolder,
    /// Run an added agent's terminal sign-in in a terminal tab of its own,
    /// in front, with the keyboard in it; the host reports how it ended
    /// ([`AgentView::terminal_sign_in_ended`]).
    SignInInTerminal {
        /// The tab's title.
        title: String,
        /// The program.
        program: PathBuf,
        /// Its arguments, each passed on its own.
        args: Vec<String>,
        /// The variables it gets.
        env: Vec<(String, String)>,
        /// The project's folder.
        cwd: PathBuf,
    },
    /// Following the agent: open the file a new step is about, as a preview tab at its line, in the
    /// window the chat acts in, the keyboard left in the field.
    Follow(follow::FollowTarget),
    /// The chat began or stopped following its agent: the host keeps its state.
    FollowChanged {
        /// Whether it follows now.
        on: bool,
    },
    /// Open a file the agent read or changed.
    OpenFile {
        /// The file.
        path: PathBuf,
        /// The line to show (1-based): where a change starts.
        line: Option<u32>,
    },
    /// Open a new chat in a tab of its own beside this one.
    OpenChat {
        /// The agent of a new chat, when it is not this chat's (the person
        /// picked the other agent in a chat that has a conversation).
        agent: Option<Agent>,
        /// The profile of that new chat's agent, by id (`None`: its default).
        profile: Option<String>,
        /// Where a new chat works, when it is not as kept: a Worktree chat's New Chat works in a
        /// worktree of its own.
        place: Option<Place>,
    },
    /// The chat was forked: the host takes the fork ([`AgentView::take_fork`]) and opens it in a
    /// chat of its own beside this one ([`AgentView::adopt_fork`]): a tab next to it, a row under
    /// it in the Agents window.
    Forked,
    /// The chat went on in another agent: the host takes the new chat
    /// ([`AgentView::take_continuation`]), opens it beside this one
    /// ([`AgentView::adopt_continuation`]) and tells this one where it is
    /// ([`AgentView::continued_as`]).
    ContinuedIn,
    /// Open the Agent Profiles page (`glint.agent.profiles.open`): a switch line's old profile.
    OpenProfiles,
    /// Bring the chat `chat` to the front (a fork's "Forked from" link): its tab, or its
    /// row in the Agents window; once it is closed, its session `session` reopened as a
    /// past chat.
    ShowChat {
        /// The chat (its entity), when it is known to be open.
        chat: Option<gpui_kit::EntityId>,
        /// Its session as Past Chats lists it, if it had one.
        session: Option<SessionSummary>,
    },
    /// The chat's title or [`Activity`] changed (the tab shows them).
    TitleChanged,
    /// Show the project's task `number` in Work (a main chat's link to it).
    ShowTask {
        /// Its number.
        number: u32,
    },
    /// Run a shell command from a reply in the terminal (its code block's ▶).
    RunInTerminal {
        /// The command, as the code block has it.
        command: String,
    },
    /// The person picked the language dictation listens in (a locale id):
    /// the host keeps it in `glint.agent.dictationLanguage`.
    DictationLanguageChanged {
        /// The locale, "ru-RU".
        language: String,
    },
    /// The person picked a model or an effort in the model menu: the host
    /// keeps both in the settings ([`Agent::model_setting`],
    /// [`Agent::effort_setting`]), where the next chat finds them.
    ModelPicked {
        /// The agent they are for.
        agent: Agent,
        /// What the chat runs with now.
        choice: ModelChoice,
    },
    /// The person turned ultracode on or off: the host keeps it in `glint.agent.claudeUltracode`,
    /// where the next chat finds it.
    UltracodePicked {
        /// What the chat asks for now.
        on: bool,
    },
    /// The person picked a mode in the mode menu (all but Bypass permissions): the host
    /// keeps it in the settings ([`Agent::mode_setting`]), where the next chat finds it.
    ModePicked {
        /// The agent it is for.
        agent: Agent,
        /// The mode the chat runs in now.
        mode: PermissionMode,
    },
    /// The person picked Local or Worktree in a blank chat: the host keeps it in
    /// `glint.agent.worktree`, where the next chat finds it, and forgets the machine kept.
    PlacePicked {
        /// Worktree was picked.
        worktree: bool,
    },
    /// The person picked another machine in a blank chat: the host keeps it in
    /// `glint.agent.machine`, where the next chat finds it.
    MachinePicked {
        /// Its id in `glint.machines`.
        id: String,
    },
    /// Open the page of the machines that run agents (`glint.machines.show`).
    ShowMachines,
    /// A Several Agents chat sent its first message: the host opens a chat for each run after the
    /// first, right after this one, and starts it with [`AgentView::start_run`].
    StartRuns(runs::RunsRequest),
    /// The runs line changed: the host keeps them in `glint.agent.runs`.
    RunsPicked(Vec<runs::RunPick>),
    /// Bring this chat to the front (a chip of another run's strip).
    BringToFront,
    /// Open the Compare tab of the group `group` (`glint.agent.compareRuns`).
    CompareRuns {
        /// The group's id.
        group: String,
    },
    /// Open a Changes tab bound to the chat's worktree (Review, Review Changes).
    ReviewWorktree {
        /// The worktree.
        worktree: WorktreeInfo,
    },
    /// Open a Changes tab with what the chat did on another machine (Review, Review Changes).
    ReviewThere {
        /// Its work, as it was read last.
        work: WorkThere,
    },
    /// Show in Changes on an Issues card: the chat's Changes (its worktree's, or the project's), at
    /// the first open finding of `folder`.
    ShowFindings {
        /// The findings' folder: the chat's worktree, or its repository's root.
        folder: PathBuf,
    },
    /// Open a folder as a project of its own, in a new window (Open in New Window).
    OpenFolderInNewWindow {
        /// The folder.
        path: PathBuf,
    },
    /// Show the project's Git tool (Open Git on a merge card).
    OpenGit,
    /// Show a folder in the system's file manager (the worktree's Reveal).
    RevealPath {
        /// The folder.
        path: PathBuf,
    },
    /// Show a commit's details (a click on "Merged … · 9c1d2e4").
    ShowCommit {
        /// The repository's folder.
        repository: PathBuf,
        /// The commit.
        commit: String,
    },
    /// Past Chats was asked for (`/history`): the host shows its list of chats.
    ShowChatList,
    /// Don't Show Again on a terminal chat's help line: the host writes
    /// `glint.agent.terminalBellHint` = `false`.
    TerminalHintDismissed,
    /// A chat's conversation went to the Trash (or was archived) from this chat, after its
    /// worktree ([`AgentView::trash_with_worktree`]). Chats takes the chat's row away, and
    /// closes the chat when it is this one.
    ChatTrashed(SessionSummary),
    /// A chat's conversation could not go to the Trash (or be archived): `error` says why.
    ChatTrashFailed {
        /// The chat that stays.
        summary: SessionSummary,
        /// Why, in the words of what refused.
        error: String,
    },
    /// Sign in to GitHub (the pull-request card's Sign In): the GitHub tool's sign-in.
    SignInToGitHub,
    /// GitHub refused the app's sign-in (a 401): the host signs out, as the GitHub tool
    /// does on one.
    GitHubSignedOut,
    /// Create was pressed with Draft ticked or not: the host keeps it in
    /// `glint.agent.pullRequestDraft`, where the next card finds it.
    PullRequestDraftPicked {
        /// Draft was ticked.
        draft: bool,
    },
    /// Auto-Fix CI was turned on or off: the host keeps it in `glint.agent.pullRequestAutoFix`,
    /// where the next chat finds it.
    PullRequestAutoFixPicked {
        /// It is on.
        on: bool,
    },
    /// The merge card merged, or armed a merge, with a method: the host keeps it in
    /// `glint.agent.pullRequestMergeMethod`, where the next card finds it.
    PullRequestMergeMethodPicked {
        /// The method.
        method: glint_github::MergeMethod,
    },
    /// Something about the dev servers of the chat's folder: the app starts, stops and shows them.
    Preview(preview::PreviewRequest),
}

/// A recording the chat dictates with: the microphone and macOS's recognizer
/// ([`Dictation`]), or a stand-in in tests and screenshots.
pub trait Recorder {
    /// What it has so far.
    fn snapshot(&self) -> Snapshot;
    /// Stops listening; the last words still come in.
    fn finish(&self);
    /// Stops and drops what was recognized.
    fn cancel(&self);
}

impl Recorder for Dictation {
    fn snapshot(&self) -> Snapshot {
        Dictation::snapshot(self)
    }

    fn finish(&self) {
        Dictation::finish(self);
    }

    fn cancel(&self) {
        Dictation::cancel(self);
    }
}

/// Starts a recording in a language (a locale id); `wake` brings the chat back
/// to read it.
pub type StartRecorder = Rc<dyn Fn(&str, dictation::Wake) -> Box<dyn Recorder>>;

/// The language dictation listens in, the same for every chat of the app
/// (`glint.agent.dictationLanguage`; `None`: the first one offered).
#[derive(Clone, Debug, Default)]
pub struct DictationLanguage(pub Option<String>);

impl gpui_kit::Global for DictationLanguage {}

/// The language from the settings, unless the app has one already (a chat
/// picked one since).
pub fn init_dictation_language(language: Option<String>, cx: &mut App) {
    if !cx.has_global::<DictationLanguage>() {
        cx.set_global(DictationLanguage(language));
    }
}

/// How code blocks in replies are colored: by their language, in the
/// editor's syntax colors.
type CodeHighlighter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// Syntax colors for `code` in the language a code fence names (`bash`,
/// `rs`, `ts`, …): none for a language Glint has no grammar for.
fn highlight_code(
    language: Option<&str>,
    code: &str,
    t: &glint_theme::Theme,
    control: &ParseControl,
) -> Result<Vec<(Range<usize>, HighlightStyle)>, ParseError> {
    let Some(language) = colors::fenced(language) else {
        return Ok(Vec::new());
    };
    let rope = Rope::from_str(code);
    let tree = SyntaxTree::parse_with(language, &rope, control)?;
    let colors = tree
        .highlights(&rope, 0..code.len())
        .into_iter()
        .filter(|span| span.kind != HighlightKind::Text)
        .map(|span| {
            (
                span.range,
                HighlightStyle {
                    color: Some(glint_git_ui::diff::syntax_color(span.kind, t)),
                    ..Default::default()
                },
            )
        })
        .collect();
    Ok(colors)
}

/// Whether a code fence's language is a shell's: its block can run in the
/// terminal.
fn is_shell(language: Option<&str>) -> bool {
    language.and_then(LanguageId::from_name) == Some(LanguageId::ShellScript)
}

/// What stands before Copy in a reply's block of code: ▶ for a shell's, which runs it in the
/// terminal. None in a chat of another machine (`here` is false): the terminal is this computer's.
fn code_block_buttons(
    chat: WeakEntity<AgentView>,
    here: bool,
) -> impl Fn(Option<&str>, &str, &mut App) -> Vec<AnyElement> + Send + Sync + 'static {
    move |language, code, _| {
        if !here || !is_shell(language) {
            return Vec::new();
        }
        let (chat, command) = (chat.clone(), code.to_owned());
        let run = Button::new("run")
            .ghost()
            .size(ButtonSize::IconXs)
            .icon(IconName::Play)
            .debug_selector(|| "run".into())
            .says("Run in Terminal")
            .on_click(move |_, _, cx| {
                chat.update(cx, |_, cx| {
                    cx.emit(AgentEvent::RunInTerminal {
                        command: command.clone(),
                    });
                })
                .ok();
            });
        vec![run.into_any_element()]
    }
}

/// How many loudness samples the recording waveform shows.
const WAVEFORM_BARS: usize = 28;

/// A dictation going on.
struct Recording {
    recorder: Box<dyn Recorder>,
    /// The field's text before it: the words go after it.
    before: String,
    started: Instant,
    /// Recent loudness, oldest first (the waveform).
    levels: std::collections::VecDeque<f32>,
    language: Language,
    _pump: Task<()>,
}

/// `before` with the dictated `words` after it, a space between them.
fn dictated(before: &str, words: &str) -> String {
    let words = words.trim();
    if words.is_empty() {
        before.to_string()
    } else if before.is_empty() || before.ends_with(char::is_whitespace) {
        format!("{before}{words}")
    } else {
        format!("{before} {words}")
    }
}

/// Puts `text` in a message field as if it were typed, the caret after it: a field of
/// lines puts the caret first after a new value. Nothing happens when it holds `text`.
fn fill(
    input: &mut TextareaState,
    text: &str,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) {
    if input.value() == text {
        return;
    }
    input.set_value("", window, cx);
    if !text.is_empty() {
        input.insert(text.to_string(), window, cx);
    }
}

/// Syntax colors of a diff's lines: per line, spans relative to the line.
type DiffSyntax = Vec<Vec<(Range<usize>, HighlightKind)>>;

/// A row of the thread as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    /// One entry of the thread: a message, a note, a step on its own.
    Entry(usize),
    /// A run of steps (thoughts, tool calls) folded into one line.
    Steps(Range<usize>),
}

/// The thread's rows: every run of two or more steps between messages folds
/// into one (product owner: "fold the actions between messages, as Claude
/// does"). A step alone is shown as it is: there is nothing to fold.
fn rows_of(entries: &[Entry]) -> Vec<Row> {
    let mut rows = Vec::new();
    rows_from(entries, 0, &mut rows);
    rows
}

/// [`rows_of`] from the entry at `index` on, put after `rows`. Nothing may wait to be
/// drawn at `index` (a next-step box comes out at the next message or turn end): it is the
/// start of the thread, a message of the person's or a turn's end.
fn rows_from(entries: &[Entry], mut index: usize, rows: &mut Vec<Row>) {
    let next_step = |entry: &Entry| matches!(&entry.kind, EntryKind::Tool(tool) if tool.name == agent_tools::NEXT_STEP_TOOL);
    // The Claude app's next-step box comes at the end of its turn, after the
    // reply (it is called before the reply's last words); one without a
    // question is not drawn, as in the app.
    let mut boxes: Vec<usize> = Vec::new();
    while index < entries.len() {
        if next_step(&entries[index]) {
            let drawn = matches!(&entries[index].kind,
                EntryKind::Tool(tool) if agent_tools::next_step(tool).is_some());
            if drawn {
                boxes.push(index);
            }
            index += 1;
            continue;
        }
        if matches!(
            entries[index].kind,
            EntryKind::User { .. } | EntryKind::TurnEnd(_)
        ) {
            rows.extend(boxes.drain(..).map(Row::Entry));
        }
        let start = index;
        while index < entries.len() && agent_tools::is_step(&entries[index]) {
            index += 1;
        }
        match index - start {
            0 => {
                rows.push(Row::Entry(index));
                index += 1;
            }
            1 => rows.push(Row::Entry(start)),
            _ => rows.push(Row::Steps(start..index)),
        }
    }
    rows.extend(boxes.drain(..).map(Row::Entry));
}

/// Whether `row` draws the top-level entry at `index`.
fn row_holds(row: &Row, index: usize) -> bool {
    match row {
        Row::Entry(at) => *at == index,
        Row::Steps(range) => range.contains(&index),
    }
}

/// How long what woke the chat waits before it is applied: until a frame has passed since the last
/// pump (`last`). `None`: apply it now.
fn pump_wait(last: Option<Instant>, now: Instant) -> Option<Duration> {
    let since = now.saturating_duration_since(last?);
    (since < PUMP_EVERY).then(|| PUMP_EVERY - since)
}

/// What a sync does to the rows.
struct RowsUpdate {
    /// The rows now.
    rows: Vec<Row>,
    /// How many rows at the start are as they were: the rest replace the old ones.
    kept: usize,
    /// The kept rows whose entries changed, in order.
    changed: Vec<usize>,
}

/// The rows after the entries at `changed` (indices, in order) changed, made again only from the
/// last message or turn end before the first of them: the rows before it cannot change, since a run
/// of steps or a next-step box never reaches across one. `None` when the rows have to be made from
/// the start.
fn rows_after(old: &[Row], entries: &[Entry], changed: &[usize]) -> Option<RowsUpdate> {
    let Some(&lowest) = changed.first() else {
        return Some(RowsUpdate {
            rows: old.to_vec(),
            kept: old.len(),
            changed: Vec::new(),
        });
    };
    let start = (0..lowest.min(entries.len())).rev().find(|&at| {
        matches!(
            entries[at].kind,
            EntryKind::User { .. } | EntryKind::TurnEnd(_)
        )
    })?;
    // The row of that entry: found from the end, where a sync nearly always is.
    let at = old.iter().rposition(|row| *row == Row::Entry(start))?;
    let mut rows = old[..at].to_vec();
    rows_from(entries, start, &mut rows);
    let kept = at
        + old[at..]
            .iter()
            .zip(&rows[at..])
            .take_while(|(old, new)| old == new)
            .count();
    let changed = (at..kept)
        .filter(|&row| changed.iter().any(|&index| row_holds(&rows[row], index)))
        .collect();
    Some(RowsUpdate {
        rows,
        kept,
        changed,
    })
}

/// What syncing a chat's thread did: how often it ran, and which rows the last sync had measured
/// again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncStats {
    /// How many times the thread was synced.
    pub syncs: usize,
    /// How many times something the agent reported was applied.
    pub pumps: usize,
    /// How many times the chat was drawn.
    pub draws: usize,
    /// How many rows the list has.
    pub rows: usize,
    /// The rows the last sync had measured again, in order (rows put in afresh are not
    /// listed: they have no height yet).
    pub remeasured: Vec<usize>,
}

/// How many lines of a command's output, a file or a diff a line shows opened.
const BODY_LINES: usize = 60;
/// The height a row of the chat is taken to have until it is laid out: about what a reply, a
/// person's message and a line of steps come to together.
const ROW_ESTIMATE: f32 = 64.;
/// How often at most what an agent streams is applied to its chat: once a frame.
const PUMP_EVERY: Duration = Duration::from_millis(16);
/// How many lines of a command a permission request shows: what is about to
/// run is there to read in full, in a box that scrolls.
const ASKED_COMMAND_LINES: usize = 400;
/// The share of the window's height a permission request's detail (the
/// command, the diff, the plan) may take before it scrolls, and the least it
/// gets in a short window.
/// The place of a permission request's detail among the chat's code blocks
/// (see [`code_key`]): no entry has this id.
const ASKED_PLACE: u64 = u64::MAX - 1;
const ASKED_DETAIL_SHARE: f32 = 0.4;
const ASKED_DETAIL_MIN: f32 = 120.;
/// Width of the two-line rows in the mode menu (it must fit the narrowest panel).
const MENU_WIDTH: f32 = 250.;

/// What looking at the added agents found, each with what it lacks (`None`:
/// nothing), waiting for the chat to take it.
type Lacked = Arc<std::sync::Mutex<Vec<(Agent, Option<Missing>)>>>;

/// What a chat keeps for one window it is drawn in (one chat, two views). The conversation, the
/// agent's process, the permissions and the draft are the chat's, the same in every window; the
/// field, the scroll and the widths measured as it was drawn are the window's own. GPUI ties a text
/// field to the window it was made in (its caret blinks and stops with that window's focus), and a
/// list keeps the layout of where it was drawn last, so each window gets its own and the field
/// follows the draft.
struct Surface {
    /// The window.
    window: gpui_kit::AnyWindowHandle,
    /// The message field.
    input: Entity<TextareaState>,
    /// What the empty field says; a main chat's is its own (see `hint_field`).
    hint: &'static str,
    /// The thread's list.
    scroller: Entity<MessageScrollerState>,
    /// Where the pointer went down in the conversation, while it has not moved
    /// far: a click in the making (see [`keep_clicks`]).
    press: Rc<Cell<Option<gpui_kit::Point<gpui_kit::Pixels>>>>,
    /// The scroll of the field's slash-command list.
    slash_scroll: ScrollHandle,
    /// A blank chat scrolls when its cards and what is under them are taller
    /// than the panel (many agents, side by side no more).
    blank_scroll: ScrollHandle,
    /// Something was under the cards when the blank chat was last drawn.
    blank_below: Cell<bool>,
    /// How wide the agent cards' row was last drawn: narrower than
    /// [`CARDS_IN_A_ROW`], the cards stack.
    cards_width: Rc<Cell<gpui_kit::Pixels>>,
    /// How wide the room for the menus under the field was drawn last (zero until known): a menu's
    /// button is at most that wide, since the kit's buttons never shrink.
    menus_width: Rc<Cell<gpui_kit::Pixels>>,
    /// The parts of the row under the field as wide as they were drawn last, by name, and
    /// the row itself ("row"): what [`glint_ui::fit`] weighs to keep it one line.
    row_widths: Rc<std::cell::RefCell<HashMap<&'static str, gpui_kit::Pixels>>>,
    /// The person's messages as laid out in this window: a long one folds (see
    /// [`message`]).
    messages: message::Messages,
    /// The agent's replies as drawn in this window: each window paints its own find bar's matches
    /// on them.
    replies: HashMap<EntryId, Reply>,
    /// The other texts in Markdown that entries show in this window, each with what its view was
    /// last given ([`AgentView::kept_text`]).
    texts: HashMap<TextId, (String, Reply)>,
    /// Those of `replies` and `texts` whose views are still blank.
    unread: HashSet<TextId>,
    /// The chat's find bar in this window, with its own query and current match.
    find: find::FindBar,
    /// The panel of the questions asked beside the chat.
    side: side::Panel,
    /// The goal over the field.
    goal: goal::Panel,
    _relay: Entity<Relay>,
    _subscriptions: Vec<Subscription>,
}

/// A text that an entry shows in the list: the entry, and which of its texts, by a number.
type TextId = (EntryId, usize);

/// A reply's text view in one window, and how long the text it was last given is: a reply
/// streams, and grows in every window it is drawn in.
struct Reply {
    view: Entity<TextViewState>,
    len: usize,
    /// The Markdown its view is given: the reply's, each picture a link.
    shown: Growing,
    _watch: Subscription,
}

impl Reply {
    /// A view of `text`, which `id` shows in `window`. It is one of the `unread` as long as it has
    /// nothing to show: a text view reads more than 4 KB of source in the background, and is a
    /// blank line until then. `changed` hears of all that happens to it.
    fn new(
        unread: &mut HashSet<TextId>,
        window: gpui_kit::AnyWindowHandle,
        id: TextId,
        text: &str,
        cx: &mut Context<AgentView>,
        changed: impl Fn(&mut AgentView, &Entity<TextViewState>, &mut Context<AgentView>) + 'static,
    ) -> Self {
        let mut shown = Growing::default();
        let view = cx.new(|cx| TextViewState::markdown(&shown.for_view(text, REPLY_OPENS), cx));
        if !text.is_empty() && !is_read(&view, cx) {
            unread.insert(id);
        }
        let watch = cx.observe(&view, move |this, view, cx| {
            this.text_read(window, id, &view, cx);
            changed(this, &view, cx);
        });
        Self {
            view,
            len: text.len(),
            shown,
            _watch: watch,
        }
    }

    /// Gives its view `text`, what there is of it by now.
    fn set_text(&mut self, text: &str, cx: &mut Context<AgentView>) {
        let shown = self.shown.for_view(text, REPLY_OPENS);
        self.view.update(cx, |view, cx| view.set_text(&shown, cx));
        self.len = text.len();
    }
}

/// Whether `view` has read the text it was given, or the start of it.
fn is_read(view: &Entity<TextViewState>, cx: &App) -> bool {
    !view.read(cx).rendered_text().source().is_empty()
}

/// The text view `window` draws the reply `id` with, made the first time it is needed there. Each
/// window has its own, as it has its own messages': the find bar of each paints its own matches.
/// What happens to it (its text read in the background, grown as the reply streams) goes to that
/// window's find bar.
fn reply_view(
    (replies, unread): (&mut HashMap<EntryId, Reply>, &mut HashSet<TextId>),
    window: gpui_kit::AnyWindowHandle,
    id: EntryId,
    text: &str,
    cx: &mut Context<AgentView>,
) -> Entity<TextViewState> {
    let reply = replies.entry(id).or_insert_with(|| {
        Reply::new(unread, window, (id, 0), text, cx, move |this, view, cx| {
            this.reply_view_changed(window, id, view, cx);
        })
    });
    reply.view.clone()
}

/// A picture in a reply opens as the reply's other links do, a file in Glint.
const REPLY_OPENS: Opens = Opens::WebAndFiles;

/// Takes what one window's field does to the chat, with that window. GPUI hands an entity's
/// `subscribe_in` the window that drew the entity last; the chat is drawn in several windows,
/// this only ever in its own.
struct Relay {
    _field: Subscription,
}

impl Relay {
    fn new(
        chat: WeakEntity<AgentView>,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.subscribe_in(
            input,
            window,
            move |_, input, event: &InputEvent, window, cx| match event {
                // Enter sends; Shift+Enter is a line break. ⌘Enter is `glint.agent.sendOther`,
                // which the field passes on and which sends whether or not a turn runs, so the
                // field's own ⌘Enter is left alone: it would send twice.
                InputEvent::PressEnter {
                    shift: false,
                    secondary: false,
                } => {
                    chat.update(cx, |chat, cx| chat.submit(window, cx)).ok();
                }
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    chat.update(cx, |chat, cx| chat.draft_changed(text, window, cx))
                        .ok();
                }
                _ => {}
            },
        );
        Self { _field: field }
    }
}

/// Where the chat stood in the lists of chats, in what its tab keeps: microseconds since 1970.
pub const PLACE_KEY: &str = "place";

/// What a chat's host does before a message goes to the agent: the message waits for the task.
pub type BeforeMessage = std::rc::Rc<dyn Fn(&mut App) -> Task<()>>;

/// The chat view. See the [module docs](self).
pub struct AgentView {
    focus_handle: FocusHandle,
    /// When the chat last had the keyboard.
    focused_at: Option<Instant>,
    /// The profile the chat runs with: its sessions are given it as they start. `None`: the agent's
    /// default profile.
    profile: Option<glint_agent::Profile>,
    /// The chat's model before a profile's own `model` replaced it: picking a profile
    /// without one gives it back.
    model_before_profile: Option<String>,
    /// The mode the chat was asked to run in. Its agent may lack it and run the nearest: an
    /// agent that has it gets it back.
    mode_asked: PermissionMode,
    root: Option<PathBuf>,
    /// Claude Code's binary (`glint.agent.claudePath`; empty: find `claude`).
    program: String,
    /// Codex's binary (`glint.agent.codexPath`; empty: find `codex`).
    codex_program: String,
    /// Cursor's agent (`glint.agent.cursorPath`; empty: find `cursor-agent`).
    cursor_program: String,
    /// How a conversation leaves that goes with its worktree.
    remover: Remover,
    session: Session,
    /// The windows the chat is drawn in, each with its own field and scroll (see [`Surface`]);
    /// the first is the window it was made in.
    surfaces: Vec<Surface>,
    /// The surface being drawn: its window's (set as a frame starts).
    drawing: usize,
    /// The window the chat last had the keyboard in: what the person does in the chat,
    /// they do there, and that window's host acts on what the chat asks of it.
    acting: Option<gpui_kit::AnyWindowHandle>,
    /// The message being written: one for every window the chat is drawn in, which each field
    /// follows ("the draft typed in one is the draft in the other").
    draft: String,
    /// Lines the person opened or closed (otherwise each kind has a default), and long
    /// messages opened with Show more (they start folded).
    toggled: HashMap<EntryId, bool>,
    /// Permission requests whose detail the person folded away (by request
    /// id): the question and its buttons stay.
    asked_folded: HashSet<String>,
    /// The agent's questions that wait for the person, by request.
    asked: HashMap<String, question::Asked>,
    /// Steps that were closed a moment ago (`true`: a run of them), which still fold away.
    closing: HashMap<(EntryId, bool), Instant>,
    /// What goes with the next message.
    attachments: Vec<Attachment>,
    /// Syntax colors of the diffs and commands shown so far, by what they say
    /// (the file and the lines): each is parsed once, not on every frame.
    diff_syntax: HashMap<u64, Rc<DiffSyntax>>,
    /// The languages whose code has no colors yet.
    new_languages: colors::NewLanguages,
    /// The pictures the agent made, ready to draw.
    pictures: pictures::Pictures,
    /// What the reader opened inside the Workflow blocks.
    workflows: workflow::Opened,
    /// Draws the chat again when the times it shows are a second behind.
    clock: glint_ui::Clock,
    /// The runs of steps the reader opened or closed, by their first step
    /// (they start folded).
    groups: HashMap<EntryId, bool>,
    /// The thread as drawn: what each row of the list is.
    rows: Vec<Row>,
    /// Where the thread's changes stood when the rows were last brought up to date: the next sync
    /// looks only at the entries changed since.
    synced: ChangeMark,
    /// What syncing the thread did, for the tests of long chats.
    sync_stats: SyncStats,
    /// What the tab was last told: the title and the activity.
    shown_tab: (Option<String>, Activity),
    /// The chat was running last time it was synced.
    was_running: bool,
    /// When the chat stops waiting for Claude Code to go on after a workflow, as asked of the
    /// session's signal.
    settles_at: Option<Instant>,
    /// A turn ended while the chat was out of sight (its tab shows a dot until
    /// it is seen).
    unseen: bool,
    /// A dictation going on.
    recording: Option<Recording>,
    /// The field's slash-command list (see [`slash`]): the row ↑↓ reached,
    /// and the text Esc closed the list for (it opens again as the text changes).
    slash_selected: usize,
    slash_closed: Option<String>,
    skill_list: skills::SkillList,
    /// How a dictation records (the microphone; a stand-in in tests).
    recorder: StartRecorder,
    /// Whether there is anything to record with: the system's recognizer
    /// (macOS only so far) or a stand-in. Without one the microphone is not
    /// shown and the command does nothing.
    can_dictate: bool,
    /// The languages dictation offers, once asked.
    languages: Option<Vec<Language>>,
    /// The code block colorer for the theme it was made for (one `Arc`, so
    /// code blocks keep their colors from frame to frame).
    code_highlighter: Option<(Hsla, CodeHighlighter)>,
    /// Why the last dictation stopped short, until the next one.
    dictation_note: Option<SharedString>,
    /// A conversation coming back after a restart, read in the background.
    _restore: Option<Task<()>>,
    /// The session of that conversation, until it is read back: the chat is that
    /// session's already (a window that asks for it finds this chat, not a second one),
    /// and it is no new chat meanwhile.
    resuming: Option<String>,
    /// When the conversation read back last changed, as the list it was opened from said (`None`:
    /// not known, as for a chat back in its tab as the app starts). An ACP chat's text is kept with
    /// it: reading a chat back is no change of it.
    changed: Option<std::time::SystemTime>,
    /// The chat's own name, in place of the first thing asked: given in the Agents window's
    /// list, or the name its row had when it was opened there. It is kept with the chat's
    /// state, so ⇧⌘T and a restart bring it back.
    custom_title: Option<String>,
    /// Following the agent through its files.
    follow: follow::Follow,
    /// A past chat being read back from its agent (Codex, Cursor): the empty
    /// chat says so meanwhile.
    opening: Option<Agent>,
    sign_in: SignIn,
    /// The agents whose CLI was looked for and not found: a card offers to
    /// install it.
    missing: Vec<Agent>,
    /// What looking for a CLI found, from the background (see
    /// [`AgentView::check_installed`]): the agent, the path that was
    /// configured for it then, and whether it was found.
    looked: Arc<std::sync::Mutex<Vec<(Agent, String, bool)>>>,
    /// How many of those searches are still going. Before the first one ends,
    /// no agent is known to be missing.
    searching: Arc<std::sync::atomic::AtomicUsize>,
    /// Messages that waited for an agent no longer picked, to put back in
    /// the field (it needs the window, which the next frame has).
    pub(super) draft_back: Option<String>,
    /// The list of agents as the cards last looked at it.
    listed_last: Vec<agents::AgentInfo>,
    /// What each added agent lacks as far as the disk says (a blank chat's
    /// cards say it in place of the model).
    lacking: HashMap<Agent, Missing>,
    /// What looking at the added agents found, from the background (see
    /// [`AgentView::check_added`]).
    lacked: Lacked,
    /// Getting the chat's added agent ready (see [`ready`]).
    ready: ready::Readiness,
    /// Whether the folder lets an ACP agent start, and what waits for it.
    trust: trust::FolderTrust,
    /// The chat's MCP servers: its switches, its project's servers, its cards.
    mcp: mcp_chat::ChatMcp,
    /// Signing in to the chat's added agent (see [`sign_in`]).
    acp_sign_in: sign_in::AcpSignIn,
    /// The chat builds a task whose builder finished, as the host set it: the line above the field
    /// says that the agent stopped.
    task_finished: bool,
    /// What is done before a message goes to the agent ([`AgentView::set_before_message`]).
    before_message: Option<BeforeMessage>,
    /// The chat's git worktree, or where a blank chat will work (see [`worktree`]).
    worktree: worktree::WorktreeChat,
    /// The other machine a blank chat goes to (see [`machine_chat`]).
    machine: machine_chat::MachineChat,
    /// The worktree's setup and cleanup commands.
    setup: setup::SetupChat,
    /// One request to several agents.
    runs: runs::RunsChat,
    /// What the Preview menu knows of the chat's folder.
    launch: preview::Launch,
    /// Find Issues: the request waiting for its turn's end, and the findings the chat's cards show.
    findings: findings_card::ChatFindings,
    /// Going back to a message, editing one, and forking the chat.
    rewind: rewind::ChatRewind,
    /// Where the chat went on from, or in.
    handoff: handoff::ChatHandoff,
    /// The plan's limits and the context's fill: the popover, Retry at the reset, the "nearly full"
    /// line.
    usage: usage::ChatUsage,
    /// Moving on to the next profile when a limit runs out.
    switch: switch::ChatSwitch,
    /// The questions asked beside the chat, as its panel shows them.
    side: side::ChatSide,
    /// The goal over the field, as it is drawn.
    goal: goal::ChatGoal,
    /// The chats its agent started, and the chat that started it.
    children: children::ChatChildren,
    /// A terminal chat's terminal and how its program stands.
    terminal: Option<terminal_chat::TerminalChat>,
    /// How terminal chats run: the person's settings.
    terminal_options: terminal_chat::TerminalOptions,
    /// A blank chat shows the Terminal list under its cards.
    terminal_list: bool,
    _pump: Task<()>,
    _sign_in_pump: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// What `claude auth status` answers in place of the CLI, while set (see [`stand_in_auth`]).
static AUTH_STAND_IN: std::sync::Mutex<Option<AuthStatus>> = std::sync::Mutex::new(None);

/// Makes every chat take `status` as what `claude auth status` says, without running the
/// CLI; `None` asks the CLI again. Screenshots use it: the machine's own `claude`, its
/// account and how long it takes to answer do not change what a scene shows.
pub fn stand_in_auth(status: Option<AuthStatus>) {
    *AUTH_STAND_IN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
}

impl SignIn {
    /// Asks the CLI who is signed in (it takes a moment to start, so off the UI
    /// thread); the answer arrives through the signal. An earlier asking that
    /// answers after this one is old news ([`newest`]).
    fn ask_status(&mut self, program: &str, profile: Option<&glint_agent::Profile>) {
        let stand_in = AUTH_STAND_IN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(status) = stand_in {
            self.status.ask().give(status);
            self.signal.notify();
            return;
        }
        let (answer, signal, program) =
            (self.status.ask(), self.signal.clone(), program.to_string());
        // The account of the chat's profile.
        let profile = profile.cloned();
        std::thread::spawn(move || {
            if let Some(status) = auth::status_as(&program, profile.as_ref()) {
                answer.give(status);
                signal.notify();
            }
        });
    }
}

/// Signing in to Claude Code from the chat.
struct SignIn {
    /// Wakes the UI for sign-in news.
    signal: std::sync::Arc<Signal>,
    /// What `claude auth status` said, asked as the chat opened and again after a
    /// sign-in: the newest asking's answer, once it came.
    status: newest::Newest<AuthStatus>,
    /// The CLI has no credentials at all.
    signed_out: bool,
    /// The account pays per use (an API key or the Console), so a turn's cost
    /// is money; a Claude subscription only uses up its limits.
    api_billing: bool,
    /// The running `claude auth login`.
    login: Option<Login>,
    /// Codex's sign-in is under way (its server runs it).
    waiting: bool,
    /// The person asked to sign in to Codex with an API key: the field shows.
    key_entry: bool,
    /// The API key's field (masked; Codex keeps the key, Glint does not).
    key: Entity<InputState>,
    /// The sign-in page, to open it again.
    url: Option<String>,
    error: Option<SharedString>,
    /// The code the page shows when the browser can't return by itself.
    code: Entity<InputState>,
}

impl EventEmitter<AgentEvent> for AgentView {}

impl Focusable for AgentView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AgentView {
    /// A chat for the project at `root` (`None`: in the home folder), driving
    /// the CLI at `program` (empty: find `claude`).
    pub fn new(
        root: Option<PathBuf>,
        program: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // A chat with no folder works in the person's home folder, where a terminal opens,
        // not in Glint's own working folder (`/` from Finder or the Dock).
        let cwd = root
            .clone()
            .or_else(glint_tools::common::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut session = Session::new(&cwd, program);
        start_as_picked(&mut session, cx);
        // A new chat starts in the mode picked last (owner, 2026-12-17: Auto had to be
        // picked again in every chat).
        if let Some(mode) = last_mode(session.agent(), cx) {
            session.set_mode(mode);
        }
        // A chat on another machine goes on there without its window: what it is up to is kept.
        cx.on_release(|this, _| this.keep_there()).detach();
        // The folder's `.mcp.json` is read once the chat exists.
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            this.update(cx, |this, cx| this.refresh_mcp(cx)).ok();
        })
        .detach();
        let focus_handle = cx.focus_handle();
        let surface = Self::new_surface(&focus_handle, "", window, cx);
        let pump = Self::pump_task(&session, cx);
        let code = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(
                glint_ui::locale(cx),
                "Paste the code here if the page shows one"
            ))
        });
        let code_subscription =
            cx.subscribe_in(&code, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_sign_in_code(window, cx);
                }
            });
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "OpenAI API key"))
        });
        let key_subscription =
            cx.subscribe_in(&key, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_api_key(window, cx);
                }
            });
        let mut sign_in = SignIn {
            signal: Signal::new(),
            status: newest::Newest::default(),
            signed_out: false,
            api_billing: false,
            login: None,
            waiting: false,
            key_entry: false,
            key,
            url: None,
            error: None,
            code,
        };
        sign_in.ask_status(program, None);
        let sign_in_signal = sign_in.signal.clone();
        let sign_in_pump = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                sign_in_signal.wait().await;
                if this.update(cx, |view, cx| view.pump_sign_in(cx)).is_err() {
                    break;
                }
            }
        });
        // The chat is one of the app's live chats: the Agents window lists it, the title bar counts
        // it when it waits for the person.
        let registered = chats_list::register(cx);
        // Glint's own server knows it by a token of its own.
        let (children, children_subscriptions) = children::register(cx);
        // The app's dev servers changed (one started, answered, ended): the chat's chips and its
        // Preview menu say so.
        let servers = preview::dev_servers(cx);
        let servers_subscription = cx.observe(&servers, |_, _, cx| cx.notify());
        Self {
            focus_handle,
            focused_at: None,
            profile: None,
            model_before_profile: None,
            mode_asked: session.mode(),
            root,
            program: program.to_string(),
            codex_program: String::new(),
            cursor_program: String::new(),
            remover: trash::to_the_trash(),
            session,
            surfaces: vec![surface],
            drawing: 0,
            acting: None,
            draft: String::new(),
            toggled: HashMap::new(),
            asked_folded: HashSet::new(),
            asked: HashMap::new(),
            closing: HashMap::new(),
            attachments: Vec::new(),
            diff_syntax: HashMap::new(),
            new_languages: colors::NewLanguages::default(),
            pictures: pictures::Pictures::default(),
            workflows: workflow::Opened::default(),
            clock: glint_ui::Clock::default(),
            groups: HashMap::new(),
            rows: Vec::new(),
            synced: ChangeMark::default(),
            sync_stats: SyncStats::default(),
            shown_tab: (None, Activity::Idle),
            was_running: false,
            settles_at: None,
            unseen: false,
            missing: Vec::new(),
            looked: Arc::default(),
            searching: Arc::default(),
            draft_back: None,
            listed_last: agents::list(cx),
            lacking: HashMap::new(),
            lacked: Arc::default(),
            ready: ready::Readiness::default(),
            trust: trust::FolderTrust::default(),
            mcp: mcp_chat::ChatMcp::default(),
            acp_sign_in: sign_in::AcpSignIn::default(),
            task_finished: false,
            before_message: None,
            worktree: worktree::WorktreeChat::default(),
            machine: machine_chat::MachineChat::default(),
            setup: setup::SetupChat::default(),
            runs: runs::RunsChat::default(),
            launch: preview::Launch::default(),
            findings: findings_card::ChatFindings::default(),
            rewind: rewind::ChatRewind::default(),
            handoff: handoff::ChatHandoff::default(),
            recording: None,
            slash_selected: 0,
            slash_closed: None,
            skill_list: skills::SkillList::default(),
            recorder: Rc::new(|language: &str, wake: dictation::Wake| {
                Box::new(Dictation::start(language, wake)) as Box<dyn Recorder>
            }),
            can_dictate: dictation::is_supported(),
            languages: None,
            code_highlighter: None,
            dictation_note: None,
            _restore: None,
            resuming: None,
            changed: None,
            custom_title: None,
            follow: follow::Follow::default(),
            opening: None,
            sign_in,
            usage: usage::ChatUsage::default(),
            switch: switch::ChatSwitch::default(),
            side: side::ChatSide::default(),
            goal: goal::ChatGoal::default(),
            children,
            terminal: None,
            terminal_options: terminal_chat::TerminalOptions::default(),
            terminal_list: false,
            _pump: pump,
            _sign_in_pump: sign_in_pump,
            _subscriptions: [
                // Another chat brought new numbers for the plan's limits.
                cx.observe_global::<usage::UsageState>(|_, cx| cx.notify()),
                registered,
                servers_subscription,
                code_subscription,
                key_subscription,
                skills::register(cx),
                width::register(cx),
                // The list changed (an agent added or removed, a setting): the cards say again what
                // each one lacks. The person's MCP servers changed (the settings, a secret): the
                // chat hands them over again.
                cx.observe_global::<mcp::McpConfig>(|this, cx| this.refresh_mcp(cx)),
                // An answer about a project's servers, given in any chat or the window.
                cx.observe_global::<mcp::McpKept>(|this, cx| {
                    this.refresh_mcp_now(cx);
                    cx.notify();
                }),
                cx.observe_global::<agents::Agents>(|this, cx| {
                    // Set again at every settings change: what the cards
                    // lack is looked at again only when the agents changed.
                    let now = agents::list(cx);
                    if this.listed_last != now {
                        this.listed_last = now;
                        this.check_added(cx);
                    }
                    // `start_chat` names the agents and profiles there are.
                    this.refresh_mcp_now(cx);
                    cx.notify();
                }),
            ]
            .into_iter()
            .chain(children_subscriptions)
            .collect(),
        }
        .looking_for_its_agent(cx)
        .with_mcp(cx)
    }

    fn with_mcp(mut self, cx: &App) -> Self {
        self.refresh_mcp_now(cx);
        self
    }

    fn looking_for_its_agent(self, cx: &App) -> Self {
        self.check_installed();
        self.check_added(cx);
        self
    }

    // ----- the windows the chat is drawn in -----

    /// What the chat keeps for `window`: a field holding `draft`, and a list.
    fn new_surface(
        focus_handle: &FocusHandle,
        draft: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Surface {
        let hint = glint_l10n::tr!(glint_ui::locale(cx), "Ask the agent to change your code…");
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .auto_grow(1, 10)
                .placeholder(hint)
                .submit_on_enter(true);
            fill(&mut input, draft, window, cx);
            input
        });
        // Rows not laid out yet count at a typical row's height, so the scrollbar is sized for the
        // whole chat at once: a long past chat opens at its end with a thumb that stays put while
        // the rows above are measured.
        let chat = cx.weak_entity();
        let handle = window.window_handle();
        let scroller = cx.new(|cx| {
            MessageScrollerState::new(0, cx)
                .with_uniform_item_height(px(ROW_ESTIMATE))
                .with_ready_rows(move |row, cx| {
                    chat.upgrade()
                        .is_none_or(|chat| chat.read(cx).row_is_read(handle, row))
                })
        });
        let chat = cx.weak_entity();
        let relay = cx.new(|cx| Relay::new(chat, &input, window, cx));
        // When the chat last had the keyboard: the palette's chat commands act on the
        // chat last used when several are in sight and none has it.
        let focus = cx.on_focus_in(focus_handle, window, |this, window, _| {
            this.focused_at = Some(Instant::now());
            this.acting = Some(window.window_handle());
        });
        // A turn that ended out of sight is seen once a window that shows the chat comes
        // to the front: drawn again there, it is drawn in an active window.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            // A terminal chat's bell too.
            let bell = this.terminal.as_ref().is_some_and(|terminal| terminal.bell);
            if (this.unseen || bell) && window.is_window_active() {
                cx.notify();
            }
        });
        Surface {
            window: window.window_handle(),
            input,
            hint,
            scroller,
            press: Rc::default(),
            slash_scroll: ScrollHandle::new(),
            blank_scroll: ScrollHandle::new(),
            blank_below: Cell::new(false),
            cards_width: Rc::default(),
            menus_width: Rc::default(),
            row_widths: Rc::default(),
            messages: Rc::default(),
            replies: HashMap::new(),
            texts: HashMap::new(),
            unread: HashSet::new(),
            find: find::FindBar::default(),
            side: side::Panel::default(),
            goal: goal::Panel::default(),
            _relay: relay,
            _subscriptions: vec![focus, activation],
        }
    }

    /// The surface of `window`, made the first time the chat is drawn or used there: the
    /// field holds the draft, the list the thread, at its end.
    fn surface_of(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let handle = window.window_handle();
        if let Some(at) = self
            .surfaces
            .iter()
            .position(|surface| surface.window == handle)
        {
            return at;
        }
        let focus_handle = self.focus_handle.clone();
        let draft = self.draft.clone();
        let surface = Self::new_surface(&focus_handle, &draft, window, cx);
        let rows = self.rows.len();
        surface.scroller.update(cx, |scroller, cx| {
            scroller.reset(rows, cx);
            scroller.scroll_to_end(cx);
        });
        self.surfaces.push(surface);
        self.surfaces.len() - 1
    }

    /// What the empty field of the drawn surface says: a main chat changes no code itself, so its
    /// field does not ask for that. A chat becomes a main one after its first field was made, so
    /// this is looked at when it is drawn.
    fn hint_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let hint = if self.is_main_chat() {
            glint_l10n::tr!(locale, "Ask for anything in this project…")
        } else {
            glint_l10n::tr!(locale, "Ask the agent to change your code…")
        };
        let surface = &mut self.surfaces[self.drawing];
        if surface.hint != hint {
            surface.hint = hint;
            surface
                .input
                .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        }
    }

    /// What the empty field says where the chat was drawn last.
    pub fn field_hint(&self) -> &'static str {
        self.surfaces[self.drawing].hint
    }

    /// The surface being drawn (see [`AgentView::render`]).
    fn surface(&self) -> &Surface {
        &self.surfaces[self.drawing.min(self.surfaces.len().saturating_sub(1))]
    }

    /// Lets go of what the chat kept for windows that are closed. `drawing` is the window
    /// being drawn, which is kept: GPUI lists a window among the app's only once its first
    /// frame is drawn.
    fn forget_closed_windows(&mut self, drawing: gpui_kit::AnyWindowHandle, cx: &App) {
        let open = cx.windows();
        self.surfaces
            .retain(|surface| surface.window == drawing || open.contains(&surface.window));
    }

    /// Lets go of what the chat kept for `window`, which no longer shows it: its tab closed, or the
    /// Agents window let go of it. What the chat asks then goes to a window that still shows it.
    /// The last window's stays: the chat ends with it.
    pub fn leave_window(&mut self, window: gpui_kit::AnyWindowHandle, cx: &mut Context<Self>) {
        // Out of sight there, whatever else it keeps for that window (what a chat reads of GitHub
        // follows where it is in sight).
        self.set_in_sight_in(window, false, cx);
        let shown_there = self.surfaces.iter().any(|surface| surface.window == window);
        if !shown_there || self.surfaces.len() < 2 {
            return;
        }
        self.surfaces.retain(|surface| surface.window != window);
        if self.acting == Some(window) {
            self.acting = None;
        }
        cx.notify();
    }

    /// The chat is used in `window` (a command run on it there): what it asks next goes to
    /// that window's host.
    fn used_in(&mut self, window: &Window) {
        self.acting = Some(window.window_handle());
    }

    /// The windows the chat has been drawn or used in, and are still open (tests: one
    /// chat in a project window and the Agents window has two).
    pub fn windows(&self, cx: &App) -> Vec<gpui_kit::AnyWindowHandle> {
        let open = cx.windows();
        self.surfaces
            .iter()
            .map(|surface| surface.window)
            .filter(|window| open.contains(window))
            .collect()
    }

    /// The window whose host acts on what the chat asks ([`AgentEvent`]): the one the
    /// chat last had the keyboard in, else the first it is drawn in. A chat shown in a
    /// project window and in the Agents window asks once, of the window the person is in.
    pub fn acting_window(&self) -> Option<gpui_kit::AnyWindowHandle> {
        self.acting
            .filter(|acting| {
                self.surfaces
                    .iter()
                    .any(|surface| surface.window == *acting)
            })
            .or_else(|| self.surfaces.first().map(|surface| surface.window))
    }

    /// Runs `update` on the list of every window: the thread is the same in each.
    fn each_list(
        &self,
        cx: &mut Context<Self>,
        update: impl Fn(&mut MessageScrollerState, &mut Context<MessageScrollerState>),
    ) {
        for surface in &self.surfaces {
            surface
                .scroller
                .update(cx, |scroller, cx| update(scroller, cx));
        }
    }

    /// The field of `window` changed: its text is the draft, in every window.
    fn draft_changed(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if text == self.draft {
            return;
        }
        let was_empty = self.draft.trim().is_empty();
        self.draft = text;
        self.share_draft(Some(window.window_handle()), cx);
        self.prompt_changed(cx);
        // A new chat with something typed in it is listed: it has something to keep.
        if was_empty != self.draft.trim().is_empty() {
            self.check_tab(cx);
        }
    }

    /// Puts `text` in the message field of every window, as if typed (a new chat that
    /// takes the place of one in another folder takes what was typed there).
    pub fn set_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.put_draft(text, true, window, cx);
        self.check_tab(cx);
    }

    /// Puts the draft into the field of every window but `except` (the one it is in
    /// already). A field is set inside its own window, so after this update; by then the
    /// draft may have moved on, and the field takes it as it is then.
    fn share_draft(&mut self, except: Option<gpui_kit::AnyWindowHandle>, cx: &mut Context<Self>) {
        for surface in &self.surfaces {
            if Some(surface.window) == except || surface.input.read(cx).value() == self.draft {
                continue;
            }
            let (chat, handle, input) = (cx.weak_entity(), surface.window, surface.input.clone());
            cx.defer(move |cx| {
                let Some(text) = chat.upgrade().map(|chat| chat.read(cx).draft.clone()) else {
                    return;
                };
                // A window closed meanwhile has no field to set.
                handle
                    .update(cx, |_, window, cx| {
                        input.update(cx, |input, cx| fill(input, &text, window, cx))
                    })
                    .ok();
            });
        }
    }

    /// Puts `text` in the message field of every window. `typed`: as if typed, the caret
    /// after it (a field of lines puts the caret first after a new value); otherwise as
    /// a new value, as a dictation shows its words.
    fn put_draft(&mut self, text: &str, typed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.surface_of(window, cx);
        let input = self.surfaces[at].input.clone();
        input.update(cx, |input, cx| {
            if typed {
                fill(input, text, window, cx);
            } else {
                input.set_value(text.to_string(), window, cx);
            }
        });
        if self.draft != text {
            self.draft = text.to_string();
            // A message sent clears the field: the next "/" reads the skills again.
            self.skills_typed(cx);
            self.share_draft(Some(window.window_handle()), cx);
        }
    }

    /// Looks at what each added agent lacks as far as the disk says (no
    /// download, no registry asked), in the background: a blank chat's cards
    /// say it.
    pub fn check_added(&self, cx: &App) {
        let preparations: Vec<(Agent, agents::Preparation)> = agents::list(cx)
            .into_iter()
            .filter_map(|info| Some((info.agent, agents::preparation(info.agent, cx)?)))
            .collect();
        if preparations.is_empty() {
            return;
        }
        let (lacked, signal) = (self.lacked.clone(), self.sign_in.signal.clone());
        std::thread::spawn(move || {
            for (agent, preparation) in preparations {
                let status = preparation.status().err();
                lacked
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((agent, status));
                signal.notify();
            }
        });
    }

    /// What a blank chat's card says in place of `agent`'s model: what it
    /// lacks.
    pub fn card_label(&self, agent: Agent) -> Option<&'static str> {
        if self.is_missing(agent) {
            // It is on the machine the chat goes to that it has to be.
            return (!self.goes_there()).then_some("Not installed");
        }
        self.lacking.get(&agent).and_then(lacking_label)
    }

    // ----- installing -----

    /// Looks for the chat's agent on this machine, in the background (the
    /// search may ask the login shell). If its CLI is not found, a card
    /// offers to install it; found again, the card goes.
    pub fn check_installed(&self) {
        // Every agent: a blank chat's cards say which ones are not there.
        let programs: Vec<(Agent, String)> = Agent::ALL
            .into_iter()
            .map(|agent| (agent, self.program_for(agent).to_string()))
            .collect();
        let (looked, signal) = (self.looked.clone(), self.sign_in.signal.clone());
        self.searching
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Counts the search down when the thread ends, a panic included, so that
        // a failed search does not read as going on for good.
        let searching = SearchCount(self.searching.clone());
        std::thread::spawn(move || {
            for (agent, program) in programs {
                let found = glint_agent::process::find_agent(agent, &program).is_some();
                looked
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((agent, program, found));
                signal.notify();
            }
            // After the last answer is in `looked`, so that the search reads as
            // ended only once every answer can be applied.
            drop(searching);
            signal.notify();
        });
    }

    /// Whether a search for the agents' CLIs ([`Self::check_installed`]) is
    /// still going, or has answers that [`Self::pump_sign_in`] has not applied
    /// yet. [`Self::is_missing`] gives the last answer applied: before the first
    /// search has ended it says no for an agent that is not installed, and the
    /// cards show its model select.
    pub fn is_looking_for_clis(&self) -> bool {
        self.searching.load(std::sync::atomic::Ordering::SeqCst) > 0
            || !self
                .looked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    /// Whether `agent`'s CLI was looked for and not found.
    pub fn is_missing(&self, agent: Agent) -> bool {
        self.missing.contains(&agent)
    }

    /// Whether the chat offers to install its agent: its CLI was not found.
    pub fn offers_install(&self) -> bool {
        self.missing.contains(&self.session.agent()) && !self.runs_elsewhere()
    }

    /// Runs the command that installs the chat's agent in the terminal (the
    /// card's Run in Terminal; the host has the terminal).
    pub fn run_install_command(&mut self, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::RunInTerminal {
            command: self.session.agent().install_command().to_string(),
        });
    }

    /// Whether the chat offers to update its agent: the last turn was refused
    /// because the installed CLI is too old for the model.
    pub fn offers_update(&self) -> bool {
        // The command would update the one on this computer.
        self.session.thread().needs_update().is_some() && !self.runs_elsewhere()
    }

    /// Runs the command that updates the chat's agent in the terminal (the
    /// card's Update in Terminal; the host has the terminal).
    pub fn run_update_command(&mut self, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::RunInTerminal {
            command: self.session.agent().update_command().to_string(),
        });
    }

    /// Sends the message that was refused again, with the CLI as it is
    /// installed now (the card's Try Again, once the update is done).
    pub fn retry_after_update(&mut self, cx: &mut Context<Self>) {
        if self.session.retry_after_update(Instant::now()) {
            self.went_again(cx);
            self.sync(cx);
        }
    }

    /// The card for an agent too old for the model: which version is
    /// installed and which the model takes, the command that updates it (Copy,
    /// Update in Terminal) and Try Again.
    fn render_update(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let agent = self.session.agent();
        let why = match self.session.thread().needs_update() {
            Some(outdated) => format!(
                "{product} {have} is installed, and this model takes {need} or newer. Update \
                 it and try again, or pick another model. The chat uses the same {product} \
                 and the same account as before.",
                product = agent.product(),
                have = outdated.have,
                need = outdated.need,
            ),
            None => String::new(),
        };
        let command = agent.update_command();
        Card::new("agent-update")
            .debug_selector(|| "agent-update".into())
            .asks(t.accent.primary)
            .title(
                icon(IconName::Download, px(14.), t.accent.primary),
                format!("Update {}", agent.product()),
            )
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(why),
            )
            // The command, to copy.
            .child(glint_tools::ui::command_box(
                "agent-update-copy",
                "$",
                command,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new("agent-update-run")
                            .primary()
                            .small()
                            .icon(IconName::Terminal)
                            .label("Update in Terminal")
                            .on_click(cx.listener(|this, _, _, cx| this.run_update_command(cx))),
                    )
                    .child(
                        Button::new("agent-update-retry")
                            .outline()
                            .small()
                            .icon(IconName::RotateCcw)
                            .label("Try Again")
                            .says("Send the message again once the update is done")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_after_update(cx))),
                    ),
            )
            .into_any_element()
    }

    /// The card for an agent that is not installed: what is missing, the
    /// command that installs it (Copy, Run in Terminal), its makers' guide.
    fn render_install(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let agent = self.session.agent();
        let configured = self.program_for(agent).to_string();
        let why = if configured.trim().is_empty() {
            format!(
                "Glint runs the {} CLI installed on {}, with your own account. It is not installed yet.",
                agent.product(),
                glint_theme::platform(cx).this_computer()
            )
        } else {
            format!(
                "\"{configured}\" ({}) was not found.",
                agent.path_setting_name()
            )
        };
        let command = agent.install_command();
        Card::new("agent-install")
            .debug_selector(|| "agent-install".into())
            .asks(t.accent.primary)
            .title(
                icon(IconName::Download, px(14.), t.accent.primary),
                format!("Install {}", agent.product()),
            )
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(why),
            )
            // The command, to copy.
            .child(glint_tools::ui::command_box(
                "agent-install-copy",
                "$",
                command,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new("agent-install-guide")
                            .primary()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Install Guide")
                            .says(agent.install_url())
                            .on_click(
                                cx.listener(move |_, _, _, cx| cx.open_url(agent.install_url())),
                            ),
                    )
                    .child(
                        Button::new("agent-install-run")
                            .outline()
                            .small()
                            .label("Run in Terminal")
                            .says("Runs the command above in the terminal")
                            .on_click(cx.listener(|this, _, _, cx| this.run_install_command(cx))),
                    )
                    .child(
                        Button::new("agent-install-check")
                            .ghost()
                            .small()
                            .label("Check Again")
                            .on_click(cx.listener(|this, _, _, _| this.check_installed())),
                    ),
            )
            .into_any_element()
    }

    // ----- signing in -----

    /// The colour of the agent's name under the field: its brand's, or the text colour for an agent
    /// without one.
    pub fn name_color(&self, cx: &App) -> Hsla {
        let t = glint_theme::theme(cx);
        brand::agent_color(self.session.agent(), t.appearance, t.text.primary)
    }

    /// Shows Claude Code as signed out, as if `claude auth status` had said so
    /// (screenshots and tests; a chat asks the CLI by itself).
    pub fn show_signed_out(&mut self, cx: &mut Context<Self>) {
        self.sign_in.signed_out = true;
        cx.notify();
    }

    /// Whether the chat offers to sign in: the CLI has no credentials, the last
    /// turn failed for want of them, or a sign-in is under way.
    pub fn offers_sign_in(&self) -> bool {
        // Nobody knows yet whether it is signed in on the machine the chat goes to.
        if self.goes_there() || self.starts_there() {
            return false;
        }
        let signed_out = match self.session.agent() {
            // Asked of the one on this computer.
            Agent::Claude => self.sign_in.signed_out && !self.runs_elsewhere(),
            // Codex's server says, once it runs; an ACP agent, once it
            // refuses a session for want of a sign-in.
            Agent::Codex | Agent::Cursor | Agent::Added(_) => {
                self.session.signed_in() == Some(false)
            }
        };
        signed_out
            || self.is_signing_in()
            || self.acp_signing_in()
            || self.sign_in.error.is_some()
            || self.sign_in.key_entry
            || self.session.thread().needs_sign_in()
    }

    /// Whether a sign-in is under way (`claude auth login`, or Codex's).
    pub fn is_signing_in(&self) -> bool {
        self.sign_in.login.is_some() || self.sign_in.waiting
    }

    /// The sign-in card asks for an API key.
    fn enter_api_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in.key_entry = true;
        self.sign_in
            .key
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Starts signing in: the browser opens the sign-in page. Claude Code
    /// runs `claude auth login`, Cursor `cursor-agent login`; Codex's server
    /// signs in with ChatGPT (`method` is Claude's choice of account).
    pub fn start_sign_in(&mut self, method: LoginMethod, cx: &mut Context<Self>) {
        self.sign_in.error = None;
        self.sign_in.url = None;
        match self.session.agent() {
            // On the chat's machine, into the profile's folder there.
            Agent::Claude if let Some(remote) = self.session.remote() => {
                self.sign_in.login = Some(Login::start_there(
                    Agent::Claude,
                    remote,
                    method,
                    self.session.profile(),
                    self.sign_in.signal.clone(),
                ));
            }
            Agent::Claude => {
                // Into the chat's profile's folder.
                self.sign_in.login = Some(Login::start_as(
                    Agent::Claude,
                    &self.program,
                    method,
                    self.session.profile(),
                    self.sign_in.signal.clone(),
                ));
            }
            // Cursor's own command opens its page in the browser.
            Agent::Cursor => {
                self.sign_in.login = Some(Login::start_for(
                    Agent::Cursor,
                    &self.cursor_program,
                    method,
                    self.sign_in.signal.clone(),
                ));
            }
            Agent::Codex => {
                self.sign_in.waiting = true;
                self.session.sign_in();
            }
            // An added agent signs in by the methods it lists (see
            // `sign_in_with`).
            Agent::Added(_) => {}
        }
        cx.notify();
    }

    /// Gives up on the running sign-in.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        self.sign_in.login = None;
        if std::mem::take(&mut self.sign_in.waiting) {
            self.session.cancel_sign_in();
        }
        self.sign_in.url = None;
        cx.notify();
    }

    /// Signs in to Codex with an OpenAI API key instead of a ChatGPT account:
    /// the key goes to Codex's server, which keeps it with its credentials.
    pub fn sign_in_with_api_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let key = key.trim();
        if key.is_empty() || self.session.agent() != Agent::Codex {
            return;
        }
        self.sign_in.error = None;
        self.sign_in.url = None;
        self.sign_in.key_entry = false;
        self.sign_in.waiting = true;
        self.session.sign_in_with_api_key(key);
        cx.notify();
    }

    fn submit_api_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The field is masked: its value is dots, this is what was typed.
        let key = self.sign_in.key.read(cx).unmask_value().to_string();
        self.sign_in
            .key
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.sign_in_with_api_key(&key, cx);
    }

    /// Applies the news of Codex's sign-in (its server reports with the rest
    /// of what it says): the page to open, then how it went.
    fn pump_codex_sign_in(&mut self, cx: &mut Context<Self>) {
        for event in self.session.take_login_events() {
            match event {
                LoginEvent::Url(url) => {
                    // The server waits on a local address the page returns to.
                    cx.open_url(&url);
                    self.sign_in.url = Some(url);
                }
                // Its page comes back by itself.
                LoginEvent::Code(_) => {}
                LoginEvent::Succeeded => {
                    self.sign_in.waiting = false;
                    self.sign_in.url = None;
                    self.sign_in.error = None;
                    self.usage_signed_in(cx);
                    if self.session.thread().needs_sign_in() {
                        self.session.retry_after_sign_in(Instant::now());
                        self.went_again(cx);
                    }
                    self.side_signed_in(cx);
                }
                LoginEvent::Failed(error) => {
                    self.sign_in.waiting = false;
                    self.sign_in.url = None;
                    self.sign_in.error = Some(error.into());
                }
            }
        }
    }

    /// The sign-in page's address, once the CLI has printed it.
    pub fn sign_in_url(&self) -> Option<&str> {
        self.sign_in.url.as_deref()
    }

    /// Passes on the code the sign-in page shows (when the browser could not
    /// return by itself).
    pub fn enter_sign_in_code(&mut self, code: &str) {
        if let Some(login) = &self.sign_in.login {
            login.submit_code(code);
        }
    }

    fn submit_sign_in_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.sign_in.code.read(cx).value().to_string();
        self.enter_sign_in_code(&code);
        self.sign_in
            .code
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Applies sign-in news (it also happens by itself when there is some).
    pub fn pump_sign_in(&mut self, cx: &mut Context<Self>) {
        self.pump_ready(cx);
        self.pump_acp_sign_in();
        let lacked = std::mem::take(&mut *self.lacked.lock().unwrap_or_else(|e| e.into_inner()));
        for (agent, status) in lacked {
            match status {
                Some(missing) => self.lacking.insert(agent, missing),
                None => self.lacking.remove(&agent),
            };
        }
        let looked = std::mem::take(&mut *self.looked.lock().unwrap_or_else(|e| e.into_inner()));
        let mut restart = false;
        let mut appeared = false;
        for (agent, program, found) in looked {
            // An answer about a path that is no longer the one configured is
            // old news (a slow search that ended after a newer one).
            if program != self.program_for(agent) {
                continue;
            }
            let was_missing = self.missing.contains(&agent);
            self.missing.retain(|missing| *missing != agent);
            if !found {
                self.missing.push(agent);
            } else if was_missing && agent == self.session.agent() {
                appeared = true;
                // Installed since the chat tried it (Check Again): a fresh
                // start, without the note that it was not found.
                restart = self.holds_nothing();
            }
        }
        if restart {
            self.switch_agent(self.session.agent(), true, cx);
        }
        // A command typed while the agent counted as missing did not start it.
        if appeared && self.draft.starts_with('/') {
            self.list_commands();
        }
        if let Some(status) = self.sign_in.status.take() {
            self.sign_in.signed_out = !status.logged_in;
            // A switch on a limit passes over an account seen signed out.
            switch::note_signed_in(
                self.session.agent(),
                self.session.profile().map(|profile| profile.id.as_str()),
                status.logged_in,
                cx,
            );
            self.sign_in.api_billing = status.logged_in && status.method != "claude.ai";
        }
        let events = self
            .sign_in
            .login
            .as_ref()
            .map(Login::drain)
            .unwrap_or_default();
        for event in events {
            match event {
                LoginEvent::Url(url) => self.sign_in.url = Some(url),
                // Only Codex's sign-in on another machine has one, and no chat runs it.
                LoginEvent::Code(_) => {}
                LoginEvent::Succeeded => {
                    self.sign_in.login = None;
                    self.sign_in.url = None;
                    self.sign_in.error = None;
                    self.sign_in.signed_out = false;
                    self.usage_signed_in(cx);
                    // The account (and how it is billed) may have changed.
                    if self.session.agent() == Agent::Claude {
                        self.sign_in
                            .ask_status(&self.program, self.session.profile());
                    }
                    // The message that failed for want of a sign-in goes again.
                    if self.session.thread().needs_sign_in() {
                        self.session.retry_after_sign_in(Instant::now());
                        self.went_again(cx);
                        self.sync(cx);
                    }
                    self.side_signed_in(cx);
                }
                LoginEvent::Failed(error) => {
                    self.sign_in.login = None;
                    self.sign_in.error = Some(error.into());
                }
            }
        }
        cx.notify();
    }

    fn render_sign_in(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // An added agent signs in by the methods it lists.
        if matches!(self.session.agent(), Agent::Added(_)) {
            return self.render_acp_sign_in(cx);
        }
        let t = glint_theme::theme(cx).clone();
        let signing_in = self.is_signing_in();
        let expired = self.session.thread().needs_sign_in();
        let agent = self.session.agent();
        // Claude Code's page may show a code to paste; Codex's returns alone.
        let takes_code = agent == Agent::Claude;
        let card = Card::new("agent-claude-sign-in")
            .debug_selector(|| "agent-claude-sign-in".into())
            .asks(t.accent.primary)
            .title(
                icon(IconName::ShieldCheck, px(14.), t.accent.primary),
                div()
                    .debug_selector(|| "agent-sign-in-title".into())
                    .child(format!("Sign in to {}", agent.product())),
            );
        if signing_in {
            let url = self.sign_in.url.clone();
            return card
                .child(
                    ShimmerText::new("Waiting for you to finish in the browser…")
                        .text_color(t.text.muted),
                )
                .when(takes_code, |card| {
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.sign_in.code)),
                            )
                            .child(
                                Button::new("agent-sign-in-code")
                                    .outline()
                                    .small()
                                    .label("Submit")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_sign_in_code(window, cx)
                                    })),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(url, |row, url| {
                            row.child(
                                Button::new("agent-sign-in-open")
                                    .outline()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label("Open the Sign-in Page")
                                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                            )
                        })
                        .child(
                            Button::new("agent-sign-in-cancel")
                                .ghost()
                                .small()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_sign_in(cx))),
                        ),
                )
                .into_any_element();
        }
        let here = glint_theme::platform(cx).this_computer();
        let why = if expired {
            format!("Its session on {here} has expired or was revoked.")
        } else {
            format!("Nobody is signed in to {} on {here}.", agent.product())
        };
        card.child(
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(format!(
                    "{why} You sign in with your {} account in the browser; Glint never sees your password.",
                    agent.account()
                )),
        )
        .when_some(self.sign_in.error.clone(), |card, error| {
            card.child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.status.error)
                    .child(error),
            )
        })
        // An API key instead of the ChatGPT account: typed here, kept by Codex.
        .when(self.sign_in.key_entry, |card| {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.sign_in.key)),
                    )
                    .child(
                        Button::new("agent-sign-in-key-submit")
                            .outline()
                            .small()
                            .label("Use Key")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit_api_key(window, cx)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    Button::new("agent-sign-in")
                        .primary()
                        .small()
                        .label(if self.sign_in.error.is_some() {
                            "Try Again"
                        } else {
                            "Sign In"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_sign_in(LoginMethod::Claude, cx)
                        })),
                )
                // Without a key after all: a card a side question opened goes away.
                .when(self.sign_in.key_entry, |row| {
                    row.child(
                        Button::new("agent-sign-in-key-cancel")
                            .debug_selector(|| "agent-sign-in-key-cancel".into())
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sign_in.key_entry = false;
                                cx.notify();
                            })),
                    )
                })
                .when(agent == Agent::Codex && !self.sign_in.key_entry, |row| {
                    row.child(
                        Button::new("agent-sign-in-key")
                            .ghost()
                            .small()
                            .label("Use an API Key")
                            .says("Sign in with an OpenAI API key instead of a ChatGPT account")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.enter_api_key(window, cx)),
                            ),
                    )
                })
                .when(agent == Agent::Claude, |row| {
                    row.child(
                        Button::new("agent-sign-in-console")
                            .ghost()
                            .small()
                            .label("Use API Billing")
                            .says(
                                "Sign in with the Anthropic Console instead of a Claude subscription",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_sign_in(LoginMethod::Console, cx)
                            })),
                    )
                }),
        )
        .into_any_element()
    }

    /// Applies what the CLI reports whenever it wakes the UI, at most once a frame: what comes
    /// after a quiet frame shows at once, and what comes within the frame after a pump waits for
    /// the next, all of it applied and drawn together, as Zed reveals streamed text on a 16 ms
    /// tick. A fast stream sends hundreds of events a second. The wait is on the machine's clock,
    /// so a chat with no window in sight goes on too.
    fn pump_task(session: &Session, cx: &mut Context<Self>) -> Task<()> {
        let signal = session.signal();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut last: Option<Instant> = None;
            loop {
                signal.wait().await;
                if let Some(wait) = pump_wait(last, Instant::now()) {
                    signal.notify_after(wait);
                    continue;
                }
                if this.update(cx, |view, cx| view.pump(cx)).is_err() {
                    break;
                }
                last = Some(Instant::now());
            }
        })
    }

    /// Applies what the CLI has reported so far (it also happens by itself
    /// whenever the CLI wakes the UI).
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        // A chat whose workflow ended waits a moment for Claude Code to go on by itself; when it
        // does not, no message says so, and the chat is done all the same.
        let settled = self.was_running && !self.is_working();
        if self.session.pump(Instant::now()) || settled {
            self.sync_stats.pumps += 1;
            self.pump_mcp(cx);
            self.pump_codex_sign_in(cx);
            self.sync(cx);
            // A turn that ended well sends the next queued message.
            self.send_due(cx);
            self.share_usage(cx);
            // A turn that ended on a limit goes on with the next profile.
            self.pump_switch(cx);
            cx.notify();
        }
        // Claude Code's answer about putting its files back.
        if let Some(answer) = self.session.take_files_answer() {
            self.files_answered(answer, cx);
        }
    }

    /// Uses another Claude Code binary from the next chat on (empty: find
    /// `claude`).
    pub fn set_program(&mut self, program: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.program = program.to_string();
        if self.holds_nothing() && self.session.agent() == Agent::Claude {
            self.start_over(window, cx);
        }
        self.check_installed();
    }

    /// Uses another Codex binary from the next chat on (empty: find `codex`).
    pub fn set_codex_program(
        &mut self,
        program: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.codex_program = program.to_string();
        self.list_ahead(Agent::Codex, cx);
        if self.holds_nothing() && self.session.agent() == Agent::Codex {
            self.start_over(window, cx);
        }
        self.check_installed();
    }

    /// Uses another Cursor agent binary from the next chat on (empty: find
    /// `cursor-agent`).
    pub fn set_cursor_program(
        &mut self,
        program: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor_program = program.to_string();
        self.list_ahead(Agent::Cursor, cx);
        if self.holds_nothing() && self.session.agent() == Agent::Cursor {
            self.start_over(window, cx);
        }
        self.check_installed();
    }

    /// The agent a chat starts with (`glint.agent.defaultAgent`), taken while
    /// nothing has happened here. The agent starts with the first message.
    pub fn set_default_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        if agent != self.session.agent() && self.is_blank() {
            self.switch_agent(agent, false, cx);
        }
    }

    /// The binary configured for `agent`.
    fn program_for(&self, agent: Agent) -> &str {
        match agent {
            Agent::Claude => &self.program,
            Agent::Codex => &self.codex_program,
            Agent::Cursor => &self.cursor_program,
            // An added agent starts by the launch the chat finds for it.
            Agent::Added(_) => "",
        }
    }

    /// When the chat last had the keyboard (`None`: not yet).
    pub fn focused_at(&self) -> Option<Instant> {
        self.focused_at
    }

    /// The agent this chat talks to.
    pub fn agent(&self) -> Agent {
        // A terminal chat of a program Glint knows is that agent's.
        self.terminal
            .as_ref()
            .and_then(|terminal| terminal.agent)
            .unwrap_or_else(|| self.session.agent())
    }

    /// Talks to `agent` from here on, with its default profile. A chat with a conversation
    /// keeps its agent — the conversation is that agent's — so the other one gets a
    /// chat of its own beside this one (the host opens the tab).
    pub fn set_agent(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>) {
        if agent == self.session.agent() {
            return;
        }
        self.set_pick(agents::Pick::agent(agent), window, cx);
    }

    /// The agent and the profile this chat runs with.
    pub fn pick(&self) -> agents::Pick {
        agents::Pick {
            agent: self.session.agent(),
            profile: self.session.profile().cloned(),
        }
    }

    /// The profile this chat runs with; `None`: its agent's default profile.
    pub fn profile(&self) -> Option<&glint_agent::Profile> {
        self.session.profile()
    }

    /// Talks to `pick`'s agent with its profile from here on. A chat with a conversation keeps its
    /// agent and its account — the conversation is theirs — so another pick gets a chat of its own
    /// beside this one (the host opens the tab).
    pub fn set_pick(&mut self, pick: agents::Pick, window: &mut Window, cx: &mut Context<Self>) {
        if pick == self.pick() {
            return;
        }
        self.used_in(window);
        // A main chat goes on in the other agent, and is a main chat's agent's alone.
        if self.is_main_chat() && (!self.is_blank() || !main_chat::can_be_main(pick.agent)) {
            self.continue_in(pick.agent, window, cx);
            return;
        }
        // A note alone (the agent is not installed, say) is no conversation.
        if !self.is_blank() {
            cx.emit(AgentEvent::OpenChat {
                agent: Some(pick.agent),
                profile: pick.profile.map(|profile| profile.id),
                place: (self.place() == Place::Worktree).then_some(Place::Worktree),
            });
            return;
        }
        if pick.agent != self.session.agent() {
            self.switch_agent(pick.agent, true, cx);
        }
        self.take_profile(pick.profile, true, cx);
        self.focus_prompt(window, cx);
    }

    /// The profile a blank chat starts with (`glint.agent.defaultAgent` naming a profile,
    /// a role's profile, a restored chat's): its agent's, else it is not taken.
    pub fn set_default_pick(&mut self, pick: agents::Pick, cx: &mut Context<Self>) {
        if !self.is_blank() {
            return;
        }
        if pick.agent != self.session.agent() {
            self.switch_agent(pick.agent, false, cx);
        }
        self.take_profile(pick.profile, false, cx);
    }

    /// Runs the chat's agent with `profile`: its sessions start with the profile's folder, and a
    /// profile's model is the one the chat starts with. A profile of another agent is not taken.
    /// `prepare`: get the agent ready now (Codex says who is signed in).
    fn take_profile(
        &mut self,
        profile: Option<glint_agent::Profile>,
        prepare: bool,
        cx: &mut Context<Self>,
    ) {
        if profile
            .as_ref()
            .is_some_and(|profile| profile.agent != self.session.agent())
        {
            return;
        }
        if profile == self.profile && profile.as_ref() == self.session.profile() {
            return;
        }
        self.profile = profile.clone();
        let model = profile.as_ref().and_then(|profile| profile.model.clone());
        self.session.set_profile(profile);
        match model {
            Some(model) => {
                if self.model_before_profile.is_none() {
                    self.model_before_profile = Some(self.session.model().to_owned());
                }
                self.session.set_model(&model);
            }
            // A profile without a model of its own: the chat's own again.
            None => {
                if let Some(model) = self.model_before_profile.take() {
                    self.session.set_model(&model);
                }
            }
        }
        // Another account: what the chat knew of the sign-in was the other one's.
        if self.session.agent() == Agent::Claude {
            self.sign_in
                .ask_status(&self.program, self.session.profile());
        }
        self.sign_in.login = None;
        self.sign_in.waiting = false;
        self.sign_in.url = None;
        self.sign_in.error = None;
        self.forget_readiness(cx);
        if prepare {
            self.prepare_agent(cx);
        }
        self.check_installed();
        self.check_tab(cx);
        cx.notify();
    }

    /// A blank chat with `agent` in place of this one, in the same mode (the
    /// model and the effort are each agent's own: the ones picked last for
    /// it). `prepare`: get the agent ready now — Codex lists its models and
    /// says who is signed in — as the person is about to write; a chat coming
    /// back after a restart waits for its first message.
    fn switch_agent(&mut self, agent: Agent, prepare: bool, cx: &mut Context<Self>) {
        // A profile is one agent's account.
        if self
            .profile
            .as_ref()
            .is_some_and(|profile| profile.agent != agent)
        {
            self.profile = None;
        }
        let cwd = self.session.cwd().to_path_buf();
        let mut session = Session::with_agent(agent, &cwd, self.program_for(agent));
        // Its worktree, if it has one (a chat coming back after a restart).
        session.set_folder(&cwd, self.session.worktree().cloned());
        start_as_picked(&mut session, cx);
        self.sign_in.login = None;
        self.sign_in.waiting = false;
        self.sign_in.key_entry = false;
        self.sign_in.url = None;
        self.sign_in.error = None;
        self.forget_readiness(cx);
        self.forget_acp_sign_in();
        self.forget_trust_waits();
        let mode = self.asked_mode();
        self.replace_session(session, cx);
        self.run_in_mode(mode);
        // An ACP agent starts only in a trusted folder: whether this one is, is asked now,
        // so its card shows before anything is sent.
        self.check_trust(cx);
        if prepare {
            self.prepare_agent(cx);
        }
        self.check_installed();
        // An added agent: how it starts is found now (nothing downloads).
        if prepare {
            self.get_ready(cx);
        }
    }

    /// The session behind the chat.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// From now on the agent asks before every edit and command, whatever mode new chats start in:
    /// a fixer chat touches keys, accounts and installs. The person can still pick another mode in
    /// the chat.
    pub fn ask_before_acting(&mut self, cx: &mut Context<Self>) {
        self.run_in_mode(PermissionMode::Ask);
        cx.notify();
    }

    /// The row drawing the top-level entry `id` looks different for a reason the thread does not
    /// know (the chat's own state, such as a limit's card that moved on): it is measured again in
    /// every window. A sync measures again only rows whose entries changed.
    pub(super) fn remeasure_entry(&mut self, id: EntryId, cx: &mut Context<Self>) {
        let entries = self.session.thread().entries();
        let Some(index) = entries.iter().rposition(|entry| entry.id == id) else {
            return;
        };
        let Some(row) = self.rows.iter().rposition(|row| row_holds(row, index)) else {
            return;
        };
        self.each_list(cx, |scroller, cx| {
            scroller.remeasure_items(row..row + 1, cx);
        });
    }

    /// What syncing the thread did so far: how often it ran and what the last sync measured again.
    pub fn sync_stats(&self) -> &SyncStats {
        &self.sync_stats
    }

    /// The person trusted the chat's folder: its Claude Code takes the folder's own
    /// configuration from its next message on (see `Session::folder_trust_changed`), and an
    /// ACP agent that waited for the trust starts now, with what waited for it.
    pub fn folder_trust_changed(&mut self, cx: &mut Context<Self>) {
        self.session.folder_trust_changed();
        self.ask_trust_again(cx);
        // A worktree's setup that waited for the folder's trust runs now.
        self.setup_trust_changed(cx);
        // The Preview menu's rows start now.
        self.read_launch_json(cx);
        // A trusted folder's `.mcp.json` is read now: its servers ask for an answer.
        self.reread_project_servers(cx);
        cx.notify();
    }

    /// The project root.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The message being written: the text in the message field, the same in every
    /// window the chat is drawn in.
    pub fn draft(&self, _: &App) -> String {
        self.draft.clone()
    }

    /// Brings the thread view in line with the session: new rows, streamed text.
    fn sync(&mut self, cx: &mut Context<Self>) {
        // A fork that has a session of its own now is kept as a fork.
        self.keep_fork_once(cx);
        // The other runs of its group show how this one is doing.
        self.runs_changed(cx);
        self.sync_rows(cx);
        self.sync_side(cx);
        self.sync_goal();
        // A turn that ended is news until the chat is seen (see `render`). While a workflow of it
        // runs, the chat has not finished: Claude Code goes on by itself when the workflow ends.
        let running = self.is_working();
        self.look_when_settled();
        if self.was_running && !running {
            self.unseen = true;
            // A turn that could not start is how a missing CLI shows.
            self.check_installed();
            self.worktree_turn_ended(cx);
            self.changed = Some(std::time::SystemTime::now());
            self.keep_shown_text(cx);
            self.family_turn_ended();
        }
        self.was_running = running;
        // A Find Issues request's turn that ended gives its findings.
        self.sync_findings(cx);
        // Each window's open find bar finds in what changed.
        self.find_synced(cx);
        // The files of new steps open, while the chat follows its agent.
        self.follow_steps(cx);
        self.sync_there(cx);
        self.thread_changed(cx);
        self.check_tab(cx);
    }

    /// Has the chat looked at again once Claude Code can no longer be about to go on by itself
    /// after a workflow.
    fn look_when_settled(&mut self) {
        let until = self.session.thread().goes_on_until();
        if until == self.settles_at {
            return;
        }
        self.settles_at = until;
        if let Some(until) = until {
            let wait = until.saturating_duration_since(Instant::now());
            self.session
                .signal()
                .notify_after(wait + Duration::from_millis(1));
        }
    }

    /// Brings the rows, the replies drawn and the measured heights in line with the entries that
    /// changed since the last sync, and only those: a streamed word costs the same in a chat of ten
    /// entries as in one of a thousand.
    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        let thread = self.session.thread();
        let changed = thread.changed_since(self.synced);
        self.synced = thread.change_mark();
        let entries = thread.entries();
        self.sync_stats.syncs += 1;
        // Streamed replies grow: push the new text into views already drawn, in every
        // window.
        fn visit<'a>(
            entries: &'a [Entry],
            out: &mut Vec<(EntryId, &'a str)>,
            shown: &HashMap<EntryId, Reply>,
        ) {
            for entry in entries {
                match &entry.kind {
                    EntryKind::Text { text, .. } => {
                        if shown
                            .get(&entry.id)
                            .is_some_and(|reply| reply.len != text.len())
                        {
                            out.push((entry.id, text));
                        }
                    }
                    EntryKind::Tool(tool) => visit(&tool.children, out, shown),
                    _ => {}
                }
            }
        }
        let mut grown = Vec::new();
        for surface in &mut self.surfaces {
            grown.clear();
            match &changed {
                Changed::All => visit(entries, &mut grown, &surface.replies),
                Changed::Entries(indices) => {
                    for &at in indices {
                        if let Some(entry) = entries.get(at) {
                            visit(std::slice::from_ref(entry), &mut grown, &surface.replies);
                        }
                    }
                }
            }
            for (id, text) in &grown {
                if let Some(reply) = surface.replies.get_mut(id) {
                    reply.set_text(text, cx);
                }
            }
        }
        let old = std::mem::take(&mut self.rows);
        let update = match &changed {
            Changed::All => None,
            Changed::Entries(indices) => rows_after(&old, entries, indices),
        };
        let RowsUpdate {
            rows,
            kept,
            changed: changed_rows,
        } = update.unwrap_or_else(|| {
            // Anything may have changed: the rows are made again, and those still the same keep
            // their places; the last few, which a change most likely touched, are measured again.
            let rows = rows_of(entries);
            let kept = old
                .iter()
                .zip(&rows)
                .take_while(|(old, new)| old == new)
                .count();
            // Of the kept rows, those holding a changed entry, when the thread named them.
            let named: Vec<usize> = match &changed {
                Changed::Entries(indices) => (0..kept)
                    .filter(|&row| indices.iter().any(|&index| row_holds(&rows[row], index)))
                    .collect(),
                Changed::All => Vec::new(),
            };
            let changed = (kept.saturating_sub(8)..kept).chain(named).collect();
            RowsUpdate {
                rows,
                kept,
                changed,
            }
        });
        // The rows from `kept` on are new or different: they replace the old ones, which
        // lays them out afresh. Of the rows kept, those whose entries changed are measured
        // again, and the last, whose look follows the turn (its steps say what runs now).
        let count = rows.len();
        let last = count.checked_sub(1).filter(|last| *last < kept);
        let mut remeasure: Vec<usize> = changed_rows;
        remeasure.extend(last);
        remeasure.sort_unstable();
        remeasure.dedup();
        let (old_count, added) = (old.len(), count - kept);
        self.rows = rows;
        self.sync_stats.remeasured = remeasure.clone();
        self.sync_stats.rows = count;
        self.each_list(cx, |scroller, cx| {
            if scroller.item_count() != old_count {
                // A list out of step with the rows starts over.
                scroller.reset(count, cx);
                return;
            }
            if kept < old_count || added > 0 {
                scroller.splice(kept..old_count, added, cx);
            }
            for &row in &remeasure {
                scroller.remeasure_items(row..row + 1, cx);
            }
        });
    }

    /// The folder the trace's paths are named against: the chat's worktree, or the project ("Edited
    /// lib.rs" is the worktree's lib.rs). On another machine that is its folder there.
    fn trace_root(&self) -> Option<&Path> {
        let there = self.session.there().map(|there| &there.cwd);
        let there = there.or_else(|| self.session.remote().map(|remote| &remote.cwd));
        if let Some(folder) = there {
            return Some(Path::new(folder));
        }
        match &self.worktree.worktree {
            Some(worktree) => Some(worktree.cwd.as_path()),
            None => self.root.as_deref(),
        }
    }

    /// Tells the tab when the chat's title or activity changed.
    fn check_tab(&mut self, cx: &mut Context<Self>) {
        let tab = (self.title(), self.activity());
        if tab != self.shown_tab {
            self.shown_tab = tab;
            cx.emit(AgentEvent::TitleChanged);
        }
        // The Agents window's list and the title bar's count read it too; they hear of it only when
        // what they show changed.
        let snapshot = chats_list::Snapshot::of(self, cx);
        chats_list::changed(cx.entity_id(), snapshot, cx);
    }

    /// What the chat's tab tells about it.
    pub fn activity(&self) -> Activity {
        // A terminal chat's is its program's.
        if let Some(activity) = self.terminal_activity() {
            return activity;
        }
        let thread = self.session.thread();
        if self.is_working() || self.starts_there() {
            // A workflow's agent may ask when no turn runs.
            if thread.awaits_decision() {
                Activity::Waiting
            } else {
                Activity::Working
            }
        } else if self.unseen {
            Activity::Finished
        } else {
            Activity::Idle
        }
    }

    /// Whether quitting Glint would cut the chat's work short: a turn runs, waiting for the person
    /// or not, its worktree is being set up for the first message, or a terminal chat's program
    /// prints. Claude Code in a session on a paired computer goes on there and is taken up at the
    /// next start, so its chat is not one; the other agents start over there, and are.
    pub fn stops_with_glint(&self) -> bool {
        if self.is_terminal() {
            return self.terminal_printing();
        }
        let goes_on = self.session.agent() == Agent::Claude
            && self.remote().is_some_and(|remote| remote.session.is_some());
        self.setup_running() || self.starts_there() || (self.is_working() && !goes_on)
    }

    /// The first message the person sent in the chat, whole (`None` while there is none): Make Task
    /// from Chat takes it as the task's description.
    pub fn first_message(&self) -> Option<String> {
        self.session
            .thread()
            .entries()
            .iter()
            .find_map(|entry| match &entry.kind {
                glint_agent::thread::EntryKind::User { text, .. } if !text.trim().is_empty() => {
                    letters::said(text).map(|text| text.trim().to_string())
                }
                _ => None,
            })
    }

    /// The person's messages and the agent's replies, oldest first, without tools or thinking: what
    /// Make Task from Chat turns into a task.
    pub fn messages(&self) -> Vec<String> {
        self.session
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                glint_agent::thread::EntryKind::User { text, .. } if !text.trim().is_empty() => {
                    letters::said(text).map(|text| text.trim().to_string())
                }
                glint_agent::thread::EntryKind::Text { text, .. } if !text.trim().is_empty() => {
                    Some(text.trim().to_string())
                }
                _ => None,
            })
            .collect()
    }

    /// The chat's title: its first message (`None` while it has none).
    pub fn title(&self) -> Option<String> {
        if self.is_main_chat() {
            return Some(main_chat::TITLE.to_owned());
        }
        self.custom_title
            .clone()
            .or_else(|| self.terminal_title())
            .or_else(|| self.session.thread().title().map(str::to_string))
    }

    /// The chat's session was renamed (the Agents window's row menu): its tab and row say
    /// so at once. The agent keeps the name for the chat's next start.
    pub fn show_renamed(&mut self, title: &str, cx: &mut Context<Self>) {
        self.custom_title = Some(title.to_string());
        // A fork keeps its new name with it.
        self.keep_fork_once(cx);
        self.check_tab(cx);
        cx.notify();
    }

    /// This chat as Past Chats would list it, once it has a session: what renaming it or
    /// moving it to the Trash acts on. A Claude Code chat's transcript is where Claude Code
    /// keeps it for the folder the chat works in.
    pub fn summary(&self) -> Option<SessionSummary> {
        if self.works_there() {
            return self.summary_there();
        }
        let id = self.known_session()?.to_string();
        let agent = self.session.agent();
        let folder = self.session.cwd().to_path_buf();
        let path = match agent {
            // The transcript is in the chat's profile's folder.
            Agent::Claude => history::project_dir_of(self.session.profile(), &folder)?
                .join(format!("{id}.jsonl")),
            Agent::Codex | Agent::Cursor | Agent::Added(_) => std::path::PathBuf::new(),
        };
        Some(SessionSummary {
            id,
            title: self.title().unwrap_or_default(),
            modified: std::time::SystemTime::now(),
            path,
            agent,
            folder,
            branch: self.chat_worktree().map(|worktree| worktree.branch.clone()),
            profile: self.session.profile().map(|profile| profile.id.clone()),
            machine: None,
        })
    }

    /// Why the chat cannot go to the Trash now, if it cannot: its agent is working in it, or
    /// its worktree, which goes with it, is being merged, pushed or removed.
    pub fn trash_blocked(&self) -> Option<String> {
        // Words the Agents window draws in the interface's language: fixed ones.
        // One whose machine does not answer goes from here all the same, and leaves its folder there.
        let works = self.is_working() || self.messages_wait();
        if works && self.machine_silent().is_none() {
            return Some(glint_l10n::en!("The agent is working in this chat.").to_owned());
        }
        if self.worktree.ended.is_some() {
            return None;
        }
        self.worktree_in_use().or_else(|| {
            self.worktree
                .pull
                .running()
                .then(|| glint_l10n::en!("A push to GitHub is running.").to_owned())
        })
    }

    /// Nothing has happened in this chat yet: a new chat or a past one goes
    /// here instead of into a tab of its own.
    pub fn is_blank(&self) -> bool {
        // A chat that has its worktree, or is making it, works there already: its agent is fixed
        // and no other chat moves into it, even while its first message waits for the agent. A past
        // chat waiting for the folder's trust holds this one too, and so does a conversation being
        // read back after a restart. A chat carried over from another holds that one's history.
        self.holds_nothing()
            && !self.has_worktree()
            && !self.reopen_pending()
            && self.resuming.is_none()
            && self.handoff.from.is_none()
    }

    /// Shows or takes away the line of a finished task: the host sets it on the build chat of a
    /// task whose builder finished, and takes it away once the task moves or the chat works again.
    pub fn set_task_finished(&mut self, finished: bool, cx: &mut Context<Self>) {
        if self.task_finished != finished {
            self.task_finished = finished;
            cx.notify();
        }
    }

    /// The agent's session this chat is: the one it talks in, the one it reads back after a
    /// restart until that is read, or the one it waits for the folder's trust to reopen.
    ///
    /// A chat on another machine is its record's: the agent there may go on in another session.
    pub fn known_session(&self) -> Option<&str> {
        if let Some(record) = self.session.record() {
            return Some(record.id());
        }
        self.session
            .session_id()
            .or(self.resuming.as_deref())
            .or_else(|| self.reopen_waiting(self.session.agent()))
    }

    /// Blank, with nothing typed or attached in it either: a new chat that can go without losing
    /// anything.
    pub fn is_untouched(&self) -> bool {
        self.is_blank() && self.draft.trim().is_empty() && self.attachments.is_empty()
    }

    /// Whether the chat holds no conversation yet: nothing, or only notes —
    /// its agent could not be started (not installed, say), or turned down a
    /// mode. Such a chat keeps its agent cards, so another agent can be
    /// picked, and a new chat opens in it.
    fn holds_nothing(&self) -> bool {
        let thread = self.session.thread();
        // A terminal chat holds its program.
        self.terminal.is_none()
            && !thread.is_running()
            && thread
                .entries()
                .iter()
                .all(|entry| matches!(entry.kind, EntryKind::Notice { .. }))
    }

    /// How this chat runs (a chat opened from it starts with the same).
    pub fn preferences(&self) -> ChatPreferences {
        ChatPreferences {
            agent: self.session.agent(),
            mode: self.asked_mode(),
            model: self.session.model().to_string(),
            effort: self.session.effort().map(str::to_string),
            fast: self.session.fast_choice(),
            ultracode: self.session.ultracode_choice(),
        }
    }

    /// Runs this chat as `preferences` say. The agent is taken while the chat
    /// is blank; the model and the effort only by the agent they are for.
    pub fn set_preferences(&mut self, preferences: &ChatPreferences, cx: &mut Context<Self>) {
        if preferences.agent != self.session.agent() && self.is_blank() {
            self.switch_agent(preferences.agent, true, cx);
        }
        self.run_in_mode(preferences.mode);
        if preferences.agent == self.session.agent() {
            self.session.set_model(&preferences.model);
            self.session.set_effort(preferences.effort.as_deref());
            self.session.set_fast_choice(preferences.fast);
            self.session.set_ultracode_choice(preferences.ultracode);
        }
        cx.notify();
    }

    // ----- what the person does -----

    /// Sends the field's text.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Enter while dictating ends the dictation; the next one sends.
        if self.recording.is_some() {
            self.finish_dictation(window, cx);
            return;
        }
        // What this window's field holds: what the person sees as they press Enter.
        let at = self.surface_of(window, cx);
        let text = self.surfaces[at].input.read(cx).value().trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.kept_from_machine(cx)
            || self.lacks_attached()
            || self.kept_in_field(&text, window, cx)
        {
            return;
        }
        chats_list::wrote(cx.entity_id(), cx);
        self.put_draft("", false, window, cx);
        // While a turn runs it is queued, or steered into the turn.
        if self.follow_up(&text, false, cx) {
            return;
        }
        self.send(&text, cx);
    }

    /// Sends `text` as the person's message, with what is attached.
    pub fn send(&mut self, text: &str, cx: &mut Context<Self>) {
        // `auto` writes the next commit message with this chat's agent, when the person used it:
        // not for what another chat wrote.
        if !letters::is_letter(text) {
            glint_git_ui::git::write_message::chat_used(self.agent(), cx);
        }
        self.send_now(text, cx);
        // A Find Issues request went into the thread, waits, or went nowhere.
        self.request_went(text, cx);
    }

    fn send_now(&mut self, text: &str, cx: &mut Context<Self>) {
        self.family_goes_on();
        // While the chat moves to the next profile, a message waits for the move instead of going
        // to the spent one.
        if self.hold_while_moving(text) {
            cx.notify();
            return;
        }
        // A message waiting for the plan's reset no longer goes.
        self.cancel_retry();
        // A new chat on a profile known to be spent starts on the next one.
        self.start_off_spent(cx);
        // A chat whose worktree was removed, or is gone, is there to read: its agent would work in
        // a folder that is not there, or in the project.
        if self.worktree_ended().is_some() {
            return;
        }
        // The files are being put back to a message gone back to: this one goes back to the field,
        // with what is attached, to be sent once they are.
        if !self.sending_moves_on() {
            self.back_to_field(text, cx);
            cx.notify();
            return;
        }
        // On another machine a command waits for the agent there, as a message does.
        let for_there = self.goes_there() || self.starts_there();
        if !for_there && self.run_without_a_turn(text, cx) {
            return;
        }
        let attachments = self.take_attachments_for(text);
        // A Worktree chat's first message: its worktree is made first.
        if self.send_in_worktree(text, attachments.clone(), cx) {
            return;
        }
        // An added agent not ready yet: the message waits for it.
        if self.hold_message(text, attachments.clone(), cx) {
            return;
        }
        // A worktree chat's message goes once Glint took a snapshot of the worktree, which going
        // back to the message puts back.
        if self.snapshot_first(text, &attachments, cx) {
            return;
        }
        // What a main chat was not woken with goes with the person's words.
        let with_results = self.with_what_waits(text, cx);
        let text = with_results.as_deref().unwrap_or(text);
        self.name_review_source();
        self.session.send(text, &attachments, Instant::now());
        // The project's `.mcp.json` may have changed since it was read: a changed entry asks again,
        // and the agent gets the list as read now.
        self.reread_project_servers(cx);
        self.sync(cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
    }

    /// Sends `text` as the person's message, leaving what is attached in the field for their own
    /// next one (comments on changed lines).
    pub fn send_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let attached = std::mem::take(&mut self.attachments);
        self.send(text, cx);
        self.attachments = attached;
        cx.notify();
    }

    // ----- the Claude app's next-step box -----

    /// The Claude app's next-step box, as a card: the recap, the question and
    /// its answers as buttons. Only the last box of a chat, not yet answered,
    /// takes a click: its answer is sent as the person's message.
    fn render_next_step(
        &mut self,
        id: EntryId,
        step: &agent_tools::NextStep,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let thread = self.session.thread();
        let entries = thread.entries();
        let answered = entries
            .iter()
            .position(|entry| entry.id == id)
            .is_some_and(|at| {
                entries[at + 1..]
                    .iter()
                    .any(|entry| matches!(entry.kind, EntryKind::User { .. }))
            });
        let open = !answered && !thread.is_running() && self.worktree_ended().is_none();
        let buttons: Vec<AnyElement> = step
            .replies
            .iter()
            .enumerate()
            .map(|(index, reply)| {
                let button = Button::new(("agent-next-step", index))
                    .outline()
                    .small()
                    .label(SharedString::from(reply.clone()));
                let button = if index == 0 {
                    button.primary()
                } else {
                    button.outline()
                };
                let reply = reply.clone();
                div()
                    .debug_selector(move || format!("agent-next-step-reply-{index}"))
                    .child(button.on_click(cx.listener(move |this, _, _, cx| {
                        chats_list::wrote(cx.entity_id(), cx);
                        this.send(&reply, cx)
                    })))
                    .into_any_element()
            })
            .collect();
        Card::new(("agent-next-step-card", id.0))
            .debug_selector(move || format!("agent-next-step-{}", id.0))
            .gap(px(10.))
            .when(!step.recap.is_empty(), |card| {
                card.child(
                    div()
                        .text_color(t.text.muted)
                        .child(SharedString::from(step.recap.clone())),
                )
            })
            .child(
                div()
                    .text_color(t.text.primary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(step.ask.clone())),
            )
            .when(open, |card| card.actions(buttons))
            .into_any_element()
    }

    // ----- replies -----

    /// A Markdown view of a reply, its text in `foreground`: code blocks in
    /// the editor's syntax colors, with their language, ▶ (shell) and Copy in
    /// the corner.
    fn markdown(&mut self, view: TextView, foreground: Hsla, cx: &mut Context<Self>) -> TextView {
        let t = glint_theme::theme(cx).clone();
        // A new theme, new colors.
        let stale = self
            .code_highlighter
            .as_ref()
            .is_none_or(|(keyword, _)| *keyword != t.syntax.keyword);
        if stale {
            let highlighter = colors::block_highlighter(&self.new_languages, t.clone());
            self.code_highlighter = Some((t.syntax.keyword, highlighter));
        }
        let highlighter = self
            .code_highlighter
            .as_ref()
            .map(|(_, highlighter)| highlighter.clone());
        let chat = cx.entity().downgrade();
        let buttons = code_block_buttons(chat.clone(), !self.runs_elsewhere());
        let want = colors::want_block(&self.new_languages, chat.clone());
        markdown::with_code_blocks(
            view.when_some(highlighter, |view, highlighter| {
                view.shared_code_block_highlighter(highlighter)
            }),
            markdown::text_style(foreground, cx),
            "agent-copy-code",
            move |language, code, cx| {
                want(language, code, cx);
                buttons(language, code, cx)
            },
            cx,
        )
        // A link to a file opens it in the editor; the rest go to the browser.
        .on_link_click(move |href, click, _, cx| {
            let opens = match click {
                gpui_kit::ClickEvent::Mouse(click) => matches!(
                    click.up.button,
                    gpui_kit::MouseButton::Left | gpui_kit::MouseButton::Middle
                ),
                gpui_kit::ClickEvent::Keyboard(_) => true,
                gpui_kit::ClickEvent::Touch(click) => !click.long_press,
            };
            if opens {
                let href = href.to_string();
                chat.update(cx, |chat, cx| chat.open_link(&href, cx)).ok();
            }
        })
    }

    /// Follows a link of a reply: a file of the project opens in the editor,
    /// at its line when the link names one (`src/main.rs:42`); an address
    /// opens in the browser; a path that is not there does nothing.
    pub fn open_link(&mut self, href: &str, cx: &mut Context<Self>) {
        // A chat it started, or a task, as a main chat's agent links them.
        if self.open_by_id(href, cx) {
            return;
        }
        let target = if let Some(remote) = self.session.remote() {
            glint_agent::links::link_target_there(href, self.session.cwd(), remote.machine.platform)
        } else {
            glint_agent::links::link_target(href, self.session.cwd())
        };
        match target {
            Some(LinkTarget::File { path, line }) => cx.emit(AgentEvent::OpenFile { path, line }),
            Some(LinkTarget::Url(url)) => cx.open_url(&url),
            None => {}
        }
    }

    // ----- dictation -----

    /// Records with `recorder` instead of the microphone (tests, screenshots).
    pub fn set_recorder(&mut self, recorder: StartRecorder) {
        self.recorder = recorder;
        self.can_dictate = true;
    }

    /// Whether the chat offers dictation: false where the system has no speech
    /// recognizer Glint knows (anything but macOS, so far).
    pub fn can_dictate(&self) -> bool {
        self.can_dictate
    }

    /// Offers these languages instead of the system's (tests, screenshots).
    pub fn set_dictation_languages(&mut self, languages: Vec<Language>) {
        self.languages = Some(languages);
    }

    fn dictation_languages(&mut self) -> Vec<Language> {
        self.languages
            .get_or_insert_with(dictation::languages)
            .clone()
    }

    /// The language to dictate in: the one picked, if offered, else the first.
    fn dictation_language(&mut self, cx: &App) -> Option<Language> {
        let languages = self.dictation_languages();
        let picked = cx
            .try_global::<DictationLanguage>()
            .and_then(|picked| picked.0.clone());
        picked
            .and_then(|id| languages.iter().find(|language| language.id == id).cloned())
            .or_else(|| languages.first().cloned())
    }

    /// Whether a dictation is going on.
    pub fn is_dictating(&self) -> bool {
        self.recording.is_some()
    }

    /// Why the last dictation stopped short.
    pub fn dictation_note(&self) -> Option<&str> {
        self.dictation_note.as_deref()
    }

    /// The microphone button: starts dictating, or finishes.
    pub fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            self.finish_dictation(window, cx);
        } else {
            self.start_dictation(window, cx);
        }
    }

    /// Starts listening; the words go into the field after what is there.
    pub fn start_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_some() || !self.can_dictate {
            return;
        }
        let Some(language) = self.dictation_language(cx) else {
            self.dictation_note = Some(
                "Dictation knows none of your languages: add one in System Settings → \
                 General → Language & Region."
                    .into(),
            );
            cx.notify();
            return;
        };
        let signal = Signal::new();
        let wake: dictation::Wake = {
            let signal = signal.clone();
            Arc::new(move || signal.notify())
        };
        let recorder = (self.recorder)(&language.id, wake);
        let pump = cx.spawn_in(window, async move |this, cx| {
            loop {
                signal.wait().await;
                let pumped = this.update_in(cx, |this, window, cx| this.pump_dictation(window, cx));
                if pumped.is_err() {
                    break;
                }
            }
        });
        self.recording = Some(Recording {
            recorder,
            before: self.draft.clone(),
            started: Instant::now(),
            levels: std::collections::VecDeque::with_capacity(WAVEFORM_BARS),
            language,
            _pump: pump,
        });
        self.dictation_note = None;
        self.focus_prompt(window, cx);
        self.pump_dictation(window, cx);
        cx.notify();
    }

    /// Stops listening; the last words still come into the field.
    pub fn finish_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(recording) = &self.recording {
            recording.recorder.finish();
        }
        self.pump_dictation(window, cx);
    }

    /// Stops listening and puts the field back as it was.
    pub fn cancel_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(recording) = self.recording.take() {
            recording.recorder.cancel();
            self.put_draft(&recording.before, false, window, cx);
            cx.notify();
        }
    }

    /// Picks the language dictation listens in (for every chat). A dictation
    /// going on starts over in it, keeping its words.
    pub fn set_dictation_language(
        &mut self,
        language: &Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.set_global(DictationLanguage(Some(language.id.clone())));
        cx.emit(AgentEvent::DictationLanguageChanged {
            language: language.id.clone(),
        });
        if let Some(recording) = self.recording.take() {
            let words = recording.recorder.snapshot().text;
            recording.recorder.cancel();
            let kept = dictated(&recording.before, &words);
            self.put_draft(&kept, false, window, cx);
            self.start_dictation(window, cx);
        }
        cx.notify();
    }

    /// Reads the recording: its words into the field, its loudness into the
    /// waveform; a finished one leaves its words, a failed one says why.
    /// (It happens by itself whenever the recording wakes the chat.)
    pub fn pump_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        let snapshot = recording.recorder.snapshot();
        if recording.levels.len() == WAVEFORM_BARS {
            recording.levels.pop_front();
        }
        recording.levels.push_back(snapshot.level);
        let text = dictated(&recording.before, &snapshot.text);
        // What this window's field holds, which may be ahead of the draft: Enter's line
        // break comes in after Enter itself has ended the dictation.
        let at = self.surface_of(window, cx);
        if self.surfaces[at].input.read(cx).value() != text {
            self.put_draft(&text, false, window, cx);
        }
        match snapshot.phase {
            Phase::Done => self.recording = None,
            Phase::Failed(why) => {
                self.recording = None;
                self.dictation_note = Some(why.into());
            }
            Phase::Authorizing | Phase::Listening | Phase::Finishing => {}
        }
        cx.notify();
    }

    /// The bar the composer shows while dictating, in place of its menus: a
    /// red dot, the waveform and the time (or what it waits for), the
    /// language, Cancel and Done.
    fn render_dictation_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        // The row's sizes: the language and Cancel as high as the microphone, Done as
        // Send, so the composer keeps its height as the bar takes the row's place.
        let (item, line) = composer_heights(&t);
        let recording = self.recording.as_ref()?;
        let snapshot = recording.recorder.snapshot();
        let languages = self.dictation_languages();
        let recording = self.recording.as_ref()?;
        let elapsed = recording.started.elapsed().as_secs();
        let state: AnyElement = match snapshot.phase {
            Phase::Authorizing => div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child("Waiting for the microphone…")
                .into_any_element(),
            Phase::Finishing => ShimmerText::new("Finishing…")
                .text_color(t.text.muted)
                .into_any_element(),
            _ => {
                // The waveform: the newest loudness at the right.
                let mut bars = div()
                    .id("agent-dictation-wave")
                    .debug_selector(|| "agent-dictation-wave".into())
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(18.));
                let missing = WAVEFORM_BARS - recording.levels.len();
                for index in 0..WAVEFORM_BARS {
                    let level = index
                        .checked_sub(missing)
                        .and_then(|at| recording.levels.get(at).copied())
                        .unwrap_or(0.);
                    bars = bars.child(
                        div()
                            .w(px(2.))
                            .h(px(2. + 14. * level))
                            .rounded_full()
                            .bg(t.text.secondary),
                    );
                }
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(bars)
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(format!("{}:{:02}", elapsed / 60, elapsed % 60)),
                    )
                    .into_any_element()
            }
        };
        let current = recording.language.clone();
        let this = cx.entity().downgrade();
        let button = Button::new("agent-dictation-language")
            .ghost()
            .xsmall()
            .h(item)
            .label(current.short.clone())
            .says(format!("Dictating in {}", current.name));
        // A menu only when there is more than one language to pick.
        let language: AnyElement = if languages.len() > 1 {
            button
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                    for language in &languages {
                        let this = this.clone();
                        let chosen = language.clone();
                        menu = menu.item(
                            PopupMenuItem::new(language.name.clone())
                                .checked(language.id == current.id)
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |this, cx| {
                                        this.set_dictation_language(&chosen, window, cx)
                                    })
                                    .ok();
                                }),
                        );
                    }
                    menu.min_w(px(160.))
                })
                .into_any_element()
        } else {
            button.into_any_element()
        };
        // Kit's round buttons: Cancel ghost, Done primary.
        let round = |id: &'static str, size: gpui_kit::Pixels| {
            Button::new(id)
                .size(ButtonSize::Icon)
                .w(size)
                .h(size)
                .rounded(size / 2.)
        };
        let tagged = |id: &'static str, button: Button| {
            div()
                .debug_selector(move || id.into())
                .flex_none()
                .child(button)
        };
        Some(
            div()
                .id("agent-dictation")
                .debug_selector(|| "agent-dictation".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .pb(px(6.))
                .pl(px(10.))
                .child(
                    div()
                        .flex_none()
                        .size(px(8.))
                        .rounded_full()
                        .bg(t.status.error),
                )
                .child(state)
                .child(language)
                .child(div().flex_1())
                .child(
                    div()
                        .debug_selector(|| "agent-dictation-cancel".into())
                        .flex_none()
                        .child(
                            glint_ui::IconButton::new("agent-dictation-cancel", IconName::X)
                                .tooltip("Cancel (Esc)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_dictation(window, cx)
                                })),
                        ),
                )
                .child(tagged(
                    "agent-dictation-done",
                    round("agent-dictation-done", line)
                        .primary()
                        .says("Done (Enter)")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.finish_dictation(window, cx)),
                        )
                        .child(icon(IconName::Check, px(14.), t.accent.on_fill)),
                ))
                .into_any_element(),
        )
    }

    /// What will go with the next message.
    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    /// Attaches files, pictures or folders to the next message (each once).
    pub fn attach_paths(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            if !self.attachments.iter().any(|a| a.path == path) {
                self.attachments.push(Attachment::from_path(&path));
            }
        }
        self.look_for_attached(cx);
        self.check_tab(cx);
        cx.notify();
    }

    fn remove_attachment(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.attachments.retain(|a| a.path != path);
        self.look_for_attached(cx);
        self.check_tab(cx);
        cx.notify();
    }

    /// Attaches what the clipboard holds, when that is files (copied in Finder)
    /// or a picture (a screenshot, an image copied in another app): the picture
    /// is saved to a temporary file. Returns whether it took anything; text is
    /// left to the field, also when a picture comes along with it (a copied
    /// piece of a page).
    pub fn attach_clipboard(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let paths = glint_tools::attach::clipboard_paths(item);
        if paths.is_empty() {
            return false;
        }
        self.attach_paths(paths, cx);
        true
    }

    /// Opens the system's file dialog and attaches what is picked.
    pub fn pick_attachments(&mut self, folders: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update(cx, |this, cx| this.attach_paths(paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// A chip for an attachment: a thumbnail or file icon and the name; with
    /// `removable`, a × that takes it off the next message.
    fn attachment_chip(
        &self,
        attachment: &Attachment,
        removable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = attachment.path.clone();
        let key = SharedString::from(format!(
            "agent-attachment-{}-{}",
            if removable { "next" } else { "sent" },
            path.display()
        ));
        let on_remove = removable.then(|| {
            let this = cx.entity().downgrade();
            let path = path.clone();
            Box::new(
                move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.remove_attachment(&path, cx))
                        .ok();
                },
            ) as glint_tools::attach::OnPress
        });
        let opens = (!removable && attachment.kind != AttachmentKind::Folder).then(|| {
            Box::new(cx.listener(move |_, _: &gpui_kit::ClickEvent, _, cx| {
                cx.emit(AgentEvent::OpenFile {
                    path: path.clone(),
                    line: None,
                });
            })) as glint_tools::attach::OnPress
        });
        glint_tools::attach::chip(key, attachment, on_remove, opens, cx).into_any_element()
    }

    /// Stops the running turn.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        // Stop cancels a message waiting for the plan's reset.
        if self.usage.retry.take().is_some() {
            cx.notify();
            return;
        }
        // Its worktree on another machine is being made, which may take a clone.
        if self.stop_start_there(cx) {
            return;
        }
        // The worktree's setup runs before the agent starts: Stop ends it.
        if self.setup_running() {
            self.stop_setup(cx);
            return;
        }
        // Messages waiting for the worktree's snapshot have started nothing yet.
        if self.take_back_waiting(cx) {
            return;
        }
        if self.session.hold_queue() {
            // What its parent wrote after its own stop does not go: that is news to it.
            self.family_goes_on();
        }
        self.session.interrupt();
        cx.notify();
    }

    /// ⌘N, the island's +: a new chat in a tab of its own, beside this one,
    /// which goes on working (the host opens the tab).
    pub fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.used_in(window);
        // A Worktree chat's New Chat works in a worktree of its own.
        let place = (self.place() == Place::Worktree).then_some(Place::Worktree);
        cx.emit(AgentEvent::OpenChat {
            agent: None,
            profile: None,
            place,
        });
    }

    /// "Agent: New Chat in a Worktree": a blank chat with Worktree picked, beside this
    /// one; the kept choice stays as it is.
    pub fn new_worktree_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.used_in(window);
        cx.emit(AgentEvent::OpenChat {
            agent: None,
            profile: None,
            place: Some(Place::Worktree),
        });
    }

    /// "Agent: New Chat on Another Machine": a blank chat that goes to a machine, beside this one.
    /// Without a machine the page they are added on opens.
    pub fn new_machine_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.used_in(window);
        cx.emit(match self.worktree.options.machines.is_empty() {
            true => AgentEvent::ShowMachines,
            false => AgentEvent::OpenChat {
                agent: None,
                profile: None,
                place: Some(Place::Machine),
            },
        });
    }

    /// "Agent: New Chat with Several Agents": a blank chat with Several Agents picked, beside this
    /// one.
    pub fn new_runs_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.used_in(window);
        cx.emit(AgentEvent::OpenChat {
            agent: None,
            profile: None,
            place: Some(Place::Several),
        });
    }

    /// A fresh chat in place of this one, with the same agent, mode, model
    /// and effort.
    ///
    /// Nothing offers it in a chat on another machine, and there it does nothing: the worktree
    /// there is that chat's own, and goes with it.
    pub fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.works_there() {
            return;
        }
        let cwd = self.session.cwd().to_path_buf();
        let agent = self.session.agent();
        let mut session = Session::with_agent(agent, &cwd, self.program_for(agent));
        // A worktree chat starts over in its worktree.
        session.set_folder(&cwd, self.session.worktree().cloned());
        session.set_mode(self.session.mode());
        session.set_model(self.session.model());
        session.set_effort(self.session.effort());
        session.set_fast_choice(self.session.fast_choice());
        session.set_ultracode_choice(self.session.ultracode_choice());
        self.replace_session(session, cx);
        self.focus_prompt(window, cx);
    }

    /// Reopens a recorded chat; the next message continues it. Claude Code's
    /// transcript is read here; Codex is asked for its thread in the
    /// background, and the chat shows it when it answers.
    pub fn open_session(&mut self, summary: &SessionSummary, cx: &mut Context<Self>) {
        self.changed = Some(summary.modified);
        chats_list::reopened(cx.entity_id(), summary, cx);
        if self.open_past_there(summary, cx) {
            return;
        }
        // It resumes with the account that recorded it; one this machine no longer has, with its
        // agent's default.
        self.profile = summary
            .profile
            .as_deref()
            .and_then(|id| agents::profile(id, cx))
            .filter(|profile| profile.agent == summary.agent);
        // A linked worktree's chat comes back in that worktree.
        if let Some(branch) = summary.branch.as_deref() {
            self.enter_worktree(&summary.folder, branch, cx);
        }
        match summary.agent {
            Agent::Claude => match history::load(&summary.path) {
                Ok(thread) => self.resume(Agent::Claude, &summary.id, thread, cx),
                Err(error) => log::warn!("agent: {}: {error}", summary.path.display()),
            },
            Agent::Codex => self.load_codex_thread(&summary.id, cx),
            Agent::Cursor | Agent::Added(_) => self.load_acp_thread(summary.agent, &summary.id, cx),
        }
    }

    /// Reopens a recorded chat at the first place it says `query`: its find bar opens holding the
    /// query, that match current and in view (a chat found by its text).
    pub fn open_session_at(
        &mut self,
        summary: &SessionSummary,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_session(summary, cx);
        self.open_find_at_first(query, window, cx);
    }

    /// Asks an ACP agent (Cursor's) for its session `id` and shows it, unless
    /// a chat began here meanwhile. The agent replays it: a few seconds.
    fn load_acp_thread(&mut self, agent: Agent, id: &str, cx: &mut Context<Self>) {
        // Reading it back starts the agent: in an untrusted folder it waits for Trust Folder.
        if self.hold_reopen(agent, id, cx) {
            // The list knows it by the session it waits to reopen (one chat, one session).
            self.check_tab(cx);
            return;
        }
        let (program, cwd) = (
            self.program_for(agent).to_string(),
            self.session.cwd().to_path_buf(),
        );
        let id = id.to_string();
        let asked = id.clone();
        // An added agent starts as a chat starts it (it is got ready first).
        let preparation = agents::preparation(agent, cx);
        let loaded = cx.background_spawn(async move {
            let Some(preparation) = preparation else {
                return acp::history::load(agent, &program, &asked, &cwd);
            };
            // At startup nothing is asked of the network: the agent as it is
            // on this machine, held to where it came from.
            let launch = preparation.launch_if_there().ok_or_else(|| {
                std::io::Error::other(format!("{} is not ready yet", preparation.name))
            })?;
            acp::history::load_for(&preparation.acp_agent(launch), &asked, &cwd)
        });
        self.opening = Some(agent);
        // The chat is that session's while the agent replays it (one chat, one session).
        self.resuming = Some(id.clone());
        self.check_tab(cx);
        cx.notify();
        self._restore = Some(cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                this.opening = None;
                this.resuming = None;
                match loaded {
                    Ok(thread) if this.holds_nothing() => this.resume(agent, &id, thread, cx),
                    Ok(_) => {}
                    Err(error) => {
                        log::warn!("agent: {} session {id}: {error}", agent.product());
                        // An added agent's chat comes back blank with its
                        // agent and says why; what is missing shows as a card.
                        if !agent.is_built_in() && this.holds_nothing() {
                            let name = agent.label();
                            let why = if error.kind() == std::io::ErrorKind::Unsupported {
                                format!("{name} does not let other apps reopen its chats")
                            } else {
                                error.to_string()
                            };
                            this.session.note_error(format!(
                                "This chat with {name} could not come back: {why}."
                            ));
                            // What it lacks, as far as the disk says.
                            this.look_on_disk(cx);
                        }
                    }
                }
                // Messages sent while it waited for the folder's trust continue it.
                this.send_waiting(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks Codex for the thread `id` and shows it, unless a chat began here
    /// meanwhile.
    fn load_codex_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        let (program, cwd) = (self.codex_program.clone(), self.session.cwd().to_path_buf());
        let id = id.to_string();
        let asked = id.clone();
        // The thread is in its profile's `CODEX_HOME`.
        let profile = self
            .profile
            .clone()
            .filter(|profile| profile.agent == Agent::Codex);
        let loaded = cx.background_spawn(async move {
            codex::history::load_as(&program, profile.as_ref(), &asked, &cwd)
        });
        self.opening = Some(Agent::Codex);
        // The chat is that thread's while Codex reads it back (one chat, one session).
        self.resuming = Some(id.clone());
        self.check_tab(cx);
        cx.notify();
        self._restore = Some(cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                this.opening = None;
                this.resuming = None;
                match loaded {
                    Ok(thread) if this.holds_nothing() => {
                        this.resume(Agent::Codex, &id, thread, cx)
                    }
                    Ok(_) => {}
                    Err(error) => {
                        log::warn!("agent: Codex thread {id}: {error}");
                        this.conversation_unread(&error.to_string(), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The conversation that the state `state` of a chat names ([`Self::saved_state`]), as
    /// [`Self::known_session`] names it; `None` for a blank chat's.
    pub fn saved_session(state: &Value) -> Option<&str> {
        ["record", "session"]
            .into_iter()
            .find_map(|key| state.get(key)?.as_str())
    }

    /// What the chat keeps across restarts: its agent, its conversation (the
    /// agent's session; for Claude Code also the transcript it writes) and
    /// how it runs.
    pub fn saved_state(&self) -> Value {
        self.saved_state_in(None)
    }

    /// The chat's state to keep, with a terminal chat's last screen when `cx` is given: without it,
    /// a terminal chat keeps what it runs and its name.
    pub fn saved_state_with(&self, cx: &App) -> Value {
        self.saved_state_in(Some(cx))
    }

    fn saved_state_in(&self, cx: Option<&App>) -> Value {
        if self.terminal.is_some() {
            return json!({
                "terminal": cx.and_then(|cx| self.terminal_state(cx)).or_else(|| self.terminal_state_bare()),
                "title": self.custom_title,
            });
        }
        let preferences = self.preferences();
        // A past chat waiting for the folder's trust, or still being read back after a restart, is
        // kept as the chat's conversation. A chat that went back, or a fork that sent nothing yet,
        // comes back from the session its next one starts from.
        let (from_session, starts_at, forked_from) = self.saved_rewind();
        let (continued_from, continued_in, carried) = self.saved_handoff();
        let (family, started_by) = self.saved_family();
        // A chat on another machine comes back from its record.
        let record = self.saved_record();
        let session = match record {
            Some(_) => None,
            None => from_session.as_deref().or(self.known_session()),
        };
        let transcript = session
            .filter(|_| preferences.agent == Agent::Claude)
            .and_then(|id| {
                history::project_dir_of(self.session.profile(), self.session.cwd())
                    .map(|dir| dir.join(format!("{id}.jsonl")))
            });
        json!({
            "agent": preferences.agent.as_str(),
            // The account it runs with: it comes back with it.
            "profile": self.session.profile().map(|profile| profile.id.as_str()),
            "session": session,
            "transcript": transcript,
            "record": record,
            "mode": preferences.mode.as_str(),
            // One of an ACP agent's own modes, picked in its menu.
            "agentMode": self.session.agent_mode(),
            "model": preferences.model,
            "effort": preferences.effort,
            "fast": saved_fast(preferences.fast),
            "ultracode": preferences.ultracode,
            // A worktree chat's folder, beside the session: it comes back there.
            "worktree": self.worktree.worktree.as_ref().map(|worktree| json!({
                "folder": worktree.cwd,
                "branch": worktree.branch,
            })),
            // Its own name, when it has one.
            "title": self.custom_title,
            "startsAt": starts_at,
            "forkedFrom": forked_from,
            // Where it went on from or in, and the history its first message takes.
            "continuedFrom": continued_from,
            "continuedIn": continued_in,
            "carried": carried,
            // The MCP servers switched off for it.
            "mcpOff": self.mcp_switched_off(),
            // A merge when ready that waits: it waits again after a restart.
            "autoMerge": self.auto_merge().map(|wait| json!({
                "number": wait.number,
                "method": wait.method.setting(),
            })),
            // A run of several: its group, which comes back with it.
            "runs": self.runs_state(),
            // Whether it follows its agent through its files.
            "follow": self.is_following(),
            // The chats it started, and the chat that started it.
            "family": family,
            "startedBy": started_by,
            // The project's main chat, which has a record of its own.
            "mainChat": self.main_chat().map(|main| &main.id),
        })
    }

    /// Takes back what [`AgentView::saved_state`] kept: how the chat runs at
    /// once, its conversation once read in the background. A transcript that
    /// is gone (moved to the Trash, say) leaves the chat blank.
    pub fn restore_state(&mut self, state: &Value, cx: &mut Context<Self>) {
        let text = |key: &str| state.get(key).and_then(Value::as_str);
        // When its conversation last changed is not kept with the tab.
        self.changed = None;
        // Where it stood in the lists is ([`PLACE_KEY`]).
        if let Some(at) = state.get(PLACE_KEY).and_then(Value::as_u64)
            && let Some(at) = std::time::UNIX_EPOCH.checked_add(Duration::from_micros(at))
        {
            chats_list::came_back(cx.entity_id(), at, cx);
        }
        let agent = match text("agent") {
            Some(name) => match agents::find(name, cx) {
                Some(agent) => agent,
                // Its agent was removed (or is no agent Glint knows): the
                // chat comes back blank, with the default agent it has.
                None => return,
            },
            None => Agent::Claude,
        };
        if agent != self.session.agent() && self.is_blank() {
            // Its agent starts with its first message, not with the app.
            self.switch_agent(agent, false, cx);
        }
        // Its account. A profile this machine does not have leaves it with its agent's default
        // profile.
        if self.is_blank() {
            let profile = text("profile").and_then(|id| agents::profile(id, cx));
            self.take_profile(profile, false, cx);
        }
        if let Some(title) = text("title") {
            self.custom_title = Some(title.to_string());
        }
        self.restore_rewind(state, text("session"), cx);
        self.restore_handoff(state, cx);
        self.restore_family(state, cx);
        self.restore_mcp(state, cx);
        // A chat kept from before Follow keeps the default it was made with.
        if let Some(on) = state.get("follow").and_then(Value::as_bool) {
            self.set_following(on, cx);
        }
        if let Some(worktree) = state.get("worktree")
            && let (Some(folder), Some(branch)) = (
                worktree.get("folder").and_then(Value::as_str),
                worktree.get("branch").and_then(Value::as_str),
            )
        {
            self.enter_worktree(Path::new(folder), branch, cx);
        }
        if let Some(runs) = state.get("runs").filter(|runs| !runs.is_null()) {
            self.restore_runs(runs, cx);
        }
        if let Some(wait) = state.get("autoMerge")
            && let (Some(number), Some(method)) = (
                wait.get("number").and_then(Value::as_u64),
                wait.get("method")
                    .and_then(Value::as_str)
                    .and_then(glint_github::MergeMethod::from_setting),
            )
            && self.worktree.worktree.is_some()
        {
            self.restore_auto_merge(MergeWait { number, method }, cx);
        }
        let current = self.preferences();
        // A conversation comes back with the model and the effort it ran with; a chat that had none
        // starts with the ones picked last, which it has already. A main chat's are its own,
        // started over or not.
        let (model, effort, ultracode) = if text("session").is_some() || self.is_main_chat() {
            (
                text("model").map_or(current.model, str::to_string),
                text("effort").map(str::to_string),
                state.get("ultracode").and_then(Value::as_bool),
            )
        } else {
            (current.model, current.effort, current.ultracode)
        };
        self.set_preferences(
            &ChatPreferences {
                agent,
                mode: text("mode")
                    .and_then(PermissionMode::from_cli)
                    .unwrap_or(current.mode),
                model,
                effort,
                fast: restored_fast(state),
                ultracode,
            },
            cx,
        );
        if let Some(id) = text("record") {
            self.restore_kept(id, cx);
            return;
        }
        if agent == Agent::Codex {
            if let Some(id) = text("session") {
                self.load_codex_thread(id, cx);
            }
            return;
        }
        if agent.speaks_acp() {
            if let Some(mode) = text("agentMode") {
                self.session.set_agent_mode(Some(mode));
            }
            if let Some(id) = text("session") {
                self.load_acp_thread(agent, id, cx);
            }
            return;
        }
        let (Some(id), Some(path)) = (text("session"), text("transcript")) else {
            return;
        };
        let (id, path) = (id.to_string(), PathBuf::from(path));
        let loaded = cx.background_spawn(async move { history::load(&path) });
        self.resuming = Some(id.clone());
        // The list knows it by its session at once, drawn or not.
        self.check_tab(cx);
        self._restore = Some(cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                this.resuming = None;
                // Unless a chat began here meanwhile.
                match loaded {
                    Ok(thread) if this.holds_nothing() => {
                        this.resume(Agent::Claude, &id, thread, cx)
                    }
                    Ok(_) => {}
                    Err(error) => {
                        log::warn!("agent: transcript {id}: {error}");
                        this.conversation_unread(&error.to_string(), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows a conversation `agent` recorded; the next message continues it.
    fn resume(
        &mut self,
        agent: Agent,
        id: &str,
        thread: glint_agent::Thread,
        cx: &mut Context<Self>,
    ) {
        let cwd = self.session.cwd().to_path_buf();
        let mut session = Session::resumed_with(agent, &cwd, self.program_for(agent), id, thread);
        session.set_folder(&cwd, self.session.worktree().cloned());
        // The model and the effort are the agent's own: this chat's, or the
        // ones picked last for the other agent.
        if agent == self.session.agent() {
            session.set_model(self.session.model());
            session.set_effort(self.session.effort());
            session.set_fast_choice(self.session.fast_choice());
            session.set_ultracode_choice(self.session.ultracode_choice());
            // An ACP agent's own mode (it came back with the chat), and how
            // an added agent starts, once found.
            session.set_agent_mode(self.session.agent_mode());
            if let Some(launch) = self.session.launch().cloned() {
                session.set_launch(launch);
            }
        } else {
            start_as_picked(&mut session, cx);
        }
        let mode = self.asked_mode();
        self.replace_session(session, cx);
        self.run_in_mode(mode);
        self.resumed_rewind(agent, id, cx);
        self.find_family(agent, id, cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        // A bar opened before the conversation came (a chat found by its text, read back in
        // the background) picked its match as it came: it is shown, not the end.
        self.find_reveal_again(cx);
        self.keep_shown_text(cx);
    }

    /// Keeps the text of an ACP agent's chat as Glint shows it, for the lists' search by text: the
    /// agent's own store is its own (Cursor's is a database), so the lists search what Glint
    /// showed. The person's messages and the agent's replies, as the find bar searches them; a
    /// reply's Markdown is kept as the text it shows. It is kept with the time the chat last
    /// changed: a turn's end, or as its list said when it was read back (not known: the time kept
    /// before stands).
    fn keep_shown_text(&self, cx: &mut Context<Self>) {
        if !self.session.agent().speaks_acp() {
            return;
        }
        let Some(mut summary) = self.summary() else {
            return;
        };
        summary.modified = self.changed.unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let parts: Vec<search::Part> = self
            .session
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } if !text.trim().is_empty() => {
                    letters::said(text).map(|text| search::Part::person(text.into_owned()))
                }
                EntryKind::Text { text, .. } => Some(search::Part::agent(text.clone())),
                _ => None,
            })
            .collect();
        if !parts.is_empty() {
            chat_search::keep_shown(&summary, parts, cx);
        }
    }

    fn replace_session(&mut self, mut session: Session, cx: &mut Context<Self>) {
        chats_list::replaced(cx.entity_id(), cx);
        // The chat's account goes with its sessions: a session of its agent made without it is
        // given it.
        if session.profile().is_none()
            && let Some(profile) = self
                .profile
                .clone()
                .filter(|profile| profile.agent == session.agent())
        {
            session.set_profile(Some(profile));
        }
        session.set_told(self.children.told.clone());
        self._pump = Self::pump_task(&session, cx);
        self.session = session;
        self.refresh_mcp_now(cx);
        self.toggled.clear();
        // Another thread's entries may have the same ids (see `forget_messages`).
        for surface in &mut self.surfaces {
            surface.messages.borrow_mut().forget_messages();
            surface.replies.clear();
            surface.texts.clear();
            surface.unread.clear();
        }
        self.side_replaced();
        self.goal_replaced();
        self.diff_syntax.clear();
        self.forget_pictures(cx);
        self.workflows.forget();
        self.closing.clear();
        self.groups.clear();
        self.rows = rows_of(self.session.thread().entries());
        self.synced = self.session.thread().change_mark();
        let count = self.rows.len();
        self.each_list(cx, |scroller, cx| scroller.reset(count, cx));
        self.find_conversation_replaced(cx);
        self.findings_thread_replaced(cx);
        self.rewind_thread_replaced();
        // A conversation read back is not news: only steps after it open files.
        self.follow_thread_replaced();
        self.family_thread_replaced();
        self.unseen = false;
        self.settles_at = None;
        self.was_running = self.is_working();
        self.check_tab(cx);
        // The new session has read none, and the + menu lists them before a "/" is typed.
        self.read_skills(cx);
        cx.notify();
    }

    /// Focuses the message field.
    pub fn focus_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal chat's keyboard is its program's.
        if let Some(view) = self.terminal_view() {
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
            return;
        }
        let at = self.surface_of(window, cx);
        let input = self.surfaces[at].input.clone();
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Adds `text` to the message field (a file or selection reference) and
    /// focuses it.
    pub fn insert_into_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.draft.clone();
        let joined = if current.is_empty() || current.ends_with([' ', '\n']) {
            format!("{current}{text}")
        } else {
            format!("{current} {text}")
        };
        self.set_prompt(&joined, window, cx);
        self.focus_prompt(window, cx);
    }

    /// Whether the message field holds `reference` already (`@src/main.rs#L10-24`), and not
    /// only one that goes on (`@src/main.rs#L10-240`).
    pub fn refers_to(&self, reference: &str) -> bool {
        let reference = reference.trim_end();
        let goes_on = |next: char| next.is_alphanumeric() || "#-_./\\".contains(next);
        self.draft
            .match_indices(reference)
            .any(|(at, _)| !self.draft[at + reference.len()..].starts_with(goes_on))
    }

    /// Puts `text` after what the message field holds, a blank line between them, and focuses it;
    /// nothing is sent (comments on changed lines with `glint.review.send` set to `"field"`).
    pub fn append_to_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.draft.trim_end();
        let joined = if current.is_empty() {
            text.to_string()
        } else {
            format!("{current}\n\n{text}")
        };
        self.set_prompt(&joined, window, cx);
        self.focus_prompt(window, cx);
    }

    /// Puts `text` in the message field, the caret after it.
    fn set_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.put_draft(text, true, window, cx);
        self.prompt_changed(cx);
    }

    // ----- the field's slash commands -----

    /// The field's text changed: the slash list starts again at its top, and
    /// Claude Code starts for its commands once one is being typed.
    fn prompt_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.draft.clone();
        self.slash_selected = 0;
        for surface in &self.surfaces {
            surface.slash_scroll.scroll_to_item(0);
        }
        if self.slash_closed.as_deref() != Some(text.as_str()) {
            self.slash_closed = None;
        }
        self.skills_typed(cx);
        // Not for an agent known to be missing: it would only fail again.
        if text.starts_with('/') {
            self.list_commands();
        }
        cx.notify();
    }

    /// Starts Claude Code for its commands and models, unless it is missing. A chat on another
    /// machine takes no place there for that: it knows them once it has said something.
    fn list_commands(&mut self) {
        if !self.offers_install() && !self.runs_elsewhere() {
            self.session.list_commands();
        }
    }

    /// What the field suggests now (see [`slash::suggestions`]): nothing but
    /// while a command is being typed.
    pub fn slash_sections(&self, cx: &App) -> Vec<slash::Section> {
        let text = SharedString::from(self.draft.clone());
        if !text.starts_with('/')
            || self.recording.is_some()
            || self.slash_closed.as_deref() == Some(text.as_ref())
        {
            return Vec::new();
        }
        let agent = self.session.agent();
        let choices = self.model_choices(agent, cx);
        // The model menu's models: Default, its list, then the earlier ones.
        let models = std::iter::once(slash::Choice {
            value: "default".to_string(),
            title: "Default".to_string(),
            detail: choices.default_is.clone().unwrap_or_default(),
        })
        .chain(
            choices
                .listed
                .iter()
                .chain(&choices.more)
                .map(|info| slash::Choice {
                    value: info.value.clone(),
                    title: info.title(),
                    detail: info.description.clone(),
                }),
        )
        .collect();
        let efforts = if choices.offers_effort {
            std::iter::once(slash::Choice {
                value: None,
                title: "Default".to_string(),
                detail: String::new(),
            })
            .chain(choices.effort_levels.iter().map(|level| slash::Choice {
                value: Some(level.clone()),
                title: choices.effort_title(level),
                detail: String::new(),
            }))
            .collect()
        } else {
            Vec::new()
        };
        let offer = slash::Offer {
            agent,
            commands: self.session.commands(),
            skills: self.skills_offered(cx).collect(),
            commands_pending: self.session.commands_pending(),
            models,
            model: &choices.model,
            efforts,
            effort: choices.effort.as_deref(),
            mode: self.session.mode(),
            fast: choices.offers_fast.then_some(choices.fast),
            continue_in: self
                .continue_targets(cx)
                .into_iter()
                .map(|agent| slash::Choice {
                    value: agent,
                    title: agent.product().to_string(),
                    detail: String::new(),
                })
                .collect(),
            continue_blocked: self.continue_blocked(glint_ui::locale(cx)),
        };
        slash::suggestions(&text, &offer)
    }

    /// The list's row ↑↓ reached, among `count` rows.
    pub fn slash_selected(&self, count: usize) -> usize {
        self.slash_selected.min(count.saturating_sub(1))
    }

    /// Moves the list's choice by `delta` rows, round; false: no list.
    fn move_slash(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let sections = self.slash_sections(cx);
        let count = slash::rows(&sections).len();
        let Some(next) = step_round(self.slash_selected(count), delta, count) else {
            return false;
        };
        self.slash_selected = next;
        let line = slash::line_of(&sections, self.slash_selected);
        for surface in &self.surfaces {
            surface.slash_scroll.scroll_to_item(line);
        }
        cx.notify();
        true
    }

    /// Does what the chosen row does on Enter (or Tab); false: no list.
    fn pick_slash(&mut self, tab: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let sections = self.slash_sections(cx);
        let rows = slash::rows(&sections);
        let Some(row) = rows.get(self.slash_selected(rows.len())) else {
            return false;
        };
        let action = if tab { &row.tab } else { &row.enter }.clone();
        self.run_slash(action, window, cx);
        true
    }

    /// Closes the list for the text as it is (Esc); false: no list.
    fn close_slash(&mut self, cx: &mut Context<Self>) -> bool {
        if self.slash_sections(cx).is_empty() {
            return false;
        }
        self.slash_closed = Some(self.draft.clone());
        cx.notify();
        true
    }

    /// Does what a row of the slash list does.
    pub fn run_slash(
        &mut self,
        action: slash::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use slash::Action as Do;
        // A command typed in one window acts in that window, whichever window the chat had the
        // keyboard in last (one chat shown in two windows).
        self.used_in(window);
        match action {
            Do::Insert(text) => self.set_prompt(&text, window, cx),
            Do::Send(text) => {
                self.set_prompt(&text, window, cx);
                self.submit(window, cx);
            }
            Do::NewChat => {
                self.set_prompt("", window, cx);
                self.new_chat(window, cx);
            }
            Do::History => {
                self.set_prompt("", window, cx);
                cx.emit(AgentEvent::ShowChatList);
                return;
            }
            Do::Model(model) => {
                self.set_prompt("", window, cx);
                self.set_model(&model, cx);
            }
            Do::Effort(effort) => {
                self.set_prompt("", window, cx);
                self.set_effort(effort.as_deref(), cx);
            }
            Do::Mode(mode) => {
                self.set_prompt("", window, cx);
                self.set_mode(mode, cx);
            }
            Do::Fast(fast) => {
                self.set_prompt("", window, cx);
                self.set_fast(fast, cx);
            }
            Do::SideQuestion => {
                self.set_prompt("", window, cx);
                self.open_side_question(window, cx);
                return;
            }
            Do::ContinueIn(agent) => {
                self.set_prompt("", window, cx);
                self.continue_in(agent, window, cx);
                return;
            }
        }
        self.focus_prompt(window, cx);
    }

    /// Runs the chat in `mode` from here on, or in its agent's nearest.
    fn run_in_mode(&mut self, mode: PermissionMode) {
        self.mode_asked = mode;
        self.session.set_mode(mode);
    }

    /// The mode the chat was asked to run in, or the one its agent went over to since (it can
    /// leave plan mode by itself).
    fn asked_mode(&self) -> PermissionMode {
        let runs = self.session.mode();
        if self.mode_asked.for_agent(self.session.agent()) == runs {
            self.mode_asked
        } else {
            runs
        }
    }

    fn set_mode(&mut self, mode: PermissionMode, cx: &mut Context<Self>) {
        self.run_in_mode(mode);
        cx.notify();
    }

    /// The model menu's pick: this chat runs with it, and so does the next
    /// one (see [`AgentEvent::ModelPicked`]).
    pub fn set_model(&mut self, model: &str, cx: &mut Context<Self>) {
        self.session.set_model(model);
        self.picked(cx);
    }

    /// The effort menu's pick (`None`: the model's default), kept as the
    /// model is.
    pub fn set_effort(&mut self, effort: Option<&str>, cx: &mut Context<Self>) {
        self.session.set_effort(effort);
        self.picked(cx);
    }

    /// Keeps what the chat runs with as the last pick for its agent.
    fn picked(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        // A main chat's model is its own: the next chat starts with the last one's.
        if self.is_main_chat() {
            return;
        }
        let agent = self.session.agent();
        let choice = ModelChoice {
            model: self.session.model().to_string(),
            effort: self.session.effort().map(str::to_string),
        };
        set_last_picked(agent, choice.clone(), cx);
        cx.emit(AgentEvent::ModelPicked { agent, choice });
    }

    /// Turns fast mode on or off for this chat.
    pub fn set_fast(&mut self, fast: bool, cx: &mut Context<Self>) {
        self.session.set_fast(fast);
        cx.notify();
    }

    /// Turns ultracode on or off for this chat, and for the next one (the menu's row). A running
    /// Claude Code is told, and the chat shows what it confirms.
    pub fn set_ultracode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.session.pick_ultracode(on);
        cx.notify();
        // A main chat's is its own, as its model is.
        if self.is_main_chat() {
            return;
        }
        set_last_ultracode(Some(on), cx);
        cx.emit(AgentEvent::UltracodePicked { on });
    }

    /// Whether the chat can turn ultracode on or off now: a Claude Code chat whose row in the model
    /// menu is enabled. The palette lists the command for it.
    pub fn offers_ultracode(&self) -> bool {
        // A terminal chat has no menu.
        self.session.agent() == Agent::Claude
            && self.terminal.is_none()
            && self.session.no_ultracode().is_none()
    }

    /// The command `glint.agent.toggleUltracode`: what a click on the row does.
    pub fn toggle_ultracode(&mut self, cx: &mut Context<Self>) {
        if self.offers_ultracode() {
            self.set_ultracode(!self.session.ultracode(), cx);
        }
    }

    /// Opens or closes the line of a tool call (by its tool-use id).
    pub fn toggle_tool(&mut self, tool_use_id: &str, cx: &mut Context<Self>) {
        if let Some((id, default_open)) = self.tool_line(tool_use_id) {
            self.toggle(id, default_open, cx);
        }
    }

    /// Whether the line of a tool call shows its detail (by its tool-use id).
    pub fn is_tool_open(&self, tool_use_id: &str) -> bool {
        self.tool_line(tool_use_id)
            .is_some_and(|(id, default_open)| {
                self.toggled.get(&id).copied().unwrap_or(default_open)
            })
    }

    /// A tool call's line and whether it starts opened.
    fn tool_line(&self, tool_use_id: &str) -> Option<(EntryId, bool)> {
        fn find<'a>(entries: &'a [Entry], tool_use_id: &str) -> Option<(EntryId, &'a ToolCall)> {
            entries.iter().find_map(|entry| match &entry.kind {
                EntryKind::Tool(tool) if tool.tool_use_id == tool_use_id => Some((entry.id, tool)),
                EntryKind::Tool(tool) => find(&tool.children, tool_use_id),
                _ => None,
            })
        }
        let (id, tool) = find(self.session.thread().entries(), tool_use_id)?;
        let view = agent_tools::describe(tool, self.trace_root());
        Some((id, opens_by_default(tool, &view)))
    }

    fn toggle(&mut self, id: EntryId, default_open: bool, cx: &mut Context<Self>) {
        let open = self.toggled.get(&id).copied().unwrap_or(default_open);
        self.toggled.insert(id, !open);
        self.step_moves(id, false, !open);
        self.remeasure(cx);
    }

    /// Opens or folds the run of steps that starts with `first`.
    fn toggle_steps(&mut self, first: EntryId, cx: &mut Context<Self>) {
        let open = self.groups.get(&first).copied().unwrap_or(false);
        self.groups.insert(first, !open);
        self.step_moves(first, true, !open);
        self.remeasure(cx);
    }

    /// Rows changed height: the list measures them again.
    fn remeasure(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows.len();
        self.each_list(cx, |scroller, cx| {
            scroller.remeasure_items(0..rows, cx);
        });
        cx.notify();
    }

    /// The first step of the folded run that holds the tool call `tool_use_id`.
    fn steps_with(&self, tool_use_id: &str) -> Option<EntryId> {
        let entries = self.session.thread().entries();
        self.rows.iter().find_map(|row| {
            let Row::Steps(range) = row else { return None };
            let steps = entries.get(range.clone())?;
            steps
                .iter()
                .any(|step| matches!(&step.kind, EntryKind::Tool(tool) if tool.tool_use_id == tool_use_id))
                .then(|| steps[0].id)
        })
    }

    /// Opens or folds the run of steps that holds the tool call `tool_use_id`.
    pub fn set_steps_open(&mut self, tool_use_id: &str, open: bool, cx: &mut Context<Self>) {
        if let Some(first) = self.steps_with(tool_use_id) {
            self.groups.insert(first, open);
            self.remeasure(cx);
        }
    }

    /// Answers a permission request.
    pub fn decide(&mut self, request_id: &str, decision: Decision, cx: &mut Context<Self>) {
        self.session.decide(request_id, decision);
        // The chat may stop waiting for the person here, before its agent says anything more: its
        // tab, the chats list and the title bar's count hear of it now, not when the agent next
        // speaks (a random test found it).
        self.check_tab(cx);
        cx.notify();
    }

    // ----- drawing -----

    /// The text view of the reply `id` in the window being drawn.
    fn markdown_state(
        &mut self,
        id: EntryId,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Entity<TextViewState> {
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        let surface = &mut self.surfaces[at];
        let kept = (&mut surface.replies, &mut surface.unread);
        reply_view(kept, surface.window, id, text, cx)
    }

    /// The view of `text`, Markdown that an entry shows and that is no reply of the chat's agent (a
    /// plan, an error, what another chat answered), in the window being drawn. It is kept as a
    /// reply's is: made again when its row comes back into sight, it would be blank again.
    fn kept_text(&mut self, id: TextId, text: &str, cx: &mut Context<Self>) -> TextView {
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        let surface = &mut self.surfaces[at];
        let window = surface.window;
        // Another text, not the same one grown, gets a view of its own: the old one would show what
        // it has until it has read the new one. The plans that are asked about follow each other
        // under one id, and the question would stand over the plan before.
        let grown = |(given, _): &(String, Reply)| text.starts_with(given.as_str());
        if surface.texts.get(&id).is_some_and(|kept| !grown(kept)) {
            surface.texts.remove(&id);
            surface.unread.remove(&id);
        }
        let (given, kept) = surface.texts.entry(id).or_insert_with(|| {
            let kept = Reply::new(&mut surface.unread, window, id, text, cx, |_, _, _| {});
            (text.to_owned(), kept)
        });
        if given != text {
            text.clone_into(given);
            kept.set_text(text, cx);
        }
        markdown::view_of(&kept.view)
    }

    /// Whether the row `index`, as drawn in `window`, is as high as its texts make it: a long one is
    /// a blank line until its view has read it.
    fn row_is_read(&self, window: gpui_kit::AnyWindowHandle, index: usize) -> bool {
        fn shows(entries: &[Entry], id: EntryId) -> bool {
            entries.iter().any(|entry| match &entry.kind {
                _ if entry.id == id => true,
                EntryKind::Tool(tool) => shows(&tool.children, id),
                _ => false,
            })
        }
        let Some(surface) = self.surfaces.iter().find(|s| s.window == window) else {
            return true;
        };
        if surface.unread.is_empty() {
            return true;
        }
        let entries = match self.rows.get(index) {
            Some(Row::Entry(at)) => *at..at + 1,
            Some(Row::Steps(steps)) => steps.clone(),
            None => return true,
        };
        let entries = self.session.thread().entries().get(entries);
        let entries = entries.unwrap_or_default();
        !surface.unread.iter().any(|(id, _)| shows(entries, *id))
    }

    /// The view of the text `id` in `window` changed. Once it has read its text the list is laid
    /// out again: it does not keep the height of a row before that.
    fn text_read(
        &mut self,
        window: gpui_kit::AnyWindowHandle,
        id: TextId,
        view: &Entity<TextViewState>,
        cx: &mut Context<Self>,
    ) {
        let surface = self.surfaces.iter_mut().find(|s| s.window == window);
        if surface.is_some_and(|surface| is_read(view, cx) && surface.unread.remove(&id)) {
            cx.notify();
        }
    }

    fn render_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let entries = self.session.thread().entries();
        let is_step = |row: &Row| match row {
            Row::Steps(_) => true,
            Row::Entry(at) => entries.get(*at).is_some_and(agent_tools::is_step),
        };
        let previous_is_step = index > 0 && self.rows.get(index - 1).is_some_and(is_step);
        let previous_is_message = index > 0
            && matches!(
                self.rows.get(index - 1),
                Some(Row::Entry(at))
                    if entries
                        .get(*at)
                        .is_some_and(|entry| matches!(entry.kind, EntryKind::User { .. }))
            );
        // The card of results is no message: it has no actions under it.
        let previous_is_results = previous_is_message
            && matches!(
                self.rows.get(index - 1),
                Some(Row::Entry(at))
                    if entries.get(*at).is_some_and(|entry| matches!(&entry.kind,
                        EntryKind::User { text, .. } if letters::said(text).is_none()))
            );
        let entry = match &row {
            Row::Entry(at) => entries.get(*at).cloned(),
            Row::Steps(_) => None,
        };
        // Steps sit close together; messages get air. The first row has the find bar's room above
        // it while the bar is open. A message's row of actions under it is its air below.
        let gap = match (entry.as_ref().map(|entry| &entry.kind), index) {
            (_, 0) => 4. + f32::from(self.find_room()),
            (Some(EntryKind::User { .. }), _) => 18.,
            _ if previous_is_results => 10.,
            _ if previous_is_message => 2.,
            _ if is_step(&row) && previous_is_step => f32::from(tokens::rem(0.5)),
            (Some(EntryKind::TurnEnd(_)), _) => 6.,
            _ => 10.,
        };
        let content = match (row, entry) {
            (Row::Steps(range), _) => {
                // The run the agent is working in says what it is doing now.
                let live = self.session.thread().is_running() && index + 1 == self.rows.len();
                self.render_steps(range, live, cx)
            }
            (Row::Entry(_), Some(entry)) => self.render_entry(&entry, 0, cx),
            (Row::Entry(_), None) => div().into_any_element(),
        };
        // A fork's first line names the chat it came from.
        let forked_from = if index == 0 {
            // A chat carried over from another starts with its card, one another chat started says
            // which.
            self.render_continued_from(cx)
                .or_else(|| self.render_forked_from(cx))
                .or_else(|| self.render_started_by(cx))
        } else {
            None
        };
        // Where the row is drawn: the find bar picks the first match in sight from it. The list
        // prepaints only the rows in sight.
        let drawn = self.surface().find.rows_drawn.clone();
        width::in_column(div(), px(0.), cx)
            .pt(px(gap))
            .children(forked_from)
            .child(content)
            .on_prepaint(move |bounds, _, _| {
                drawn.borrow_mut().insert(index, bounds);
            })
            .into_any_element()
    }

    /// A run of steps folded into one line: what they did ("Edited caret.rs,
    /// ran 3 commands"), or the step in hand while the agent is in it, and how
    /// many there are. A click opens the steps under it.
    fn render_steps(
        &mut self,
        range: Range<usize>,
        live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(steps) = self.session.thread().entries().get(range) else {
            return div().into_any_element();
        };
        let first = steps[0].id;
        let open = self.groups.get(&first).copied().unwrap_or(false);
        let failed = steps
            .iter()
            .filter(|step| matches!(&step.kind, EntryKind::Tool(tool) if tool.status == ToolStatus::Failed))
            .count();
        let (glyph, title) = match steps.last().map(|step| &step.kind) {
            Some(EntryKind::Tool(tool)) if live => {
                let view = agent_tools::describe(tool, self.trace_root());
                (tool_icon(view.kind), view.title)
            }
            Some(EntryKind::Thinking { .. }) if live => (IconName::Brain, "Thinking".to_string()),
            _ => (IconName::Layers, agent_tools::summarize(steps)),
        };
        let mut detail = format!("{} steps", steps.len());
        if failed > 0 {
            detail.push_str(&format!(", {failed} failed"));
        }
        // Only an opened run draws its steps.
        let steps = self.step_shows(first, true, open).then(|| steps.to_vec());
        let body = steps.map(|steps| {
            let steps: Vec<_> = steps
                .iter()
                .map(|step| self.render_entry(step, 0, cx))
                .collect();
            Trace::new().children(steps).into_any_element()
        });
        self.trace_step(
            first,
            glyph,
            title,
            Some(detail),
            Line {
                running: live,
                error: false,
                expandable: true,
                open,
                default_open: false,
                steps: true,
                keep_detail: false,
            },
            None,
            body,
            cx,
        )
    }

    fn render_entry(&mut self, entry: &Entry, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        match &entry.kind {
            // Its bubble, and its actions under it. A note Glint sent to continue a turn a limit
            // cut.
            EntryKind::User { .. } if self.is_continue_note(entry.id) => {
                self.render_continue_note(entry.id, cx)
            }
            // What came of the chats this one started, and what the chat that started this one
            // wrote.
            EntryKind::User { text, attachments }
                if let Some((results, words)) = letters::split_words(text)
                    && let Some(news) = letters::read_results(results) =>
            {
                // What a main chat had not heard, and the person's words it went with.
                let results = self.render_results(entry.id, &news, cx);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(results)
                    .child(self.render_person_message(entry.id, words, attachments, None, cx))
                    .into_any_element()
            }
            EntryKind::User { text, attachments } => match letters::read_results(text) {
                Some(news) => self.render_results(entry.id, &news, cx),
                None => match letters::read_from_parent(text) {
                    Some((from, text)) => {
                        self.render_person_message(entry.id, &text, attachments, Some(&from), cx)
                    }
                    None => self.render_person_message(entry.id, text, attachments, None, cx),
                },
            },
            EntryKind::Text { text, .. } => {
                let state = self.markdown_state(entry.id, text, cx);
                let reply = entry.id.0;
                // The find bar's matches in it, and the line it scrolls to.
                let air = self.find_drawn(entry.id, &state, None, cx);
                div()
                    .debug_selector(move || format!("agent-reply-{reply}"))
                    .w_full()
                    .text_color(t.text.primary)
                    .child({
                        // A findings block is drawn as the Issues card.
                        let extensions = self.findings_extensions(cx);
                        self.markdown(
                            markdown::view_of(&state)
                                .selectable(true)
                                .markdown_extensions(extensions),
                            t.text.primary,
                            cx,
                        )
                    })
                    .when_some(air, |this, air| this.on_prepaint(air))
                    .into_any_element()
            }
            EntryKind::Thinking {
                text,
                streaming,
                duration,
            } => {
                let title = match (streaming, duration) {
                    (true, _) => "Thinking".to_string(),
                    (false, Some(duration)) if duration.as_secs() >= 1 => {
                        format!("Thought for {}", agent_tools::format_duration(*duration))
                    }
                    _ => "Thought".to_string(),
                };
                let open = self.toggled.get(&entry.id).copied().unwrap_or(false);
                let expandable = !text.trim().is_empty();
                let body = (expandable && self.step_shows(entry.id, false, open))
                    .then(|| SharedString::from(text.trim().to_string()).into_any_element());
                self.trace_step(
                    entry.id,
                    IconName::Brain,
                    title,
                    None,
                    Line {
                        running: *streaming,
                        error: false,
                        expandable,
                        open,
                        default_open: false,
                        steps: false,
                        keep_detail: false,
                    },
                    None,
                    body,
                    cx,
                )
            }
            EntryKind::Tool(tool) => match agent_tools::next_step(tool) {
                Some(step) => self.render_next_step(entry.id, &step, cx),
                None => child_tools::started_by(tool)
                    .filter(|_| depth == 0)
                    .and_then(|chat| self.render_started_chat(entry.id, chat, cx))
                    .unwrap_or_else(|| self.render_tool(entry.id, tool, depth, cx)),
            },
            // The worktree's setup: a step as the agent's are.
            EntryKind::Notice { .. } if self.setup.steps.contains_key(&entry.id) => {
                self.render_setup_step(entry.id, cx)
            }
            EntryKind::Notice { text, .. } if self.worktree.notes.contains_key(&entry.id) => {
                let note = self.worktree.notes[&entry.id].clone();
                self.render_worktree_note(entry.id, &note, text, cx)
            }
            // The chat went on with another profile.
            EntryKind::Notice { .. } if self.switch_line_at(entry.id).is_some() => {
                self.render_switch_line(entry.id, cx)
            }
            // A limit's error: its card at the turn's end says it instead, or the line of the
            // profile the chat went on with.
            EntryKind::Notice { .. }
                if self.limit_card_at(entry.id, cx).is_some() || self.limit_moved_on(entry.id) =>
            {
                div().into_any_element()
            }
            // A compaction, worded in the person's language; with a summary, it opens to it.
            EntryKind::Notice {
                level: Level::Info, ..
            } if self.session.thread().compaction(entry.id).is_some() => {
                let thread = self.session.thread();
                let text = thread
                    .compaction(entry.id)
                    .map(|compaction| usage::compaction_text(compaction, glint_ui::locale(cx)))
                    .unwrap_or_default();
                match thread.compaction_summary(entry.id).map(str::to_string) {
                    Some(summary) => self.render_compaction(entry.id, &text, &summary, cx),
                    None => div()
                        .w_full()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(SharedString::from(text))
                        .into_any_element(),
                }
            }
            EntryKind::Notice { level, text } => match level {
                Level::Info => div()
                    .w_full()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    // What came of a command of Codex's is worded in the person's language.
                    .child(SharedString::from(
                        match self.session.thread().command_note(entry.id) {
                            Some(note) => codex_commands::note_text(note, glint_ui::locale(cx)),
                            None => text.clone(),
                        },
                    ))
                    .into_any_element(),
                // shadcn: not the kit's `Alert`, which takes a plain text or its own `TextView`:
                // what an agent says of an error selects with the replies around it, and its
                // links open as theirs do.
                Level::Error => {
                    let notice = self.kept_text((entry.id, 0), text, cx);
                    Card::new(("agent-notice-card", entry.id.0))
                        .tinted(t.status.error)
                        .flex_row()
                        .child(div().pt(px(2.)).child(icon(
                            IconName::CircleAlert,
                            px(14.),
                            t.status.error,
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .text_color(t.text.primary)
                                .child(self.markdown(notice, t.text.primary, cx)),
                        )
                        .into_any_element()
                }
            },
            EntryKind::TurnEnd(end) => {
                let mut parts = Vec::new();
                if end.stopped {
                    parts.push("Stopped".to_string());
                } else if end.error.is_none() && end.duration.as_secs() >= 1 {
                    let time = agent_tools::format_duration(end.duration);
                    parts.push(match self.session.there() {
                        Some(there) => format!("Worked for {time} on {}", there.name),
                        None => format!("Worked for {time}"),
                    });
                }
                // What this turn cost at API rates (the CLI reports the chat's
                // running total; the turn is what it added). That is money only
                // on an account billed per use; the price says so when pointed
                // at, with the chat's total.
                let cost = end
                    .cost_usd
                    .filter(|cost| *cost >= 0.005)
                    .map(|cost| format!("${cost:.2}"));
                let explanation: SharedString = {
                    let turn = if self.sign_in.api_billing {
                        "This turn's cost, billed to your API account."
                    } else {
                        "This turn at API prices. On a subscription nothing is charged: it counts toward your plan's limits."
                    };
                    match end.session_cost_usd {
                        Some(total) => format!("{turn} This chat so far: ${total:.2}.").into(),
                        None => turn.into(),
                    }
                };
                // A limit stopped it: its card in place of the error.
                let limit = self
                    .limit_card_at(entry.id, cx)
                    .map(|card| self.render_limit_card(entry.id, card, cx));
                let moved_on = self.limit_moved_on(entry.id);
                let error = end
                    .error
                    .clone()
                    .filter(|error| !error.is_empty() && limit.is_none() && !moved_on);
                let summary = parts.join(" · ");
                // A Find Issues request answered with nothing at all.
                let no_issues = self.render_no_issues(entry.id, cx);
                // Fork, at the line's right.
                let fork = self.render_turn_fork(entry.id, cx);
                let id = entry.id.0;
                div()
                    .debug_selector(move || format!("agent-turn-end-{id}"))
                    .group(SharedString::from(format!("agent-turn-end-{id}")))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(no_issues)
                    .children(limit)
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .text_color(t.status.error)
                                .child(SharedString::from(error)),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .min_h(px(rewind::ACTIONS_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(t.font.ui_size_xs)
                                    .text_color(t.text.faint)
                                    .when(!summary.is_empty(), |row| row.child(summary.clone()))
                                    .when_some(cost, |row, cost| {
                                        row.when(!summary.is_empty(), |row| row.child("·")).child(
                                            div()
                                                .id(("agent-cost", entry.id.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(cost)
                                                .child(icon(IconName::Info, px(11.), t.text.faint))
                                                // A few short lines, not one across the
                                                // window: every tooltip wraps.
                                                .tip(move |_, _| {
                                                    glint_ui::tooltip(explanation.clone())
                                                }),
                                        )
                                    }),
                            )
                            .child(fork),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_tool(
        &mut self,
        id: EntryId,
        tool: &ToolCall,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A workflow's block follows its run.
        if tool.name == glint_agent::workflow::WORKFLOW_TOOL {
            return self.render_workflow(id, tool, cx);
        }
        let mut view = agent_tools::describe(tool, self.trace_root());
        if let Some(limit) = agent_tools::picture_limit(tool) {
            view.body = ToolBody::Text(codex_commands::picture_limit_text(
                limit,
                glint_ui::locale(cx),
            ));
        }
        let running = matches!(tool.status, ToolStatus::Preparing | ToolStatus::Running);
        let failed = tool.status == ToolStatus::Failed;
        let has_children = !tool.children.is_empty();
        let expandable = view.body != ToolBody::None || has_children;
        let default_open = opens_by_default(tool, &view);
        let open = self.toggled.get(&id).copied().unwrap_or(default_open);
        let body = (expandable && self.step_shows(id, false, open)).then(|| {
            let mut detail = Trace::new();
            if has_children && depth < 4 {
                for child in &tool.children {
                    detail = detail.child(self.render_entry(child, depth + 1, cx));
                }
            }
            match &view.body {
                ToolBody::None => detail,
                ToolBody::Picture(file) => {
                    detail.child(self.render_picture(id, tool, file.as_deref(), cx))
                }
                _ => detail.child(self.render_body(id, &view, cx)),
            }
            .into_any_element()
        });
        self.trace_step(
            id,
            tool_icon(view.kind),
            view.title.clone(),
            view.detail.clone(),
            Line {
                running,
                error: failed,
                expandable,
                open,
                default_open,
                steps: false,
                keep_detail: false,
            },
            view.path,
            body,
            cx,
        )
    }

    /// What an opened tool line shows.
    fn render_body(&mut self, id: EntryId, view: &ToolView, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        match &view.body {
            // A picture is drawn by its call (`render_picture`).
            ToolBody::None | ToolBody::Picture(_) => div().into_any_element(),
            ToolBody::Command { command, output } => {
                self.render_command(command, output, BODY_LINES, id.0, cx)
            }
            ToolBody::Diff(lines) => self.render_change(id, view, lines, cx),
            ToolBody::Text(text) => code_block(text, id.0, cx),
            ToolBody::Todos(todos) => todo_list(todos, &t),
            ToolBody::Markdown(text) => {
                let text = self.kept_text((id, 0), text, cx);
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(t.radius.md)
                    .border_1()
                    .border_color(t.border.subtle)
                    .text_color(t.text.secondary)
                    .child(self.markdown(text, t.text.secondary, cx))
                    .into_any_element()
            }
        }
    }

    /// A change to a file, opened: a header with the file's icon, its name and
    /// the lines the change spans (a click opens the file there), then the diff
    /// in the file's syntax colors.
    fn render_change(
        &mut self,
        id: EntryId,
        view: &ToolView,
        lines: &[DiffLine],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let shown = &lines[..lines.len().min(BODY_LINES)];
        let syntax = view
            .path
            .as_deref()
            .map(|path| self.diff_syntax(path, shown, cx));
        let mut block = div()
            .w_full()
            .rounded(t.radius.md)
            .bg(t.surface.editor)
            .border_1()
            .border_color(t.border.subtle)
            .overflow_hidden();
        if let Some(path) = &view.path {
            let name = agent_tools::file_name(path).to_owned();
            let path = PathBuf::from(path);
            let span = view.lines.map(|(first, last)| {
                if first == last {
                    format!("Ln {first}")
                } else {
                    format!("Ln {first}–{last}")
                }
            });
            let line = view.lines.map(|(first, _)| first);
            let group = SharedString::from(format!("agent-file-{}", id.0));
            block = block.child(
                div()
                    .id(("agent-file", id.0))
                    .debug_selector(|| format!("agent-file-{}", id.0))
                    .group(group.clone())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(10.))
                    .border_b_1()
                    .border_color(t.border.subtle)
                    .text_size(t.font.ui_size_sm)
                    .cursor_pointer()
                    .hover(|style| style.bg(t.surface.hover))
                    .active(|style| style.bg(t.surface.active))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AgentEvent::OpenFile {
                            path: path.clone(),
                            line,
                        });
                    }))
                    .child(FileIcon::for_path(&name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.primary)
                            .child(SharedString::from(name)),
                    )
                    .when_some(span, |this, span| {
                        this.child(
                            div()
                                .flex_none()
                                .text_color(t.text.faint)
                                .child(SharedString::from(span)),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_none()
                            .invisible()
                            .group_hover(group, |style| style.visible())
                            .child(icon(IconName::ExternalLink, px(12.), t.text.muted)),
                    ),
            );
        }
        block
            .child(diff_lines(
                code_key("diff", id.0),
                lines,
                syntax.as_deref(),
                &t,
            ))
            .into_any_element()
    }

    /// A command as a terminal shows it — `$`, then the command in the shell's
    /// syntax colors — and what it printed under it.
    /// A command as the shell gets it, then what it printed. Up to `lines`
    /// lines of the command are shown (`place`: see [`code_key`]).
    fn render_command(
        &mut self,
        command: &str,
        output: &str,
        lines: usize,
        place: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        // A long script is cut: only what is shown is parsed.
        let shown: Vec<&str> = command.lines().take(lines).collect();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        "shell command".hash(&mut hasher);
        shown.hash(&mut hasher);
        let key = hasher.finish();
        // The block's own key: what it shows and where.
        let place_key = code_key("command", key ^ place);
        let syntax = self.kept_syntax(
            key,
            || colors::Code::Lines {
                code: shown.join("\n"),
                language: "shellscript",
            },
            cx,
        );
        let mut block = div().w_full().min_w_0();
        for (index, line) in shown.iter().enumerate() {
            block = block.child(
                div()
                    .when(index == 0, |row| {
                        row.debug_selector(|| "agent-asked-first-line".into())
                    })
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.))
                            .text_color(t.text.faint)
                            .child(if index == 0 { "$" } else { " " }),
                    )
                    // A long command wraps: all of it is there to read.
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_color(t.syntax.text)
                            .child(code_line(place_key, index, line, syntax.get(index), &t)),
                    ),
            );
        }
        let total = command.lines().count();
        if total > lines {
            block = block.child(
                div()
                    .text_color(t.text.faint)
                    .child(format!("… {} more lines", total - lines)),
            );
        }
        if !output.is_empty() {
            block = block.child(
                div().mt(px(6.)).text_color(t.text.muted).child(
                    // After the command's own lines.
                    SelectableText::new(
                        code_id(place_key, 0xFFFF),
                        SharedString::from(clamp_lines(output, BODY_LINES)),
                    )
                    .document_order(code_order(place_key, 0xFFFF)),
                ),
            );
        }
        // What came of it is in the block too, and is not copied.
        let copy = glint_l10n::tr!(glint_ui::locale(cx), "Copy the Command");
        code_frame(
            ("agent-command", place_key),
            block,
            command.to_string(),
            copy,
            cx,
        )
        .into_any_element()
    }

    /// The syntax colors of a diff's lines, parsed the first time it is shown.
    fn diff_syntax(
        &mut self,
        path: &str,
        lines: &[DiffLine],
        cx: &mut Context<Self>,
    ) -> Rc<DiffSyntax> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        for line in lines {
            let kind: u8 = match line.kind {
                DiffKind::Context => 0,
                DiffKind::Added => 1,
                DiffKind::Removed => 2,
                DiffKind::Gap => 3,
            };
            kind.hash(&mut hasher);
            line.text.hash(&mut hasher);
        }
        let diff = || colors::Code::Diff {
            path: PathBuf::from(path),
            lines: lines.to_vec(),
        };
        self.kept_syntax(hasher.finish(), diff, cx)
    }

    /// Folds a permission request's detail away, or brings it back: the
    /// question and its buttons stay either way.
    pub fn toggle_request_detail(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if !self.asked_folded.remove(request_id) {
            self.asked_folded.insert(request_id.to_string());
        }
        cx.notify();
    }

    /// Whether a permission request shows its detail.
    pub fn shows_request_detail(&self, request_id: &str) -> bool {
        !self.asked_folded.contains(request_id)
    }

    /// A permission request's card. Its detail — the command, the diff, the
    /// plan — is at most `detail_height` tall and scrolls past that, so the
    /// answer's buttons stay in sight however long it is; the chevron in the
    /// card's title folds it away.
    fn render_permission(
        &mut self,
        pending: &PendingPermission,
        detail_height: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let request = &pending.request;
        let request_id = pending.request_id.clone();
        let card = Card::new("agent-permission").asks(t.accent.primary);
        if request.tool_name == "AskUserQuestion" {
            return self.render_question(card, pending, cx);
        }
        let question =
            agent_tools::permission_question(&request.tool_name, &request.input, self.trace_root());
        // What exactly it would do: the tool call's own body (a diff, a plan),
        // else the command, else the raw input.
        let preview = request
            .tool_use_id
            .as_deref()
            .and_then(|id| self.session.thread().tool(id))
            .map(|tool| agent_tools::describe(tool, self.trace_root()))
            .filter(|view| view.body != ToolBody::None);
        let detail = match (&preview, request.tool_name.as_str()) {
            (_, glint_agent::workflow::WORKFLOW_TOOL) => self.render_workflow_request(request, cx),
            (_, "Bash") => {
                let command = request
                    .input
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Some(self.render_command(command, "", ASKED_COMMAND_LINES, ASKED_PLACE, cx))
            }
            (Some(view), _) => Some(self.render_body(EntryId(u64::MAX), view, cx)),
            (None, _) => request
                .description
                .clone()
                .or_else(|| {
                    request
                        .input
                        .as_object()
                        .filter(|input| !input.is_empty())
                        .and_then(|_| serde_json::to_string_pretty(&request.input).ok())
                })
                .map(|text| code_block(&text, ASKED_PLACE, cx)),
        };
        // A long command says how long: the box under the question scrolls.
        let length = (request.tool_name == "Bash")
            .then(|| {
                request
                    .input
                    .get("command")
                    .and_then(Value::as_str)
                    .map_or(0, |command| command.lines().count())
            })
            .filter(|lines| *lines > 12)
            .map(|lines| format!("{lines} lines"));
        let shown = self.shows_request_detail(&request_id);
        let has_detail = detail.is_some();
        let detail = detail.filter(|_| shown);
        let fold_id = request_id.clone();
        let plan = request.tool_name == "ExitPlanMode";
        let input = request.input.clone();
        let suggestions = request.suggestions.clone();
        let allow_id = request_id.clone();
        let always_id = request_id.clone();
        let always_input = input.clone();
        let deny_id = request_id.clone();
        card.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(IconName::ShieldCheck, px(14.), t.accent.primary))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .child(SharedString::from(question)),
                )
                .child(div().flex_1())
                .when_some(length, |title, length| {
                    title.child(
                        div()
                            .flex_none()
                            .text_size(t.font.ui_size_xs)
                            .text_color(t.text.faint)
                            .child(length),
                    )
                })
                // Folds the detail away: a long one is in the way of the
                // conversation above.
                .when(has_detail, |title| {
                    title.child(
                        glint_ui::IconButton::new(
                            "agent-asked-fold",
                            if shown {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                        )
                        .tooltip(if shown {
                            "Hide the Detail"
                        } else {
                            "Show the Detail"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_request_detail(&fold_id, cx)
                        })),
                    )
                }),
        )
        .when_some(detail, |card, detail| {
            card.child(
                div()
                    .id(SharedString::from(format!("agent-asked-{request_id}")))
                    .debug_selector(|| "agent-asked-detail".into())
                    .w_full()
                    .max_h(detail_height)
                    .overflow_y_scroll()
                    .child(detail),
            )
        })
        // The buttons go onto a second line in a narrow panel rather than
        // past the card (Deny was clipped outside it at 240px).
        .child(
            div()
                .debug_selector(|| "agent-permission-buttons".into())
                .flex()
                .flex_wrap()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(
                    Button::new("agent-allow")
                        .primary()
                        .small()
                        .label(if plan { "Approve Plan" } else { "Allow" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.decide(
                                &allow_id,
                                Decision::Allow {
                                    input: input.clone(),
                                    permissions: Vec::new(),
                                },
                                cx,
                            );
                        })),
                )
                .when(!suggestions.is_empty() && !plan, |row| {
                    row.child(
                        Button::new("agent-always")
                            .outline()
                            .small()
                            .label("Always Allow")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decide(
                                    &always_id,
                                    Decision::Allow {
                                        input: always_input.clone(),
                                        permissions: suggestions.clone(),
                                    },
                                    cx,
                                );
                            })),
                    )
                })
                .child(
                    Button::new("agent-deny")
                        .ghost()
                        .small()
                        .label(if plan { "Keep Planning" } else { "Deny" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.decide(
                                &deny_id,
                                Decision::Deny {
                                    message: if plan {
                                        "The user wants to keep planning. Ask what to change."
                                            .into()
                                    } else {
                                        "The user declined this action.".into()
                                    },
                                    interrupt: false,
                                },
                                cx,
                            );
                        })),
                ),
        )
        .into_any_element()
    }

    /// Whether the chat shows the agent cards: it is blank, and not a past
    /// chat being read back.
    pub fn shows_agent_cards(&self) -> bool {
        self.is_blank() && self.opening.is_none()
    }

    /// The agents a blank chat can talk to, as cards: three in a row, one a
    /// line, or two lines each in a narrow island (see [`Arrangement`]). The
    /// chat's own is in the accent with its model menu; another shows the
    /// model it would start with, and a click makes it the chat's. A CLI that
    /// is not installed says so (once picked, the card under the field offers
    /// the install).
    fn render_agent_cards(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let current = self.pick();
        // As wide as the row was drawn last (here, or in any chat: a new
        // chat opens where the last one was); one a line until it is known,
        // as in the side panel where chats open.
        let width = match self.surface().cards_width.get() {
            width if width > px(0.) => width,
            _ => CARDS_WIDTH.with(Cell::get),
        };
        let arrangement = Arrangement::for_width(width);
        let stacked = arrangement != Arrangement::Row;
        // A card for each agent, and one for each of its profiles after it.
        let mut cards: Vec<AnyElement> = self
            .picks(cx)
            .into_iter()
            .enumerate()
            .map(|(ix, pick)| {
                let agent = pick.agent;
                let info = agents::info(agent, cx);
                let selected = pick == current;
                // A registry icon or a monogram in the agent's brand colour.
                let tint = brand::agent_color(agent, t.appearance, t.text.primary);
                let name: &'static str = match &pick.profile {
                    None => agent.as_str(),
                    // Kept for the card's ids, as an agent's are.
                    Some(profile) => agents::kept_id(&profile.id),
                };
                let label = pick.label(cx);
                // A profile's card says whose account it is under its name.
                let maker = match &pick.profile {
                    None => info.maker.clone(),
                    Some(_) => Some(SharedString::from(agent.product())),
                };
                // The model, as a select: the chat's own opens its menu.
                let select = |content: AnyElement, t: &glint_theme::Theme| {
                    div()
                        .debug_selector(move || format!("agent-card-select-{name}"))
                        .flex()
                        .items_center()
                        .min_w_0()
                        .h(px(26.))
                        .rounded(t.radius.md)
                        .border_1()
                        .border_color(if selected {
                            t.border.strong
                        } else {
                            t.border.subtle
                        })
                        .child(content)
                };
                let quiet = |label: String, icon_name: Option<IconName>, t: &glint_theme::Theme| {
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .when_some(icon_name, |chip, name| {
                            chip.child(icon(name, px(12.), t.text.faint))
                        })
                        .child(div().min_w_0().truncate().child(label))
                        .into_any_element()
                };
                let model = if let Some(label) = self.card_label(agent) {
                    select(quiet(label.into(), Some(IconName::ArrowDown), &t), &t)
                } else {
                    // Every card's model opens its menu; another agent's
                    // becomes the chat's as it opens (one click for both).
                    // The menu grows from the select's right edge into the
                    // panel, but on the first card of a row, near the panel's
                    // left edge, so it does not run into the edge.
                    let anchor = arrangement.menu_anchor(ix);
                    let id = SharedString::from(format!("agent-card-model-{name}"));
                    select(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(move || format!("agent-card-model-{name}"))
                            .child(self.model_menu(agent, id, anchor, None, None, cx))
                            .into_any_element(),
                        &t,
                    )
                };
                let check = selected.then(|| {
                    icon(IconName::CircleCheck, px(16.), t.accent.primary).into_any_element()
                });
                let title = div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .flex_1()
                    .min_w_0()
                    // One line each, whatever the width: cut with "…" only
                    // where the card cannot hold them.
                    .child(
                        div()
                            .debug_selector(move || format!("agent-card-name-{name}"))
                            .max_w_full()
                            .truncate()
                            .text_size(t.font.ui_size_lg)
                            .text_color(t.text.primary)
                            .child(label),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("agent-card-maker-{name}"))
                            .max_w_full()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .children(maker),
                    );
                let card = div()
                    .id(SharedString::from(format!("agent-card-{name}")))
                    .debug_selector(move || format!("agent-card-{name}"))
                    .rounded(t.radius.xl)
                    .border_1()
                    .map(|card| {
                        if selected {
                            let hovered =
                                glint_ui::style::selected_hover(&t, t.surface.selected_inactive);
                            card.border_color(t.accent.primary.alpha(0.7))
                                .bg(t.surface.selected_inactive)
                                .hover(move |style| style.bg(hovered))
                        } else {
                            card.border_color(t.border.subtle)
                                .cursor_pointer()
                                .hover(|style| style.border_color(t.border.strong))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_pick(pick.clone(), window, cx)
                                }))
                        }
                    });
                match arrangement {
                    // One line: the mark, the name, the model, the tick.
                    Arrangement::Line => card
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .child(agent_mark(info.mark, px(24.), tint, &t))
                        .child(title)
                        .child(div().flex_none().w(px(132.)).child(model))
                        .child(div().flex_none().w(px(16.)).children(check))
                        .into_any_element(),
                    // The mark, the name and the tick, then the model under
                    // them: in a row of three, or alone when the island is
                    // too narrow for the model beside the name.
                    Arrangement::Row | Arrangement::TwoLines => card
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .min_w_0()
                        .p(px(12.))
                        .when(arrangement == Arrangement::Row, |card| card.flex_1())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(agent_mark(
                                    info.mark,
                                    px(if stacked { 24. } else { 28. }),
                                    tint,
                                    &t,
                                ))
                                .child(title)
                                .children(check),
                        )
                        .child(model)
                        .into_any_element(),
                }
            })
            .collect();
        cards.push(self.render_add_agent_card(stacked, cx));
        // Three in a row, the last row filled out so every card keeps its
        // width; one under the other when narrow.
        let rows: Vec<AnyElement> = if stacked {
            cards
        } else {
            let mut rows = Vec::new();
            let mut cards = cards.into_iter().peekable();
            while cards.peek().is_some() {
                let mut row: Vec<AnyElement> = cards.by_ref().take(3).collect();
                while row.len() < 3 {
                    row.push(div().flex_1().min_w_0().into_any_element());
                }
                rows.push(div().flex().gap(px(8.)).children(row).into_any_element());
            }
            rows
        };
        let measured = self.surface().cards_width.clone();
        let view = cx.entity_id();
        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(rows)
            // How wide the row is: the next frame arranges the cards for it.
            .child(
                gpui_kit::canvas(
                    move |bounds, window, cx| {
                        let width = bounds.size.width;
                        if measured.get() == width {
                            return;
                        }
                        measured.set(width);
                        CARDS_WIDTH.with(|last| last.set(width));
                        // Drawn another way: again at once (the chat's view
                        // is cached, a refresh alone would not redraw it).
                        if Arrangement::for_width(width) != arrangement {
                            cx.notify(view);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    /// The mode menu's button label and rows: the permission modes of a
    /// built-in agent; an added agent's own modes in its words, then Run
    /// everything (Default and Run everything while it has listed none).
    /// The mode menu as it reads: the button's label, and each row's label,
    /// description and tick (tests).
    pub fn mode_menu(&self) -> (String, Vec<(String, String, bool)>) {
        let (label, rows) = self.mode_rows();
        let rows = rows
            .into_iter()
            .map(|row| (row.label, row.description, row.checked))
            .collect();
        (label, rows)
    }

    /// Picks the mode menu's row `index`, as a click on it does.
    pub fn pick_mode(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.mode_rows().1.into_iter().nth(index) {
            self.pick_mode_row(row.pick, cx);
        }
    }

    fn pick_mode_row(&mut self, pick: ModePick, cx: &mut Context<Self>) {
        match pick {
            ModePick::Permission(choice) => {
                self.session.set_agent_mode(None);
                self.set_mode(choice, cx);
                // The next chat starts in it, but never in Bypass permissions: running
                // everything without asking is picked again in each chat.
                let agent = self.session.agent();
                if choice != PermissionMode::Bypass
                    && !self.is_main_chat()
                    && agent.mode_setting().is_some()
                    && last_mode(agent, cx) != Some(choice)
                {
                    set_last_mode(agent, Some(choice), cx);
                    cx.emit(AgentEvent::ModePicked {
                        agent,
                        mode: choice,
                    });
                }
            }
            ModePick::AgentMode(value) => {
                self.session.set_agent_mode(Some(&value));
                self.set_mode(PermissionMode::Ask, cx)
            }
        }
    }

    fn mode_rows(&self) -> (String, Vec<ModeRow>) {
        let agent = self.session.agent();
        let mode = self.session.mode();
        let permission = |choice: PermissionMode| ModeRow {
            label: choice.label_for(agent).to_string(),
            description: choice.description_for(agent),
            checked: choice == mode,
            pick: ModePick::Permission(choice),
        };
        if agent.is_built_in() {
            let rows = PermissionMode::offered(agent)
                .iter()
                .map(|&choice| permission(choice))
                .collect();
            return (mode.label_for(agent).to_string(), rows);
        }
        let everything = permission(PermissionMode::Bypass);
        match self.session.agent_modes() {
            Some((modes, current)) if !modes.is_empty() => {
                let chosen = self.session.agent_mode().unwrap_or(current).to_string();
                let running_everything = mode == PermissionMode::Bypass;
                let mut label = None;
                let mut rows: Vec<ModeRow> = modes
                    .iter()
                    .map(|info| {
                        let checked = !running_everything && info.value == chosen;
                        if checked {
                            label = Some(info.name.clone());
                        }
                        ModeRow {
                            label: info.name.clone(),
                            description: info.description.clone(),
                            checked,
                            pick: ModePick::AgentMode(info.value.clone()),
                        }
                    })
                    .collect();
                let label = if running_everything {
                    everything.label.clone()
                } else {
                    label.unwrap_or_else(|| chosen.clone())
                };
                rows.push(everything);
                (label, rows)
            }
            _ => (
                mode.label_for(agent).to_string(),
                vec![permission(PermissionMode::Ask), everything],
            ),
        }
    }

    /// The card after the agents: adds one from the ACP registry (the host
    /// runs `glint.agent.addAgent`).
    fn render_add_agent_card(&self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let size = px(if stacked { 24. } else { 28. });
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(t.radius.md)
            .border_1()
            .border_color(t.border.strong)
            .child(icon(IconName::Plus, px(14.), t.text.primary));
        let title = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(t.font.ui_size_lg)
                    .text_color(t.text.primary)
                    .child("Add Agent"),
            )
            .child(
                div()
                    .truncate()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child("From the ACP registry"),
            );
        let card = div()
            .id("agent-card-add")
            .debug_selector(|| "agent-card-add".into())
            .text_left()
            .rounded(t.radius.xl)
            .border_1()
            .border_dashed()
            .border_color(t.border.strong)
            .cursor_pointer()
            .hover(|style| style.bg(t.surface.hover))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentEvent::AddAgent)));
        if stacked {
            card.flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .child(mark)
                .child(title)
                .into_any_element()
        } else {
            card.flex()
                .items_center()
                .gap(px(10.))
                .flex_1()
                .min_w_0()
                .p(px(12.))
                .child(mark)
                .child(title)
                .into_any_element()
        }
    }

    /// The model menu (the chat's model, its effort, Claude Code's fast mode),
    /// as a button named after the model; it opens towards `anchor`. Under the
    /// field it is at most `max_width` wide and `height` high, its bolt 14px as
    /// the row's icons; a card's (`None`) keeps the kit's sizes.
    fn model_menu(
        &self,
        agent: Agent,
        id: SharedString,
        anchor: Anchor,
        max_width: Option<gpui_kit::Pixels>,
        height: Option<gpui_kit::Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let this = cx.entity().downgrade();
        let ModelChoices {
            model,
            effort,
            fast,
            never_fast,
            cooling,
            model_label,
            default_is,
            listed,
            more,
            effort_levels,
            effort_titles,
            offers_fast,
            offers_effort,
            ultracode,
            no_ultracode,
        } = self.model_choices(agent, cx);
        let long = listed.len() > 14;
        // A chosen effort shows after the model, in the accent: "Opus 5.5 (Extra)".
        let effort_tag = effort
            .as_deref()
            .map(|level| format!("({})", effort_title(&effort_titles, level)));
        let model_menu = Button::new(id)
            .ghost()
            .xsmall()
            .when_some(height, |button, height| button.h(height))
            .min_w_0()
            .when_some(max_width, |button, width| button.max_w(width))
            // Fast mode on: a bolt before the model's name. Under the field it is
            // 14px as the row's icons; the kit's own icon in an extra-small button,
            // as on a card, is 12px. So the bolt and the name are children, and the
            // name is given to screen readers too.
            .when(fast && !never_fast, |button| {
                let side = if height.is_some() { px(14.) } else { px(12.) };
                button.child(
                    div()
                        .debug_selector(|| "agent-model-fast".into())
                        .flex_none()
                        .child(glint_kit::Icon::new(IconName::Zap).size(side)),
                )
            })
            // Ultracode on: its icon after the bolt, as big as the bolt.
            .when(ultracode, |button| {
                let side = if height.is_some() { px(14.) } else { px(12.) };
                button.child(
                    div()
                        .debug_selector(|| "agent-model-ultracode".into())
                        .flex_none()
                        .child(glint_kit::Icon::new(IconName::Network).size(side)),
                )
            })
            .accessibility_label(model_label.clone())
            .child(div().min_w_0().truncate().child(model_label))
            .when_some(effort_tag, |button, tag| {
                button.child(
                    div()
                        .debug_selector(|| "agent-model-effort".into())
                        .min_w_0()
                        .truncate()
                        .text_color(t.accent.primary)
                        .child(tag),
                )
            })
            .dropdown_caret(true)
            .says(match (cooling, ultracode) {
                (true, true) => {
                    "Model and effort · Fast mode is paused after a rate limit · Ultracode on"
                }
                (true, false) => "Model and effort · Fast mode is paused after a rate limit",
                (false, true) => "Model and effort · Ultracode on",
                (false, false) => "Model and effort",
            })
            .dropdown_menu_with_anchor(anchor, move |mut menu, window, cx| {
                let locale = glint_ui::locale(cx);
                let pick = |info: &ModelInfo, title: String| {
                    let this = this.clone();
                    let value = info.value.clone();
                    PopupMenuItem::new(title)
                        .checked(info.value == model)
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.pick_model(agent, &value, window, cx))
                                .ok();
                        })
                };
                // The CLI's own choice, then the current models.
                {
                    let this = this.clone();
                    let detail = default_is.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .debug_selector(|| "agent-model-menu-default".into())
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(glint_l10n::tr!(glint_ui::locale(cx), "Default"))
                                .when_some(detail.clone(), |row, detail| {
                                    row.child(note(detail, cx))
                                })
                        })
                        .checked(model == "default")
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| {
                                this.pick_model(agent, "default", window, cx)
                            })
                            .ok();
                        }),
                    );
                }
                for info in &listed {
                    menu = menu.item(pick(info, info.title()));
                }
                let titles = effort_titles.clone();
                let effort_heading = match effort.as_deref() {
                    Some(level) => glint_l10n::tr!(
                        locale,
                        "Effort: {level}",
                        level = effort_title(&titles, level)
                    ),
                    None => glint_l10n::tr!(locale, "Effort").to_string(),
                };
                if offers_effort {
                    menu = menu.separator();
                    menu = menu.submenu(effort_heading, window, cx, {
                        let this = this.clone();
                        let effort = effort.clone();
                        let levels = effort_levels.clone();
                        move |mut sub, _, _| {
                            // The chosen level in the accent, as on the button.
                            let set = |level: Option<String>, title: String, checked: bool| {
                                let this = this.clone();
                                let accent = checked && level.is_some();
                                PopupMenuItem::element(move |_, cx| {
                                    let t = glint_theme::theme(cx);
                                    div()
                                        .when(accent, |row| row.text_color(t.accent.primary))
                                        .child(title.clone())
                                })
                                .checked(checked)
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |this, cx| {
                                        this.pick_effort(agent, level.as_deref(), window, cx)
                                    })
                                    .ok();
                                })
                            };
                            sub = sub.item(set(
                                None,
                                glint_l10n::tr!(locale, "Default").into(),
                                effort.is_none(),
                            ));
                            for level in &levels {
                                sub = sub.item(set(
                                    Some(level.clone()),
                                    effort_title(&titles, level),
                                    effort.as_deref() == Some(level.as_str()),
                                ));
                            }
                            sub
                        }
                    });
                }
                if !more.is_empty() {
                    menu = menu.separator();
                    menu = menu.submenu(glint_l10n::tr!(locale, "More models"), window, cx, {
                        let this = this.clone();
                        let more = more.clone();
                        let model = model.clone();
                        move |mut sub, _, _| {
                            for info in &more {
                                let this = this.clone();
                                let value = info.value.clone();
                                sub = sub.item(
                                    PopupMenuItem::new(info.title())
                                        .checked(info.value == model)
                                        .on_click(move |_, window, cx| {
                                            this.update(cx, |this, cx| {
                                                this.pick_model(agent, &value, window, cx)
                                            })
                                            .ok();
                                        }),
                                );
                            }
                            sub
                        }
                    });
                }
                // Fast mode, as in the Claude Code app: faster output where
                // the model has it, for this chat.
                if offers_fast {
                    menu = menu.separator();
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::new(if cooling {
                            glint_l10n::tr!(locale, "Fast mode (paused)")
                        } else {
                            glint_l10n::tr!(locale, "Fast mode")
                        })
                        .icon(IconName::Zap)
                        .checked(fast)
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| {
                                this.make_agent(agent, window, cx);
                                this.set_fast(!fast, cx)
                            })
                            .ok();
                        }),
                    );
                }
                // Ultracode, Claude Code's own: in one group with Fast mode.
                if agent == Agent::Claude {
                    if !offers_fast {
                        menu = menu.separator();
                    }
                    let this = this.clone();
                    let why = no_ultracode
                        .as_ref()
                        .map(|why| ultracode_unavailable(locale, why));
                    let dimmed = why.is_some();
                    let name = match &why {
                        Some(why) => format!("Ultracode, {why}"),
                        None => "Ultracode".into(),
                    };
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .debug_selector(|| "agent-model-menu-ultracode".into())
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child("Ultracode")
                                .when_some(why.clone(), |row, why| row.child(note(why, cx)))
                        })
                        .accessibility_label(name)
                        .icon(IconName::Network)
                        .checked(ultracode)
                        .disabled(dimmed)
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| {
                                this.make_agent(agent, window, cx);
                                this.set_ultracode(!ultracode, cx)
                            })
                            .ok();
                        }),
                    );
                }
                let menu = menu.min_w(px(200.));
                // Cursor lists dozens of models: the menu scrolls.
                if long {
                    menu.max_h(px(480.)).scrollable(true)
                } else {
                    menu
                }
            });
        let this = cx.entity().downgrade();
        model_menu
            .on_open_change(move |open, window, cx| {
                if *open {
                    this.update(cx, |this, cx| {
                        this.make_agent(agent, window, cx);
                        // Claude Code lists its models as it starts: the menu has them
                        // from the next time it opens.
                        this.list_commands();
                        // What the menu shows of ultracode is asked again.
                        this.session.read_settings();
                    })
                    .ok();
                }
            })
            .into_any_element()
    }

    /// What the chat's model menu offers besides the models: the effort
    /// levels by their titles (`None`: no Effort ▸) and Fast mode with its
    /// state (`None`: not offered) (tests).
    pub fn model_menu_extras(&self, cx: &App) -> (Option<Vec<String>>, Option<bool>) {
        let choices = self.model_choices(self.session.agent(), cx);
        let efforts = choices.offers_effort.then(|| {
            choices
                .effort_levels
                .iter()
                .map(|level| choices.effort_title(level))
                .collect()
        });
        (efforts, choices.offers_fast.then_some(choices.fast))
    }

    /// The model menu's Ultracode row: whether it is ticked, and why it is dimmed, if it is; `None`
    /// where the chat's agent has no such row (tests).
    pub fn ultracode_row(&self, cx: &App) -> Option<(bool, Option<String>)> {
        let agent = self.session.agent();
        let choices = self.model_choices(agent, cx);
        (agent == Agent::Claude).then(|| {
            let why = choices.no_ultracode.as_ref();
            (
                choices.ultracode,
                why.map(|why| ultracode_unavailable(glint_ui::locale(cx), why)),
            )
        })
    }

    /// What `agent`'s model menu offers, and what is chosen in it.
    fn model_choices(&self, agent: Agent, cx: &App) -> ModelChoices {
        // The chat's own agent runs as its session says; another one (on a
        // blank chat's cards) as it would start: the model and the effort
        // picked last for it, among the models this run knows it has.
        let own = agent == self.session.agent();
        let (model, effort, fast, models) = if own {
            (
                self.session.model().to_string(),
                self.session.effort().map(str::to_string),
                self.session.fast(),
                self.session.models().to_vec(),
            )
        } else {
            let picked = last_picked(agent, cx);
            (
                picked.named_model().unwrap_or("default").to_string(),
                picked.effort,
                false,
                glint_agent::known_models(agent),
            )
        };
        // Another agent's card on a blank chat: as a chat with it would start.
        let (ultracode, no_ultracode) = if own {
            (self.session.ultracode(), self.session.no_ultracode())
        } else if agent == Agent::Claude {
            let mut session =
                Session::with_agent(agent, self.session.cwd(), self.program_for(agent));
            start_as_picked(&mut session, cx);
            (session.ultracode(), session.no_ultracode())
        } else {
            (false, None)
        };
        // Paused after a rate limit: the CLI says so after a turn.
        let cooling = own && fast && self.session.thread().fast_mode_state() == Some("cooldown");
        // Claude's current models as the CLI listed them, and the earlier ones.
        let (current, mut more) = match agent {
            Agent::Claude => claude_models(&models),
            Agent::Codex | Agent::Cursor | Agent::Added(_) => (Vec::new(), Vec::new()),
        };
        let chosen = models
            .iter()
            .chain(&current)
            .chain(&more)
            .find(|info| info.value == model)
            .cloned();
        let model_label = chosen
            .as_ref()
            .map(|info| info.title())
            .unwrap_or_else(|| glint_agent::model_title(agent, &model));
        // What the CLI's own default stands for ("Opus 4.8 (1M)").
        let default_is = models
            .iter()
            .find(|info| info.value == "default")
            .and_then(|info| {
                current
                    .iter()
                    .find(|known| Some(&known.value) == info.resolved_id.as_ref())
                    .map(|known| known.title())
                    .or_else(|| info.resolved())
            });
        // The models under Default: Claude's current ones, or those Codex's
        // server (or an ACP agent) listed.
        let listed: Vec<ModelInfo> = match agent {
            Agent::Claude => current.clone(),
            Agent::Codex | Agent::Cursor | Agent::Added(_) => models
                .iter()
                .filter(|info| info.value != "default")
                .cloned()
                .collect(),
        };
        // An ACP agent's own efforts (its `thought_level` option) and Fast
        // mode (a boolean `speed` option), once its session says it has them.
        let acp_own = own && agent.speaks_acp();
        // A picked effort shows as the agent runs: it may have switched by itself, and another
        // model may not have that level, or none, nor Fast mode.
        let opened = acp_own && self.session.agent_has_opened();
        let effort = match self.session.agent_efforts() {
            Some((_, current)) if opened => effort.map(|_| current.to_owned()),
            _ => effort.filter(|_| !opened),
        };
        let effort_titles: Vec<(String, String)> = if acp_own {
            self.session
                .agent_efforts()
                .map(|(levels, _)| {
                    levels
                        .iter()
                        .map(|info| (info.value.clone(), info.name.clone()))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let agent_fast = if acp_own {
            self.session.agent_fast()
        } else {
            None
        };
        let effort_levels: Vec<String> = match chosen.as_ref().map(|info| &info.effort_levels) {
            _ if agent.speaks_acp() => effort_titles
                .iter()
                .map(|(value, _)| value.clone())
                .collect(),
            Some(levels) if !levels.is_empty() => levels.clone(),
            // Codex's default: the levels its models take.
            _ if agent == Agent::Codex && !listed.is_empty() => listed[0].effort_levels.clone(),
            _ => EFFORT_LEVELS
                .iter()
                .map(|level| level.to_string())
                .collect(),
        };
        // Earlier models, then the CLI's own aliases that name something else
        // (Claude Code; Codex lists what it has).
        for alias in &models {
            let title = alias.title();
            let known = agent != Agent::Claude
                || alias.value == "default"
                || more.iter().any(|info| info.title() == title)
                || current.iter().any(|info| info.title() == title);
            if !known {
                more.push(alias.clone());
            }
        }
        // Default is left out: with fast mode on, Claude Code starts it on a model
        // that has it.
        let never_fast =
            model != "default" && chosen.as_ref().and_then(|info| info.fast_mode) == Some(false);
        ModelChoices {
            model,
            effort,
            fast: agent_fast.unwrap_or(fast && !opened),
            never_fast,
            cooling,
            model_label,
            default_is,
            listed,
            more,
            offers_effort: match agent {
                Agent::Claude | Agent::Codex => true,
                // What the agent offers; nothing until its session says.
                Agent::Cursor | Agent::Added(_) => !effort_levels.is_empty(),
            },
            effort_levels,
            effort_titles,
            offers_fast: match agent {
                // Kept while it is on, so it can be turned off.
                Agent::Claude => fast || !never_fast,
                Agent::Codex => false,
                Agent::Cursor | Agent::Added(_) => agent_fast.is_some(),
            },
            ultracode,
            no_ultracode,
        }
    }

    /// Makes `agent` the chat's, if it is another one (a blank chat's card).
    fn make_agent(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>) {
        if agent != self.session.agent() {
            self.set_agent(agent, window, cx);
        }
    }

    /// A model picked in `agent`'s menu: the chat talks to `agent` with it.
    fn pick_model(
        &mut self,
        agent: Agent,
        model: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.make_agent(agent, window, cx);
        self.set_model(model, cx);
    }

    /// An effort picked in `agent`'s menu.
    fn pick_effort(
        &mut self,
        agent: Agent,
        effort: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.make_agent(agent, window, cx);
        self.set_effort(effort, cx);
    }

    fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        // The row under the field is one line of one height: +,
        // the menus and the microphone are an icon button's height with 14px icons, and
        // Send, the one filled button, is 4px taller. Each of them sits in a slot as tall
        // as Send, its middle on the slot's, so all share one middle line.
        let (item, line) = composer_heights(&t);
        // The worktree's setup runs in the chat's place: the field's Stop ends it. Between two
        // turns of a goal the agent goes on by itself: Stop is there too.
        let running = self.turn_runs() || self.setup_running() || self.starts_there();
        let input = self.surface().input.clone();
        let empty = self.draft.trim().is_empty() && self.attachments.is_empty();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let chips: Vec<AnyElement> = self
            .attachments
            .clone()
            .iter()
            .map(|attachment| self.attachment_chip(attachment, true, cx))
            .collect();
        // The + menu: what the Claude Code app's has.
        let skills = self.skills_offered(cx).map(|skill| skill.name.clone());
        let commands: Vec<String> = self
            .session
            .commands()
            .iter()
            .map(|command| command.name.clone())
            .chain(skills)
            .collect();
        let agent = self.session.agent();
        // Slash commands are Claude Code's own, an ACP agent's where it lists some (they go as the
        // message's text), Codex's three that Glint runs for it, and the skills Glint sends to any
        // agent.
        let slash_commands = agent == Agent::Claude || !commands.is_empty();
        let mcp_rows = self.mcp_menu_rows(cx);
        let mcp_own = self.agent_mcp_servers();
        let add_menu = glint_ui::IconMenuButton::new("agent-add", IconName::Plus)
            .tooltip("Add files, photos, a folder or a command")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, {
                let this = cx.entity().downgrade();
                let focus = self.focus_handle.clone();
                move |menu, window, cx| {
                    let locale = glint_ui::locale(cx);
                    let menu = menu
                        .returns_focus_to(focus.clone())
                        .item(
                            action_row(
                                glint_l10n::tr!(locale, "Add Files or Photos"),
                                Box::new(AttachFiles),
                                &focus,
                                window,
                                cx,
                            )
                            .icon(IconName::Paperclip),
                        )
                        .item(
                            action_row(
                                glint_l10n::tr!(locale, "Add Folder"),
                                Box::new(AttachFolder),
                                &focus,
                                window,
                                cx,
                            )
                            .icon(IconName::Folder),
                        );
                    // Glint's MCP servers in this chat, with their ticks.
                    let menu = {
                        let (this, rows, own) = (this.clone(), mcp_rows.clone(), mcp_own.clone());
                        menu.submenu_with_icon(
                            Some(IconName::Server.into()),
                            glint_l10n::tr!(locale, "MCP Servers"),
                            window,
                            cx,
                            move |sub, _, _| {
                                Self::mcp_submenu(
                                    this.clone(),
                                    rows.clone(),
                                    own.clone(),
                                    agent,
                                    sub,
                                    locale,
                                )
                            },
                        )
                    };
                    if !slash_commands {
                        return menu;
                    }
                    let menu = menu.separator();
                    let insert = |this: WeakEntity<Self>, text: String| {
                        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                            this.update(cx, |this, cx| this.insert_into_prompt(&text, window, cx))
                                .ok();
                        }
                    };
                    if commands.is_empty() {
                        // The CLI lists its commands once it runs.
                        return menu.item(
                            PopupMenuItem::new(glint_l10n::tr!(locale, "Slash Commands"))
                                .icon(IconName::SquareSlash)
                                .on_click(insert(this.clone(), "/".into())),
                        );
                    }
                    let (this, commands) = (this.clone(), commands.clone());
                    let slash = Some(IconName::SquareSlash.into());
                    menu.submenu_with_icon(
                        slash,
                        glint_l10n::tr!(locale, "Slash Commands"),
                        window,
                        cx,
                        move |mut sub, _, _| {
                            for command in &commands {
                                sub = sub.item(
                                    PopupMenuItem::new(format!("/{command}"))
                                        .on_click(insert(this.clone(), format!("/{command} "))),
                                );
                            }
                            sub.max_h(px(360.)).scrollable(true)
                        },
                    )
                }
            });
        let paste = {
            let this = cx.entity().downgrade();
            move |item: &ClipboardItem, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.attach_clipboard(item, cx))
                    .unwrap_or(false)
            }
        };
        let this = cx.entity().downgrade();
        // The agent the chat talks to. Another one is picked in ⇧⌘P ("Agent: Claude", "Agent:
        // Gemini CLI"): the name opens it there. It is in the agent's brand colour, as the brand
        // gives it.
        let brand = self.name_color(cx);
        // The room for the menus under the field, as drawn last.
        let room = Some(self.surface().menus_width.get()).filter(|width| *width > px(0.));
        // The agents, the chat's ticked: another one opens a chat of its own beside this one, as a
        // chat with a conversation keeps its agent. Under them, "Continue in…" carries this
        // conversation over to another installed agent. Each agent's profiles are under it: "Claude
        // Code", "Claude · work".
        let picked = self.pick();
        let agent_label = SharedString::from(picked.label(cx));
        // A main chat with a conversation lists its own alone: another row would open an ordinary
        // chat, and "Continue in…" keeps it the main one.
        let kept = self.is_main_chat() && !self.is_blank();
        let agent_rows: Vec<(agents::Pick, SharedString)> = self
            .picks(cx)
            .into_iter()
            .filter(|pick| !kept || *pick == picked)
            .map(|pick| {
                let title = SharedString::from(pick.title(cx));
                (pick, title)
            })
            .collect();
        let continue_rows: Vec<(Agent, SharedString)> = self
            .continue_targets(cx)
            .into_iter()
            .map(|agent| (agent, SharedString::from(agent.product())))
            .collect();
        let continue_blocked = self
            .continue_blocked(glint_ui::locale(cx))
            .map(SharedString::from);
        let agent_menu = Button::new("agent-agent")
            .ghost()
            .xsmall()
            .h(item)
            .min_w_0()
            .when_some(room, |button, width| button.max_w(width))
            .child(
                div()
                    .debug_selector(|| "agent-agent-name".into())
                    .min_w_0()
                    .truncate()
                    .text_color(brand)
                    .child(agent_label.clone()),
            )
            .says("Agent");
        // The menus' rows are built once for the menu's button and for the row's "…", where a menu
        // that does not fit the row is a submenu.
        let agent_items: MenuItems = Rc::new({
            let this = this.clone();
            move |mut menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let locale = glint_ui::locale(cx);
                for (row, label) in agent_rows.clone() {
                    let this = this.clone();
                    let checked = row == picked;
                    // Every row starts at the same edge: an agent's row is named after its
                    // default profile, so a second profile is its peer, not its child, and an
                    // indent made it look out of place (the owner, 2026-12-18).
                    let item = PopupMenuItem::new(label);
                    menu = menu.item(item.checked(checked).on_click(move |_, window, cx| {
                        let row = row.clone();
                        this.update(cx, |this, cx| this.set_pick(row, window, cx))
                            .ok();
                    }));
                }
                if continue_rows.is_empty() {
                    return menu;
                }
                menu = menu.separator();
                let title = glint_l10n::tr!(locale, "Continue in…");
                match continue_blocked.clone() {
                    // Only between turns: dimmed, with why.
                    Some(why) => {
                        menu = menu.item(dimmed_row("agent-continue-in-dimmed", title, why));
                    }
                    None => {
                        let rows = continue_rows.clone();
                        let this = this.clone();
                        menu = menu.submenu(title, window, cx, move |mut menu, _, _| {
                            for (target, label) in rows.clone() {
                                let this = this.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        this.update(cx, |this, cx| {
                                            this.continue_in(target, window, cx)
                                        })
                                        .ok();
                                    },
                                ));
                            }
                            menu
                        });
                    }
                }
                menu
            }
        });
        let agent_menu = agent_menu.dropdown_menu_with_anchor(Anchor::BottomLeft, {
            let items = agent_items.clone();
            move |menu, window, cx| items(menu, window, cx)
        });
        // The menus open upwards (the field sits at the bottom of the window)
        // and tick the chosen row on the right, as the Claude Code app does.
        let (mode_label, mut mode_rows) = self.mode_rows();
        // The chats a main chat starts may do no more than it may.
        if let Some(note) = self.chats_only_read(glint_ui::locale(cx)) {
            for row in mode_rows.iter_mut().filter(|row| row.checked) {
                row.description = note.to_owned();
            }
        }
        let mode_menu = Button::new("agent-mode")
            .ghost()
            .xsmall()
            .h(item)
            .min_w_0()
            .when_some(room, |button, width| button.max_w(width))
            .label(mode_label.clone())
            .dropdown_caret(true)
            .says("What the agent may do without asking");
        let mode_items: MenuItems = Rc::new({
            let this = this;
            move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                for row in mode_rows.clone() {
                    let this = this.clone();
                    let (label, description) = (row.label.clone(), row.description.clone());
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            described(label.clone(), description.clone(), cx).w(px(MENU_WIDTH))
                        })
                        .checked(row.checked)
                        .on_click(move |_, _, cx| {
                            let pick = row.pick.clone();
                            this.update(cx, |this, cx| this.pick_mode_row(pick, cx))
                                .ok();
                        }),
                    );
                }
                menu
            }
        });
        let mode_menu = mode_menu.dropdown_menu_with_anchor(Anchor::BottomLeft, {
            let items = mode_items.clone();
            move |menu, window, cx| items(menu, window, cx)
        });
        // Local or Worktree, after the model's.
        let (where_menu, where_label, where_items) = self.render_where_menu(item, cx);
        let usage_part = self.render_usage(cx);
        let usage_least = if usage_part.is_some() {
            self.usage_least_width()
        } else {
            px(0.)
        };
        let nearly_full = self.render_nearly_full(cx);
        let goal = self.render_goal(window, cx);
        // A menu under the field: as wide as its label, at most the row. A button of the kit never
        // shrinks; one wider than the row is clipped here rather than reaching the microphone. The
        // row under the field is one line at every width, as Orca's and T3 Code's are: + at the
        // left, the microphone and Send at the right are always there, the model menu (with Follow
        // and the usage) takes what is left, and the where, mode and agent menus give way, the
        // agent's first, into "…", where each is a submenu. Each part's width is measured as drawn;
        // one given way keeps the width it had.
        let widths = self.surface().row_widths.clone();
        let measured = |name: &'static str| widths.borrow().get(name).copied().unwrap_or(px(0.));
        let view = cx.entity_id();
        let measure = move |name: &'static str,
                            widths: Rc<
            std::cell::RefCell<HashMap<&'static str, gpui_kit::Pixels>>,
        >| {
            gpui_kit::canvas(
                move |bounds, window, cx| {
                    let width = bounds.size.width;
                    if widths.borrow_mut().insert(name, width) != Some(width) {
                        cx.notify(view);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        // A menu under the field, as wide as its label.
        let fits = {
            let widths = widths.clone();
            move |name: &'static str, menu: AnyElement| {
                div()
                    .debug_selector(move || format!("agent-row-{name}"))
                    .relative()
                    .h(line)
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(menu)
                    .child(measure(name, widths.clone()))
            }
        };
        // A blank chat's cards pick the agent and the model: not here too.
        let cards = self.shows_agent_cards();
        let dictation_bar = self.render_dictation_bar(cx);
        // As big as + and the menus: a circle an icon button high.
        // An icon button of the toolbar size, as big as + and the menus beside it.
        let mic = div()
            .debug_selector(|| "agent-dictate".into())
            .flex_none()
            .child(
                glint_ui::IconButton::new("agent-dictate", IconName::Mic)
                    .icon_selector("agent-dictate-icon")
                    .tooltip("Dictate")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx))),
            );
        // Kit's round buttons: Stop in the text's color while a turn runs (as Claude's),
        // Send primary, disabled while the field is empty.
        let send = Button::new("agent-send")
            .size(ButtonSize::Icon)
            .w(line)
            .h(line)
            .rounded(line / 2.)
            .map(|button| {
                if running {
                    button
                        .colors(
                            t.text.primary,
                            t.text.primary.opacity(0.8),
                            t.surface.editor,
                        )
                        .says("Stop (Esc)")
                        .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                        .child(div().debug_selector(|| "agent-stop".into()).child(icon(
                            IconName::Square,
                            px(10.),
                            t.surface.editor,
                        )))
                } else if empty {
                    button.secondary().disabled(true).child(icon(
                        IconName::ArrowUp,
                        px(14.),
                        t.text.faint,
                    ))
                } else {
                    button
                        .primary()
                        .says("Send (Enter)")
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                        .child(icon(IconName::ArrowUp, px(14.), t.accent.on_fill))
                }
            });
        let send = div()
            .debug_selector(|| "agent-send".into())
            .flex_none()
            .child(send);
        // A chat with no folder runs no dev server: it has no Preview. Nor has one whose agent works
        // on another machine: the servers would run here.
        let here = !self.runs_elsewhere();
        let preview = (here && self.root.is_some()).then(|| self.render_preview_button(cx));
        // Following the agent through its files, after the model menu. The files of another machine
        // are not open here.
        let follow = here.then(|| self.render_follow_button(cx));
        let slash = self.slash_sections(cx);
        let slash_list = (!slash.is_empty()).then(|| self.render_slash(&slash, cx));
        // The menus that give way, in the order they stay: where, mode, the agent's name.
        let mut giving: Vec<(&'static str, SharedString, MenuItems, AnyElement)> = Vec::new();
        // A main chat works in the project's folder: there is nothing to pick.
        if !self.is_main_chat() {
            giving.push(("where", where_label, where_items, where_menu));
        }
        giving.push((
            "mode",
            SharedString::from(mode_label),
            mode_items,
            mode_menu.into_any_element(),
        ));
        if !cards {
            giving.push((
                "agent",
                agent_label,
                agent_items,
                agent_menu.into_any_element(),
            ));
        }
        let gap = px(2.);
        // The model's part at its least: the model menu, Follow, the usage at its shortest.
        // usage_least, when measured, is the whole part at its shortest (the model menu
        // and Follow included).
        let model_least = if usage_least > px(0.) {
            usage_least
        } else if cards {
            measured("follow")
        } else {
            measured("model") + measured("follow")
        };
        let row_room = measured("row");
        let shown = if row_room > px(0.) {
            glint_ui::fit(
                row_room,
                &glint_ui::FitWidths {
                    lead: model_least,
                    lead_short: model_least,
                    actions: giving
                        .iter()
                        .map(|(name, ..)| (measured(name), measured(name)))
                        .collect(),
                    // +, then preview, the microphone and Send, and the menus' 4px from
                    // the microphone.
                    fixed: measured("add") + measured("right") + gap * 2. + px(4.),
                    gap,
                    more: t.metrics.icon_button,
                },
            )
        } else {
            glint_ui::Fit::Whole
        };
        let keep = shown.shown(giving.len());
        let mut in_row: HashMap<&'static str, AnyElement> = HashMap::new();
        let mut hidden: Vec<(SharedString, MenuItems)> = Vec::new();
        for (index, (name, label, items, element)) in giving.into_iter().enumerate() {
            if index < keep {
                in_row.insert(name, fits(name, element).into_any_element());
            } else {
                hidden.push((label, items));
            }
        }
        // With every menu in "…" the model's label gives way to it and to Follow: what is
        // left of the row is the model's.
        let beside_model = (keep == 0 && !hidden.is_empty()).then(|| t.metrics.icon_button + gap);
        let model_room = room.map(|room| match beside_model {
            Some(more) => (room - more - measured("follow")).max(px(0.)),
            None => room,
        });
        let model_menu = self.model_menu(
            agent,
            "agent-model".into(),
            Anchor::BottomLeft,
            model_room,
            Some(item),
            cx,
        );
        // In "…" as they stand in the row: the agent, the mode, where.
        hidden.reverse();
        let more = (!hidden.is_empty()).then(|| {
            let tooltip = glint_l10n::tr!(glint_ui::locale(cx), "More Actions").to_string();
            div()
                .debug_selector(|| "agent-row-more".into())
                .h(line)
                .flex()
                .flex_none()
                .items_center()
                .child(
                    glint_ui::IconMenuButton::new("agent-row-more", IconName::Ellipsis)
                        .tooltip(tooltip)
                        .dropdown_menu_with_anchor(
                            Anchor::BottomLeft,
                            move |mut menu, window, cx| {
                                for (label, items) in hidden.clone() {
                                    menu =
                                        menu.submenu(label, window, cx, move |menu, window, cx| {
                                            items(menu, window, cx)
                                        });
                                }
                                menu
                            },
                        ),
                )
        });
        let row = div()
            .debug_selector(|| "agent-composer-row".into())
            .px(px(6.))
            .pb(px(6.))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(gap)
                    .child(measure("row", widths.clone()))
                    .child(
                        div()
                            .relative()
                            .h(line)
                            .flex()
                            .flex_none()
                            .items_center()
                            .child(
                                div()
                                    .debug_selector(|| "agent-row-add".into())
                                    .child(add_menu),
                            )
                            .child(measure("add", widths.clone())),
                    )
                    // 4px more from the microphone, so a caret and the microphone never
                    // read as one.
                    .child(
                        div()
                            .debug_selector(|| "agent-row-menus".into())
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(gap)
                            .mr(px(4.))
                            .relative()
                            // At the narrowest, with every menu in "…", a long model label
                            // is cut here rather than drawn over the microphone and Send.
                            .overflow_hidden()
                            .child({
                                // How much room the menus have: the next frame holds
                                // each button to it.
                                let measured = self.surface().menus_width.clone();
                                gpui_kit::canvas(
                                    move |bounds, window, cx| {
                                        let width = bounds.size.width;
                                        if measured.replace(width) != width {
                                            cx.notify(view);
                                            window.refresh();
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full()
                            })
                            .children(in_row.remove("agent"))
                            .children(in_row.remove("mode"))
                            // The plan's limits and the context's fill stay beside the model menu:
                            // the part that takes what the line has left. Its least width is the
                            // model menu and the parts at their shortest, so the meter turns to
                            // "resets 18:40" (the words give way first) before a menu leaves the
                            // row.
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .relative()
                                    .flex_grow(1.)
                                    .flex_basis(px(0.))
                                    .max_w_full()
                                    // Its least width as measured: until then (and with
                                    // no usage parts), its content's.
                                    .when(usage_least > px(0.), |group| {
                                        // Where even that has no room, "…" keeps its own.
                                        let least = match (room, beside_model) {
                                            (Some(room), Some(more)) => {
                                                usage_least.min((room - more).max(px(0.)))
                                            }
                                            _ => usage_least,
                                        };
                                        group.min_w(least).overflow_hidden()
                                    })
                                    .child(self.usage_room())
                                    .when(!cards, |group| group.child(fits("model", model_menu)))
                                    .child(
                                        div()
                                            .relative()
                                            .h(line)
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .children(follow)
                                            .child(measure("follow", widths.clone())),
                                    )
                                    .children(usage_part),
                            )
                            .children(in_row.remove("where"))
                            .children(more),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(gap)
                            // Preview: the chat's dev servers, at the row's right end. Observed
                            // under its own id: the globe is a plain icon button, which no query
                            // finds, and glint-shot's scenes click it by id wherever the layout put
                            // it.
                            .children(preview.map(|preview| {
                                div()
                                    .id("agent-preview-button")
                                    .debug_selector(|| "agent-preview".into())
                                    .h(line)
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .child(preview)
                                    .test_support()
                            }))
                            .when(self.can_dictate, |row| {
                                row.child(
                                    div().h(line).flex().flex_none().items_center().child(mic),
                                )
                            })
                            .child(send)
                            .child(measure("right", widths.clone())),
                    ),
            )
            .into_any_element();
        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .border_1()
            .border_color(if focused {
                t.border.focus
            } else {
                t.border.strong
            })
            .bg(t.surface.elevated)
            // While the slash list is open, the field's keys move through it
            // and pick from it: taken in the capture phase, before the field
            // moves its caret or sends.
            .capture_action(cx.listener(|this, _: &kit_input::MoveUp, _, cx| {
                if this.move_slash(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveDown, _, cx| {
                if this.move_slash(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, action: &kit_input::Enter, window, cx| {
                if !action.shift && !action.secondary && this.pick_slash(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|this, _: &kit_input::IndentInline, window, cx| {
                    if this.pick_slash(true, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                if this.close_slash(cx) {
                    cx.stop_propagation();
                }
            }))
            .children(slash_list)
            // The goal the agent works towards.
            .children(goal)
            .children(nearly_full)
            // What waits for the turn to end, over the field.
            .children(self.render_queue(cx))
            // What came of the chats it started, while it is not told by itself.
            .children(self.render_news(cx))
            .when(!chips.is_empty(), |composer| {
                composer.child(
                    div().px(px(7.)).pt(px(3.5)).child(
                        AttachmentGroup::new("agent-attachments")
                            .ground(t.surface.panel)
                            .follows(chips.len())
                            .children(chips),
                    ),
                )
            })
            .child(
                div()
                    .px(px(2.))
                    .pt(px(2.))
                    .child(InputGroupTextarea::new(&input).min_h_0().on_paste(paste)),
            )
            // Which key queues and which steers, while a turn runs.
            .children(self.render_hint(cx))
            .when_some(self.dictation_note.clone(), |composer, note| {
                composer.child(
                    div()
                        .px(px(12.))
                        .pb(px(4.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(note),
                )
            })
            .map(|composer| match dictation_bar {
                Some(bar) => composer.child(bar),
                None => composer.child(row),
            })
            .into_any_element()
    }

    /// The slash list, above the field: each section's title, then its rows
    /// (the one ↑↓ reached marked) or its note. A click does what Enter would.
    fn render_slash(&self, sections: &[slash::Section], cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.slash_selected(slash::rows(sections).len());
        let small = |text: String, color: Hsla| {
            div()
                .flex_none()
                .px(px(10.))
                .text_size(t.font.ui_size_sm)
                .text_color(color)
                .child(text)
        };
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        for section in sections {
            lines.push(
                small(section.title.clone(), t.text.faint)
                    .pt(px(6.))
                    .pb(px(2.))
                    .into_any_element(),
            );
            if let Some(note) = section.note.clone().filter(|_| section.rows.is_empty()) {
                lines.push(small(note, t.text.muted).py(px(4.)).into_any_element());
            }
            for row in &section.rows {
                let i = index;
                index += 1;
                let action = row.enter.clone();
                lines.push(
                    div()
                        .id(("agent-slash-row", i))
                        .debug_selector(move || format!("agent-slash-row-{i}"))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(28.))
                        .mx(px(4.))
                        .px(px(6.))
                        .rounded(t.radius.md)
                        .cursor_pointer()
                        .map(|line| {
                            if i == selected {
                                line.bg(t.surface.selected)
                            } else {
                                line.hover(|style| style.bg(t.surface.hover))
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.slash_selected = i;
                            this.run_slash(action.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex_none()
                                .text_color(t.text.primary)
                                .child(row.title.clone()),
                        )
                        .when(!row.hint.is_empty(), |line| {
                            line.child(
                                div()
                                    .flex_none()
                                    .text_color(t.text.faint)
                                    .child(row.hint.clone()),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(row.detail.clone()),
                        )
                        .when(row.checked, |line| {
                            line.child(icon(IconName::Check, px(14.), t.accent.primary))
                        })
                        .into_any_element(),
                );
            }
        }
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_full()
            .mb(px(6.))
            .child(
                div()
                    .id("agent-slash")
                    .debug_selector(|| "agent-slash".into())
                    .occlude()
                    .flex()
                    .flex_col()
                    .max_h(px(SLASH_LIST_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.surface().slash_scroll)
                    .py(px(4.))
                    .bg(t.surface.elevated)
                    .border_1()
                    .border_color(t.border.subtle)
                    .rounded(t.radius.lg)
                    .shadow(t.shadow.popover.clone())
                    .text_size(t.font.ui_size)
                    .children(lines),
            )
            .into_any_element()
    }

    /// "Working… 12s", or what the CLI is waiting on.
    fn render_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let thread = self.session.thread();
        if !self.turn_runs() {
            return self.render_workflow_line(cx);
        }
        let waiting = thread.awaits_decision();
        let label = match thread.status() {
            Some(status) => status.to_string(),
            None if waiting => "Waiting for your answer".to_string(),
            None => "Working".to_string(),
        };
        let elapsed = thread
            .elapsed(Instant::now())
            .filter(|elapsed| elapsed.as_secs() >= 1)
            .map(agent_tools::format_duration);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .text_size(t.font.ui_size_sm)
                .child(if waiting {
                    div()
                        .text_color(t.text.muted)
                        .child(label)
                        .into_any_element()
                } else {
                    ShimmerText::new(label)
                        .text_color(t.text.muted)
                        .into_any_element()
                })
                .when_some(elapsed, |this, elapsed| {
                    this.child(div().text_color(t.text.faint).child(elapsed))
                })
                .into_any_element(),
        )
    }
}

/// The `answers` object for `AskUserQuestion`: question text → the picked
/// labels, comma separated; one with none was skipped, and says so.
fn question_answers(questions: &[Value], picked: &[Vec<usize>]) -> Value {
    let mut answers = serde_json::Map::new();
    for (index, question) in questions.iter().enumerate() {
        let text = question
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let labels: Vec<&str> = picked
            .get(index)
            .into_iter()
            .flatten()
            .filter_map(|option| {
                question
                    .get("options")?
                    .get(*option)?
                    .get("label")?
                    .as_str()
            })
            .collect();
        let answer = if labels.is_empty() {
            question::SKIPPED.to_string()
        } else {
            labels.join(", ")
        };
        answers.insert(text.to_string(), json!(answer));
    }
    Value::Object(answers)
}

fn tool_icon(kind: ToolKind) -> IconName {
    match kind {
        ToolKind::Read => IconName::FileText,
        ToolKind::Edit => IconName::FilePen,
        ToolKind::Write => IconName::FilePlus,
        ToolKind::Command => IconName::Terminal,
        ToolKind::Search => IconName::Search,
        ToolKind::Find => IconName::FolderSearch,
        ToolKind::Fetch | ToolKind::WebSearch => IconName::Globe,
        ToolKind::Agent => IconName::Bot,
        ToolKind::Todos => IconName::ListTodo,
        ToolKind::Plan => IconName::ListTodo,
        ToolKind::Question => IconName::Lightbulb,
        ToolKind::Skill => IconName::Sparkles,
        ToolKind::Workflow => IconName::Network,
        ToolKind::Picture => IconName::Image,
        ToolKind::Review => IconName::Search,
        ToolKind::Other => IconName::Wrench,
    }
}

/// `text` cut to `max` lines, saying how many were left out.
fn clamp_lines(text: &str, max: usize) -> String {
    let total = text.lines().count();
    if total <= max {
        return text.to_string();
    }
    let mut out: String = text.lines().take(max).collect::<Vec<_>>().join("\n");
    out.push_str(&format!("\n… {} more lines", total - max));
    out
}

/// An element id for a piece of code in the chat that can be selected: `key`
/// tells its block from the others drawn, `line` its place in the block.
fn code_id(key: u64, line: usize) -> gpui_kit::ElementId {
    gpui_kit::ElementId::NamedInteger(
        "agent-code".into(),
        key.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(line as u64),
    )
}

/// A key for [`code_id`] from what a block shows and where it is shown
/// (`place`: the entry's id, or a request's): the same command in the
/// conversation and in a permission request are two blocks.
fn code_key(text: &str, place: u64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    place.hash(&mut hasher);
    hasher.finish()
}

/// Where a line stands among everything selectable in the window. A selection
/// takes the text between its two ends in this order, so a block's lines count
/// up one after another, in a range of numbers no other block shares.
fn code_order(key: u64, line: usize) -> u64 {
    (key & !0xFFFF) | (line as u64 & 0xFFFF)
}

/// The kit's block of code with `lines` in the code font of the settings, each line going on under
/// itself, and a button that copies `copies`, and says `copy`.
fn code_frame(
    id: impl Into<gpui_kit::ElementId>,
    lines: impl IntoElement,
    copies: String,
    copy: &'static str,
    cx: &App,
) -> KitCodeBlock {
    let t = glint_theme::theme(cx);
    let locale = glint_ui::locale(cx);
    KitCodeBlock::new(id)
        .ground(t.surface.panel)
        .content(
            CodeBlockContent::new()
                .wrap(true)
                .font(t.font.code_family.clone())
                .child(lines),
        )
        .actions(
            CodeBlockActions::new().button(
                CodeBlockCopyButton::new("copy-shown", copies)
                    .words(copy, glint_l10n::tr!(locale, "Copied")),
            ),
        )
}

/// Plain text in a block of code. It can be selected and copied (`place`: see
/// [`code_key`]).
fn code_block(text: &str, place: u64, cx: &App) -> AnyElement {
    let shown = clamp_lines(text, BODY_LINES);
    let key = code_key(&shown, place);
    let lines = SelectableText::new(code_id(key, 0), SharedString::from(shown))
        .document_order(code_order(key, 0));
    let copy = glint_l10n::tr!(glint_ui::locale(cx), "Copy");
    code_frame(("agent-code-block", key), lines, text.to_string(), copy, cx).into_any_element()
}

/// Whether a tool's line shows its detail without being asked: a to-do list and a plan are what the
/// reader came for, a change to a file is what they check (product owner: "render Edited, Created
/// opened"), a picture is what was asked for, or why there is none, a subagent shows its steps
/// while it works, and a workflow its phases while it runs, which is longer than its call takes.
fn opens_by_default(tool: &ToolCall, view: &ToolView) -> bool {
    let works = matches!(tool.status, ToolStatus::Preparing | ToolStatus::Running);
    matches!(
        view.kind,
        ToolKind::Todos | ToolKind::Plan | ToolKind::Picture
    ) || matches!(view.body, ToolBody::Diff(_))
        || (view.kind == ToolKind::Agent && works)
        || (view.kind == ToolKind::Workflow
            && match &tool.workflow {
                Some(run) => run.is_running(),
                None => works,
            })
}

/// Syntax colors for the lines of a diff of the file at `path`. The old and the
/// new side are parsed apart, as the fragments they are (the grammars recover
/// from the missing surroundings); a context line takes the new side's colors.
/// No colors for a language without a grammar.
fn highlight_diff(
    path: &Path,
    lines: &[DiffLine],
    control: &ParseControl,
) -> Result<DiffSyntax, ParseError> {
    let mut out: DiffSyntax = vec![Vec::new(); lines.len()];
    let Some(language) = glint_syntax::detect(path).filter(|language| language.has_grammar())
    else {
        return Ok(out);
    };
    for new_side in [false, true] {
        let mut text = String::new();
        // The lines of this side: index in `lines`, start in `text`.
        let mut rows = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let on_side = match line.kind {
                DiffKind::Context => true,
                DiffKind::Added => new_side,
                DiffKind::Removed => !new_side,
                DiffKind::Gap => false,
            };
            if on_side {
                rows.push((index, text.len()));
                text.push_str(&line.text);
            }
            // A gap keeps the hunks apart.
            if on_side || line.kind == DiffKind::Gap {
                text.push('\n');
            }
        }
        let rope = Rope::from_str(&text);
        let tree = SyntaxTree::parse_with(language, &rope, control)?;
        // Sorted and apart, so one pass over them serves all the lines.
        let spans = tree.highlights(&rope, 0..text.len());
        let mut first = 0;
        for (index, start) in rows {
            let line = &lines[index];
            if line.kind == DiffKind::Context && !new_side {
                continue;
            }
            let end = start + line.text.len();
            while first < spans.len() && spans[first].range.end <= start {
                first += 1;
            }
            for span in spans[first..]
                .iter()
                .take_while(|span| span.range.start < end)
                .filter(|span| span.kind != HighlightKind::Text)
            {
                let range = span.range.start.max(start) - start..span.range.end.min(end) - start;
                if !range.is_empty() {
                    out[index].push((range, span.kind));
                }
            }
        }
    }
    Ok(out)
}

/// Syntax colors for `code` in the language `id`, per line and relative to it. No colors for
/// a language without a grammar.
fn highlight_lines(code: &str, id: &str, control: &ParseControl) -> Result<DiffSyntax, ParseError> {
    let mut out: DiffSyntax = vec![Vec::new(); code.split('\n').count()];
    let Some(language) = LanguageId::from_id(id).filter(|language| language.has_grammar()) else {
        return Ok(out);
    };
    let rope = Rope::from_str(code);
    let tree = SyntaxTree::parse_with(language, &rope, control)?;
    // Sorted and apart, so one pass over them serves all the lines.
    let spans = tree.highlights(&rope, 0..code.len());
    let (mut first, mut start) = (0, 0);
    for (index, line) in code.split('\n').enumerate() {
        let end = start + line.len();
        while first < spans.len() && spans[first].range.end <= start {
            first += 1;
        }
        for span in spans[first..]
            .iter()
            .take_while(|span| span.range.start < end)
            .filter(|span| span.kind != HighlightKind::Text)
        {
            let range = span.range.start.max(start) - start..span.range.end.min(end) - start;
            if !range.is_empty() {
                out[index].push((range, span.kind));
            }
        }
        start = end + 1;
    }
    Ok(out)
}

/// A line of code in its syntax colors (`spans` are relative to `line`). Tabs
/// take their columns; the colors move with the text. An empty line keeps its
/// height.
/// The `index`th line of a block of code in its syntax colors, as text that
/// can be selected and copied (`key`: see [`code_key`]).
fn code_line(
    key: u64,
    index: usize,
    line: &str,
    spans: Option<&Vec<(Range<usize>, HighlightKind)>>,
    t: &glint_theme::Theme,
) -> SelectableText {
    let (text, offsets) = glint_git_ui::diff::expand_tabs(line);
    let runs: Vec<(Range<usize>, HighlightStyle)> = spans
        .into_iter()
        .flatten()
        .filter_map(|(range, kind)| {
            let range = *offsets.get(range.start)?..*offsets.get(range.end)?;
            (text.is_char_boundary(range.start) && text.is_char_boundary(range.end)).then(|| {
                (
                    range,
                    HighlightStyle {
                        color: Some(glint_git_ui::diff::syntax_color(*kind, t)),
                        ..Default::default()
                    },
                )
            })
        })
        .collect();
    let text = if text.is_empty() {
        " ".to_string()
    } else {
        text
    };
    SelectableText::new(code_id(key, index), SharedString::from(text))
        .document_order(code_order(key, index))
        .highlights(runs)
}

/// The lines of a diff: a sign, then the code in its syntax colors (`key`:
/// see [`code_id`]).
fn diff_lines(
    key: u64,
    lines: &[DiffLine],
    syntax: Option<&DiffSyntax>,
    t: &glint_theme::Theme,
) -> AnyElement {
    let mut block = div()
        .w_full()
        .py(px(4.))
        .font_family(t.font.code_family.clone())
        .text_size(t.font.ui_size_sm);
    for (index, line) in lines.iter().take(BODY_LINES).enumerate() {
        let (sign, background, sign_color): (&str, Option<Hsla>, Hsla) = match line.kind {
            DiffKind::Added => ("+", Some(t.editor.diff_added), t.status.success),
            DiffKind::Removed => ("−", Some(t.editor.diff_deleted), t.status.error),
            DiffKind::Context => (" ", None, t.text.faint),
            DiffKind::Gap => ("⋯", None, t.text.faint),
        };
        block = block.child(
            div()
                .flex()
                .gap(px(8.))
                .px(px(8.))
                .when_some(background, |this, background| this.bg(background))
                .child(
                    div()
                        .flex_none()
                        .w(px(8.))
                        .text_color(sign_color)
                        .child(sign),
                )
                .child(
                    // Code keeps its shape: long lines are cut, not wrapped.
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_color(t.syntax.text)
                        .child(code_line(
                            key,
                            index,
                            &line.text,
                            syntax.and_then(|syntax| syntax.get(index)),
                            t,
                        )),
                ),
        );
    }
    if lines.len() > BODY_LINES {
        block = block.child(
            div()
                .px(px(8.))
                .text_color(t.text.faint)
                .child(format!("… {} more lines", lines.len() - BODY_LINES)),
        );
    }
    block.into_any_element()
}

fn todo_list(todos: &[Todo], t: &glint_theme::Theme) -> AnyElement {
    let mut list = div().flex().flex_col().gap(px(3.));
    for todo in todos {
        let (glyph, color, text) = match todo.state {
            TodoState::Done => (IconName::CircleCheck, t.accent.primary, t.text.faint),
            TodoState::InProgress => (IconName::CircleDashed, t.accent.primary, t.text.primary),
            TodoState::Pending => (IconName::Circle, t.text.faint, t.text.muted),
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, px(13.), color))
                .child(
                    div()
                        .min_w_0()
                        .text_color(text)
                        .when(todo.state == TodoState::Done, |this| this.line_through())
                        .child(SharedString::from(todo.text.clone())),
                ),
        );
    }
    list.into_any_element()
}

impl Render for AgentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_stats.draws += 1;
        // The surface of this window: its field, its list.
        self.forget_closed_windows(window.window_handle(), cx);
        self.drawing = self.surface_of(window, cx);
        self.hint_field(window, cx);
        // Messages that waited for an agent no longer picked, back in the
        // field.
        if let Some(text) = self.draft_back.take() {
            self.insert_into_prompt(&text, window, cx);
        }
        // A message gone back to, in the field.
        self.apply_field_back(window, cx);
        // What the agent wrote for a pull request, into its card's fields.
        self.apply_pull_fill(window, cx);
        // Drawn in a window in front means seen: a turn that ended out of sight is news no more.
        // Drawn in a window behind another, it is not seen yet.
        if self.unseen && window.is_window_active() {
            self.unseen = false;
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| this.check_tab(cx)).ok();
            });
        }
        // A terminal chat's bell is seen the same way; its body is its terminal.
        if self.terminal.is_some() {
            if window.is_window_active() && self.terminal_seen() {
                let this = cx.entity().downgrade();
                cx.defer(move |cx| {
                    this.update(cx, |this, cx| this.check_tab(cx)).ok();
                });
            }
            return self.render_terminal(window, cx);
        }
        let t = glint_theme::theme(cx).clone();
        self.wake_at_second(cx);
        // A share of the window, as what a request would do gets.
        let script_height = window.viewport_size().height * ASKED_DETAIL_SHARE;
        if std::mem::replace(&mut self.workflows.script_height, script_height) != script_height
            && self.workflows.any_script()
        {
            let rows = self.rows.len();
            self.each_list(cx, |scroller, cx| {
                scroller.remeasure_items(0..rows, cx);
            });
        }
        let empty = self.is_blank();
        let pending: Vec<PendingPermission> = self.session.thread().pending_permissions().to_vec();
        // The rows drawn this frame: the find bar reads where they are; while it shows a match, the
        // conversation holds its place.
        self.surface().find.rows_drawn.borrow_mut().clear();
        self.find_holds_place(cx);
        // The find bar is drawn over a conversation, not over the cards of a blank chat or a chat
        // still being read back.
        let mut find_bar = None;
        let thread = if let (true, Some(agent)) = (self.holds_nothing(), self.opening) {
            div()
                .size_full()
                .child(
                    EmptyState::new("Opening the chat…")
                        .icon(IconName::Clock)
                        .description(format!("{} is reading it back.", agent.product())),
                )
                .into_any_element()
        } else if empty {
            // What the picked agent lacks — its install, a sign-in, else why
            // it could not start — under the cards, where it takes the room
            // below them and moves nothing (in the footer it pushed the cards
            // up as it came, and down as it went). An agent that waits for the
            // folder's trust says so first: nothing else matters until then.
            let below: Vec<AnyElement> = if self.offers_trust_card() {
                vec![self.render_trust_card(cx)]
            } else if self.offers_ready_card() {
                vec![self.render_ready_card(cx)]
            } else if self.offers_install() {
                vec![self.render_install(cx)]
            } else if self.offers_sign_in() {
                vec![self.render_sign_in(cx)]
            } else {
                let notes = self.session.thread().entries().to_vec();
                notes
                    .iter()
                    .map(|entry| self.render_entry(entry, 0, cx))
                    .collect()
            };
            // Something new under the cards is scrolled to, should the cards
            // leave it below the panel's edge (many agents, stacked).
            let shown = !below.is_empty();
            let surface = self.surface();
            if shown && !surface.blank_below.replace(true) {
                surface.blank_scroll.scroll_to_bottom();
            } else if !shown {
                surface.blank_below.set(false);
            }
            // Always given (empty while there is nothing), so the cards keep
            // their place as something comes and goes under them.
            let locale = glint_ui::locale(cx);
            let main = self.is_main_chat();
            let (says, about) = if main {
                (
                    glint_l10n::tr!(locale, "Main Chat"),
                    glint_l10n::tr!(locale, "Send anything about this project"),
                )
            } else {
                (
                    "What should we build?",
                    "The agent can read your code, run commands and make changes.",
                )
            };
            let state = EmptyState::new(says)
                .icon(IconName::Sparkles)
                .description(about)
                .content(
                    // The agents, then Terminal: any program's own screen as a chat.
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(self.render_agent_cards(cx))
                        .children((!main).then(|| self.render_terminal_card(cx)))
                        .children(self.render_terminal_list(cx)),
                )
                .below(
                    div()
                        .debug_selector(|| "agent-blank-below".into())
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .children(below),
                );
            // At least the panel's height, so the empty state centres as
            // before; taller, it scrolls.
            div()
                .id("agent-blank")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.surface().blank_scroll)
                .child(div().w_full().min_h_full().flex().flex_col().child(state))
                .into_any_element()
        } else if let Some(card) = self
            .rows
            .is_empty()
            .then(|| self.render_continued_from(cx))
            .flatten()
        {
            // A chat carried over from another, before its first message: its card alone.
            div()
                .size_full()
                .px(px(message::ROW_INSET))
                .pt(px(4.))
                .child(width::in_column(div(), px(0.), cx).child(card))
                .into_any_element()
        } else {
            find_bar = self.render_find_bar(cx);
            MessageScroller::new(
                "agent-thread",
                self.surface().scroller.clone(),
                cx.processor(|this: &mut Self, index: usize, _window, cx| {
                    this.render_row(index, cx)
                }),
            )
            .ground(t.surface.panel)
            .button({
                let words = glint_l10n::tr!(glint_ui::locale(cx), "Scroll to End");
                MessageScrollerButton::new()
                    .label(words)
                    .with(move |button| button.says(words))
            })
            .with_row_style(
                StyleRefinement::default()
                    .px(px(message::ROW_INSET))
                    .pb(px(0.))
                    .pt(px(0.)),
            )
            .size_full()
            .into_any_element()
        };
        // In one column with the conversation, its own insets inside the conversation's.
        let mut footer = width::in_column(div(), px(2. * message::ROW_INSET), cx)
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(8.))
            .px(px(width::FOOTER_INSET))
            .pt(px(10.))
            .pb(px(10.));
        // What is asked beside the chat stands over the cards that wait for an answer, and is the
        // one thing here that shrinks: they stay whole.
        if let Some(panel) = self.render_side(window, cx) {
            footer = footer.flex_shrink(1.).min_h_0().child(panel);
        }
        // A blank chat shows these under its cards.
        let blank = empty && self.opening.is_none();
        if self.offers_trust_card() {
            if !blank {
                footer = footer.child(self.render_trust_card(cx));
            }
        } else if self.offers_ready_card() {
            if !blank {
                footer = footer.child(self.render_ready_card(cx));
            }
        } else if self.offers_install() {
            if !blank {
                footer = footer.child(self.render_install(cx));
            }
        } else if self.offers_update() {
            footer = footer.child(self.render_update(cx));
        } else if self.offers_sign_in() && !blank {
            footer = footer.child(self.render_sign_in(cx));
        }
        // What a request would do may be long: it gets a share of the window.
        let detail_height =
            (window.viewport_size().height * ASKED_DETAIL_SHARE).max(px(ASKED_DETAIL_MIN));
        self.forget_answered(&pending, window, cx);
        for request in &pending {
            footer = footer.child(self.render_permission(request, detail_height, cx));
        }
        // An MCP server's question, a sign-in, a project's servers.
        if self.offers_mcp_card(cx) {
            for card in self.render_mcp_cards(window, cx) {
                footer = footer.child(card);
            }
        }
        if let Some(line) = self.render_away(cx) {
            footer = footer.child(line);
        }
        if let Some(card) = self.render_worktree_card(cx) {
            footer = footer.child(card);
        }
        // The task this chat built waits for the person, while nothing runs.
        let works = self.is_working();
        if self.task_finished && !works {
            footer = footer.child(finished::card(
                Some(self.agent().product()),
                glint_ui::locale(cx),
                cx,
            ));
        }
        // Going back to a message: what to restore.
        if let Some(card) = self.render_rewind_card(cx) {
            footer = footer.child(card);
        }
        // Remove Worktree's cleanup.
        if let Some(card) = self.render_cleanup_card(cx) {
            footer = footer.child(card);
        }
        if let Some(status) = self.render_status(cx) {
            footer = footer.child(status);
        }
        // A chat whose worktree was removed (or is gone) is there to read: its field
        // gives way to why, with New Chat.
        if let Some(ended) = self.render_ended(cx) {
            footer = footer.child(ended);
        } else {
            // The bars sit on the field's top edge: the chat's dev servers, then what its worktree
            // changed. A run of several: the card after a merge, then the runs strip.
            if let Some(card) = self.render_runs_card(cx) {
                footer = footer.child(card);
            }
            // Each bar is a tab whose bottom runs on under what follows it, so the field's
            // rounded corners (or the next tab's) cover it whole: nothing of the field's
            // edge shows a notch where a tab meets it.
            let bars: Vec<AnyElement> = [
                self.render_runs_strip(cx),
                self.render_servers_bar(cx),
                self.render_changes_bar(cx),
            ]
            .into_iter()
            .flatten()
            .collect();
            let tucked = glint_theme::theme(cx).radius.lg;
            let any_bar = !bars.is_empty();
            let mut column = div().flex().flex_col();
            for (index, bar) in bars.into_iter().enumerate() {
                column = column.child(div().when(index > 0, |tab| tab.mt(-tucked)).child(bar));
            }
            footer = footer.child(
                column.child(
                    div()
                        .when(any_bar, |field| field.mt(-tucked))
                        .child(self.render_composer(window, cx)),
                ),
            );
            if let Some(line) = self.render_runs_line(cx) {
                footer = footer.child(line);
            }
            if let Some(note) = self.render_start_note(cx) {
                footer = footer.child(note);
            }
        }
        div()
            .id("agent-chat")
            .debug_selector(|| "agent-chat".into())
            .key_context({
                let mut context = KeyContext::default();
                context.add(KEY_CONTEXT);
                if self.goal_is_open() {
                    context.add(goal::KEY_CONTEXT);
                }
                if self.side_is_open() {
                    context.add(side::KEY_CONTEXT);
                }
                context
            })
            .track_focus(&self.focus_handle)
            // A click anywhere in the chat uses it in this window, though a button takes no
            // keyboard: what the button asks goes to this window's host.
            .capture_any_mouse_down(cx.listener(|this, _, window, _| this.used_in(window)))
            .on_action(cx.listener(|this, _: &NewChat, window, cx| this.new_chat(window, cx)))
            .on_action(cx.listener(|this, _: &NewRuns, window, cx| this.new_runs_chat(window, cx)))
            .on_action(cx.listener(|this, _: &NewWorktreeChat, window, cx| {
                this.new_worktree_chat(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NewMachineChat, window, cx| {
                    this.new_machine_chat(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ReviewWorktree, _, cx| this.review_worktree(cx)))
            // Going back in the chat, and forking it.
            .on_action(
                cx.listener(|this, _: &EditMessage, window, cx| this.edit_command(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &RewindToMessage, window, cx| {
                    this.rewind_command(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ForkChat, window, cx| this.fork_command(window, cx)))
            .on_action(cx.listener(|this, _: &RunWorktreeSetup, _, cx| this.run_worktree_setup(cx)))
            .on_action(cx.listener(|this, _: &CompareRuns, _, cx| this.compare_runs(cx)))
            .on_action(
                cx.listener(|this, _: &MergeWorktree, window, cx| this.open_merge_card(window, cx)),
            )
            .on_action(cx.listener(|this, _: &RemoveWorktree, _, cx| this.ask_remove_worktree(cx)))
            .on_action(cx.listener(|this, _: &OpenWorktreeInNewWindow, _, cx| {
                this.open_worktree_in_new_window(cx)
            }))
            .on_action(cx.listener(|this, _: &RevealWorktree, _, cx| this.reveal_worktree(cx)))
            .on_action(cx.listener(|this, _: &OpenPullRequest, window, cx| {
                this.open_pull_request(window, cx)
            }))
            .on_action(cx.listener(|this, _: &PushToPullRequest, window, cx| {
                this.open_push_form(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ViewPullRequest, _, cx| this.view_pull_request(cx)))
            .on_action(cx.listener(|this, _: &FixChecks, _, cx| this.fix_checks(cx)))
            .on_action(cx.listener(|this, _: &FindIssues, _, cx| {
                if !this.find_issues(cx) && this.runs_elsewhere() {
                    let why = "This chat works on another machine and cannot find issues here.";
                    this.session.note_error(why);
                    this.sync(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &FixAllFindings, _, cx| {
                this.fix_all_findings(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleAutoFix, _, cx| this.toggle_auto_fix(cx)))
            .on_action(cx.listener(|this, _: &MergePullRequestWhenReady, _, cx| {
                this.open_merge_pull_request(cx)
            }))
            .on_action(cx.listener(|this, _: &CancelAutoMerge, _, cx| this.cancel_auto_merge(cx)))
            .on_action(cx.listener(|_this, _: &ShowUsage, _, cx| {
                _this.show_usage(cx);
            }))
            .on_action(
                cx.listener(|this, _: &ContinueInAgent, window, cx| {
                    this.offer_continue(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &StopTurn, window, cx| {
                if this.recording.is_some() {
                    this.cancel_dictation(window, cx);
                } else if this.session.thread().is_running()
                    || this.goal_goes_on()
                    || this.setup_running()
                    || this.starts_there()
                    // A message waiting for the plan's reset: Stop cancels it.
                    || this.retry_waiting().is_some()
                {
                    this.stop(cx);
                } else if matches!(
                    this.worktree.card,
                    Some(worktree::Card::PullRequest(_) | worktree::Card::MergePullRequest(_))
                ) {
                    // Esc is the pull-request and merge cards' Cancel.
                    this.cancel_worktree_card(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|this, _: &Dictate, window, cx| this.toggle_dictation(window, cx)),
            )
            // Messages sent while a turn runs. ⌘Enter with no turn running sends, as Enter does.
            .on_action(cx.listener(|this, _: &SendOther, window, cx| {
                if this.turn_runs() {
                    this.send_other(window, cx);
                } else {
                    this.submit(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SendQueuedNow, _, cx| this.send_first_queued_now(cx)))
            .on_action(cx.listener(|this, _: &ToggleFollow, _, cx| this.toggle_following(cx)))
            .on_action(cx.listener(|this, _: &ToggleUltracode, _, cx| this.toggle_ultracode(cx)))
            .on_action(cx.listener(|this, _: &StopWorkflow, _, cx| this.stop_workflows(cx)))
            .on_action(cx.listener(|this, _: &OpenParentChat, window, cx| {
                this.used_in(window);
                if !this.open_parent_chat(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &AskSideQuestion, window, cx| {
                this.open_side_question(window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseSideQuestion, window, cx| {
                // Esc while dictating puts the field back, as Stop does.
                if this.recording.is_some() || !this.close_side_question(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ClearGoal, _, cx| this.clear_goal(cx)))
            .on_action(cx.listener(|this, _: &KeepGoal, _, cx| this.keep_goal(cx)))
            .on_action(cx.listener(|this, _: &ResumeGoal, _, cx| this.resume_goal(cx)))
            .on_action(cx.listener(|this, _: &ToggleGoal, window, cx| {
                if this.session.open_goal().is_some() {
                    this.toggle_goal(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FoldGoal, window, cx| {
                // Esc while dictating puts the field back, as Stop does.
                if this.recording.is_some() || !this.fold_goal(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &EditQueued, window, cx| {
                if !this.edit_last_queued(window, cx) {
                    cx.propagate();
                }
            }))
            // ⌘C with text selected in the conversation or a code block
            // copies that text, also while the keyboard is in the message
            // field (which would copy its own, empty, selection).
            .capture_action(
                cx.listener(|_, _: &gpui_kit::base::input::Copy, window, cx| {
                    let selected = gpui_kit::base::TextSelection::selected_text(window, cx);
                    if !selected.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(selected));
                        cx.stop_propagation();
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &FocusPrompt, window, cx| this.focus_prompt(window, cx)),
            )
            // A chat with no conversation has nothing to find in: ⌘F goes on, to the Agents
            // window's list.
            .on_action(cx.listener(|this, _: &FindInChat, window, cx| {
                if this.holds_nothing() {
                    cx.propagate();
                } else {
                    this.open_find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindNextInChat, window, cx| {
                if this.holds_nothing() {
                    cx.propagate();
                } else {
                    this.find_step(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindPreviousInChat, window, cx| {
                if this.holds_nothing() {
                    cx.propagate();
                } else {
                    this.find_step(false, window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &CloseFindInChat, window, cx| this.close_find(window, cx)),
            )
            .on_action(cx.listener(|this, _: &AttachFiles, _, cx| this.pick_attachments(false, cx)))
            .on_action(cx.listener(|this, _: &AttachFolder, _, cx| this.pick_attachments(true, cx)))
            .on_scroll(width::scroll_beside(
                self.surface().find.viewport.clone(),
                self.surface().scroller.clone(),
            ))
            // Files dropped from Finder or the Files tree go with the next message.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.attach_paths(paths.paths().to_vec(), cx);
                this.focus_prompt(window, cx);
            }))
            .on_drop(cx.listener(
                |this, dragged: &glint_tools::files::DraggedFiles, window, cx| {
                    this.attach_paths(dragged.paths.clone(), cx);
                    this.focus_prompt(window, cx);
                },
            ))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .child(
                div()
                    .debug_selector(|| "agent-conversation".into())
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(thread)
                    // Over the conversation, taking no clicks itself: it only
                    // watches the pointer (see `keep_clicks`), how wide the
                    // conversation is (see `message`) and where it is (the find bar's).
                    .child({
                        let press = self.surface().press.clone();
                        let messages = self.surface().messages.clone();
                        let viewport = self.surface().find.viewport.clone();
                        let chat = cx.entity_id();
                        gpui_kit::canvas(
                            move |bounds, window, cx| {
                                viewport.set(Some(bounds));
                                message::record_chat_width(&messages, bounds, chat, window, cx)
                            },
                            move |bounds, _, window, _| keep_clicks(bounds, press, window),
                        )
                        .absolute()
                        .inset_0()
                    })
                    .children(find_bar),
            )
            .child(footer)
            // Shown only while files are dragged over the chat: where they land.
            .child(
                div()
                    .id("agent-drop-target")
                    .absolute()
                    .inset(px(6.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .rounded(t.radius.lg)
                    .border_2()
                    .border_dashed()
                    .border_color(t.accent.primary)
                    .bg(t.surface.panel)
                    .text_color(t.text.primary)
                    .opacity(0.)
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(1.))
                    .drag_over::<glint_tools::files::DraggedFiles>(|style, _, _, _| {
                        style.opacity(1.)
                    })
                    .child(icon(IconName::Paperclip, px(20.), t.accent.primary))
                    .child("Drop to attach"),
            )
            .into_any_element()
    }
}

/// Narrower than this, a blank chat's agent cards stack.
const CARDS_IN_A_ROW: gpui_kit::Pixels = px(480.);

/// Below this width a card has no room for its 132px model select beside a
/// name of a dozen characters: the select goes under the name.
const MODEL_BESIDE_NAME: gpui_kit::Pixels = px(340.);

/// How a blank chat's agent cards are laid out, by the width they are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrangement {
    /// Three cards a row, the model under each name ([`CARDS_IN_A_ROW`] and
    /// wider).
    Row,
    /// One card a line: the mark, the name, the model, the tick.
    Line,
    /// One card under the other, the model under the name (narrower than
    /// [`MODEL_BESIDE_NAME`]).
    TwoLines,
}

impl Arrangement {
    /// The arrangement for cards drawn `width` wide; one a line while the
    /// width is not known yet (zero), as in the side panel where chats open.
    fn for_width(width: gpui_kit::Pixels) -> Self {
        if width <= px(0.) {
            Arrangement::Line
        } else if width >= CARDS_IN_A_ROW {
            Arrangement::Row
        } else if width >= MODEL_BESIDE_NAME {
            Arrangement::Line
        } else {
            Arrangement::TwoLines
        }
    }

    /// Where the model menu of the card at `index` (in the list's order)
    /// hangs from its select: from the select's right edge, so it grows into
    /// the panel, but from the left edge on the first card of a row of three,
    /// which is near the panel's left edge.
    fn menu_anchor(self, index: usize) -> Anchor {
        if self == Arrangement::Row && index.is_multiple_of(3) {
            Anchor::TopLeft
        } else {
            Anchor::TopRight
        }
    }
}

thread_local! {
    /// How wide the agent cards' row was drawn last, in any chat.
    static CARDS_WIDTH: Cell<gpui_kit::Pixels> = const { Cell::new(px(0.)) };
}

/// What an agent's model menu offers, and what is chosen in it (the menu and
/// the field's `/model` and `/effort` show the same).
struct ModelChoices {
    /// The chosen model's value (`default`, `opus`, an id).
    model: String,
    effort: Option<String>,
    fast: bool,
    /// The agent says fast mode does not speed the chosen model up.
    never_fast: bool,
    /// Fast mode is paused after a rate limit.
    cooling: bool,
    /// The chosen model's title ("Opus 5.5"), or its bare id.
    model_label: String,
    /// What the CLI's own default stands for ("Opus 4.8 (1M)").
    default_is: Option<String>,
    /// The models under Default.
    listed: Vec<ModelInfo>,
    /// The models under "More models".
    more: Vec<ModelInfo>,
    effort_levels: Vec<String>,
    /// An ACP agent's names for its efforts, by value ("deep" → "Deep").
    effort_titles: Vec<(String, String)>,
    offers_fast: bool,
    offers_effort: bool,
    /// Ultracode is on (Claude Code only).
    ultracode: bool,
    /// Why it cannot be on.
    no_ultracode: Option<glint_agent::NoUltracode>,
}

/// Why the Ultracode row is dimmed, as the row says it.
fn ultracode_unavailable(locale: glint_l10n::Locale, why: &glint_agent::NoUltracode) -> String {
    use glint_agent::NoUltracode;
    match why {
        NoUltracode::Model(model) => {
            glint_l10n::tr!(locale, "Not available for {model}", model = model)
        }
        NoUltracode::Workflows => {
            glint_l10n::tr!(locale, "Needs dynamic workflows (/config in Claude Code)").into()
        }
        NoUltracode::TooOld => glint_l10n::tr!(locale, "Needs a newer Claude Code").into(),
    }
}

impl ModelChoices {
    /// An effort as the menu names it: the agent's own name, else Glint's.
    fn effort_title(&self, level: &str) -> String {
        effort_title(&self.effort_titles, level)
    }
}

/// The row under the agent's field in `t`'s density: the height of +, the menus and the
/// microphone (an icon button's), and of the line they share, as tall as Send.
fn composer_heights(t: &glint_theme::Theme) -> (gpui_kit::Pixels, gpui_kit::Pixels) {
    (t.metrics.icon_button, t.metrics.icon_button + px(4.))
}

/// `level` by the agent's own name in `titles`, else as Glint names it.
fn effort_title(titles: &[(String, String)], level: &str) -> String {
    titles
        .iter()
        .find(|(value, _)| value == level)
        .map(|(_, title)| title.clone())
        .unwrap_or_else(|| effort_label(level).to_string())
}

/// A row of the mode menu.
#[derive(Clone)]
struct ModeRow {
    label: String,
    description: String,
    checked: bool,
    pick: ModePick,
}

/// What a row of the mode menu picks.
#[derive(Clone)]
enum ModePick {
    /// Glint's permission mode (an added agent's Default and Run everything).
    Permission(PermissionMode),
    /// One of an added agent's own modes, by its value.
    AgentMode(String),
}

/// What a card says an agent lacks, in place of its model.
fn lacking_label(missing: &Missing) -> Option<&'static str> {
    Some(match missing {
        Missing::Program { .. } => "Not installed",
        Missing::Node => "Needs Node.js",
        Missing::Uv => "Needs uv",
        Missing::Download { .. } => "Not downloaded",
        Missing::NoBuild { .. } | Missing::Unpackable { .. } => "No build for this system",
        Missing::Registry | Missing::NotInRegistry | Missing::Moved(_) => return None,
    })
}

/// One search for the agents' CLIs, counted in [`AgentView`]'s `searching`
/// while it lives.
struct SearchCount(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for SearchCount {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future as _;

    use glint_platform::timing::HANG_GUARD;

    use super::*;

    /// What wakes a chat a frame or more after its last pump is applied at once; within the frame,
    /// it waits for the rest of it.
    #[test]
    fn a_pump_waits_for_the_next_frame() {
        let now = Instant::now();
        assert_eq!(pump_wait(None, now), None, "a first event at once");
        assert_eq!(
            pump_wait(Some(now - PUMP_EVERY), now),
            None,
            "after a quiet frame"
        );
        // not a hang guard: no test waits here; 6 ms is how long ago the last pump ran.
        assert_eq!(
            pump_wait(Some(now - Duration::from_millis(6)), now),
            Some(PUMP_EVERY - Duration::from_millis(6)),
            "within the frame: the rest of it"
        );
        // Then the signal comes by itself: what the agent wrote last may have nothing after it.
        let signal = glint_agent::Signal::new();
        // not a hang guard: 1 ms is the rest of the frame that the chat waits for.
        signal.notify_after(Duration::from_millis(1));
        let mut woken = std::pin::pin!(signal.wait());
        let mut look = std::task::Context::from_waker(std::task::Waker::noop());
        let started = Instant::now();
        while woken.as_mut().poll(&mut look).is_pending() {
            assert!(started.elapsed() < HANG_GUARD, "nothing woke the chat");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// An entry of a thread, by its letter. `m`: the person's message. `r`: the agent's reply.
    /// `t`: a thought. `s`: a step. `p`: a plan. `n`: the Claude app's next-step box; `o`: one
    /// without a question. `e`: a turn's end. `i`: a note.
    fn entry(id: u64, letter: char) -> Entry {
        use glint_agent::thread::{ToolCall, TurnSummary};
        let tool = |name: &str, input: serde_json::Value| {
            EntryKind::Tool(ToolCall::new(&format!("t{id}"), name, input))
        };
        let next_step = |input| tool(agent_tools::NEXT_STEP_TOOL, input);
        let kind = match letter {
            'm' => EntryKind::User {
                text: format!("message {id}"),
                attachments: Vec::new(),
            },
            'r' => EntryKind::Text {
                text: format!("reply {id}"),
                streaming: false,
            },
            't' => EntryKind::Thinking {
                text: "thinking".into(),
                streaming: false,
                duration: None,
            },
            's' => tool("Bash", serde_json::json!({"command": "ls"})),
            'p' => tool(
                "ExitPlanMode",
                serde_json::json!({"plan": "Look, then fix"}),
            ),
            'n' => next_step(serde_json::json!({"recap": "done", "ask": "Go on?"})),
            'o' => next_step(serde_json::json!({"recap": "done"})),
            'e' => EntryKind::TurnEnd(TurnSummary {
                duration: Duration::ZERO,
                cost_usd: None,
                session_cost_usd: None,
                stopped: false,
                error: None,
                answered: Vec::new(),
            }),
            'i' => EntryKind::Notice {
                level: Level::Info,
                text: "note".into(),
            },
            other => unreachable!("no entry has the letter {other}"),
        };
        let id = EntryId(id);
        Entry { id, kind }
    }

    /// Steps between messages fold into one row; a step alone and a plan stand by themselves.
    /// The Claude app's next-step box, which the agent calls before the last words of its reply,
    /// stands after them; one without a question is not drawn.
    #[test]
    fn rows_of_a_thread() {
        for (letters, rows) in [
            ("", ""),
            ("mtssrsrsspsm", "0 1-3 4 5 6 7-8 9 10 11"),
            ("msnorm", "0 1 4 2 5"),
            ("mnre", "0 2 1 3"),
            ("mnr", "0 2 1"),
        ] {
            let letters = letters.chars().zip(1..);
            let entries: Vec<Entry> = letters.map(|(letter, id)| entry(id, letter)).collect();
            let drawn = rows_of(&entries);
            let drawn = drawn.iter().map(|row| match row {
                Row::Entry(at) => at.to_string(),
                Row::Steps(run) => format!("{}-{}", run.start, run.end - 1),
            });
            assert_eq!(drawn.collect::<Vec<_>>().join(" "), rows);
        }
    }

    /// The rows made again only from where the entries changed are the rows made from the start,
    /// for random chats changed at random places (messages, replies, runs of steps, next-step boxes
    /// with and without a question, turn ends). Replay a failure with
    /// `SEED=<seed> cargo test -p glint-agent-ui random_rows_after`.
    #[test]
    fn random_rows_after_match_rows_of() {
        fn any(rng: &mut glint_platform::seeds::Rng, id: u64) -> Entry {
            let letter = rng.pick(&['m', 'r', 't', 's', 's', 's', 'n', 'o', 'e', 'i']);
            entry(id, *letter.expect("one of them"))
        }
        glint_platform::seeds::run("glint-agent-ui", "random_rows_after", 200, |rng| {
            let mut next = 0;
            let mut entries: Vec<Entry> = (0..rng.in_range(0..30))
                .map(|_| {
                    next += 1;
                    any(rng, next)
                })
                .collect();
            let mut rows = rows_of(&entries);
            for _ in 0..20 {
                // Change a few entries near the end, and maybe add some, as a pump does.
                let mut changed = Vec::new();
                if !entries.is_empty() {
                    for _ in 0..rng.in_range(0..3) {
                        let from = entries.len().saturating_sub(rng.in_range(1..8));
                        let at = rng.in_range(from..entries.len());
                        next += 1;
                        let id = entries[at].id;
                        entries[at] = Entry {
                            id,
                            ..any(rng, next)
                        };
                        changed.push(at);
                    }
                }
                for _ in 0..rng.in_range(0..4) {
                    next += 1;
                    entries.push(any(rng, next));
                    changed.push(entries.len() - 1);
                }
                changed.sort_unstable();
                changed.dedup();
                let whole = rows_of(&entries);
                if let Some(update) = rows_after(&rows, &entries, &changed) {
                    assert_eq!(update.rows, whole, "rows made again after {changed:?}");
                    assert!(update.kept <= whole.len());
                    assert_eq!(update.rows[..update.kept], rows[..update.kept]);
                    for &row in &update.changed {
                        assert!(row < update.kept);
                    }
                }
                rows = whole;
            }
        });
    }

    /// A terminal chat leaves out what needs the agent's protocol: search in the chat, rewind, the
    /// queue, continue in another agent and the usage.
    #[gpui_kit::test]
    fn terminal_chat_menu(cx: &mut gpui_kit::TestAppContext) {
        use terminal_chat::{Feature, Offer, Run};
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            glint_theme::init(cx);
            glint_ui::init(cx);
            glint_tools::init(cx);
            glint_git_ui::init(cx);
            crate::init(cx);
        });
        terminal_chat::stand_in_terminals(Some(Arc::new(|_: &terminal_chat::Launch| {
            Ok(glint_terminal::Terminal::display_only(
                glint_terminal::GridSize::new(80, 24),
                100,
            ))
        })));
        let root = glint_platform::temp::run_dir("glint-tools-terminal-chat-menu");
        std::fs::create_dir_all(&root).expect("the test's folder");
        let (window, chat) = glint_ui::testing::open_window(
            cx,
            gpui_kit::WindowOptions::default(),
            move |window, cx| cx.new(|cx| AgentView::new(Some(root), "", window, cx)),
        );
        let in_window =
            |cx: &mut gpui_kit::TestAppContext,
             f: &dyn Fn(&mut AgentView, &mut Window, &mut Context<AgentView>)| {
                cx.update_window(window, |_, window, cx| {
                    chat.update(cx, |chat, cx| f(chat, window, cx))
                })
                .expect("the window")
            };
        let features = |cx: &mut gpui_kit::TestAppContext| {
            cx.update(|cx| Feature::ALL.map(|feature| chat.read(cx).offers(feature)))
        };
        assert_eq!(features(cx), [true; 5], "an agent chat has them all");
        in_window(cx, &|chat, window, cx| {
            chat.start_terminal(&Offer::shell(), window, cx)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let chat = chat.read(cx);
            assert!(chat.is_terminal());
            assert_eq!(chat.terminal_run(), Some(&Run::Running));
        });
        assert_eq!(features(cx), [false; 5], "a terminal chat has none");
        // Their commands do nothing there.
        in_window(cx, &|chat, window, cx| {
            chat.show_usage(cx);
            chat.open_find_at_first("anything", window, cx);
            assert!(!chat.usage.open);
            assert!(!chat.follow_up("queued", false, cx));
        });
    }

    /// The colors as they come in the end, the languages ready or not.
    fn highlight_code(
        language: Option<&str>,
        code: &str,
        theme: &glint_theme::Theme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        super::highlight_code(language, code, theme, &ParseControl::new()).expect("a grammar")
    }

    fn highlight_shell(command: &str) -> DiffSyntax {
        highlight_lines(command, "shellscript", &ParseControl::new()).expect("a grammar")
    }

    fn highlight_diff(path: &Path, lines: &[DiffLine]) -> DiffSyntax {
        super::highlight_diff(path, lines, &ParseControl::new()).expect("a grammar")
    }

    #[test]
    fn code_blocks_take_their_languages_colors() {
        let theme = glint_theme::Theme::dark();
        let code = "cargo test --workspace # all of it\necho \"done\"";
        let spans = highlight_code(Some("bash"), code, &theme);
        let color_at = |needle: &str| {
            let at = code.find(needle).expect(needle);
            spans
                .iter()
                .find(|(range, _)| range.start <= at && at < range.end)
                .and_then(|(_, style)| style.color)
        };
        assert_eq!(color_at("cargo"), Some(theme.syntax.function));
        assert_eq!(color_at("# all"), Some(theme.syntax.comment));
        assert_eq!(color_at("\"done\""), Some(theme.syntax.string));
        // Any language Glint has a grammar for, by the fence's loose name.
        let rust = highlight_code(Some("rs"), "fn main() {}", &theme);
        assert!(
            rust.iter()
                .any(|(_, style)| style.color == Some(theme.syntax.keyword))
        );
        // No language, or none Glint knows: plain.
        assert!(highlight_code(None, "plain words", &theme).is_empty());
        assert!(highlight_code(Some("text"), "plain words", &theme).is_empty());
        assert!(highlight_code(Some("klingon"), "plain words", &theme).is_empty());
    }

    #[test]
    fn shell_blocks_can_run() {
        for shell in ["bash", "sh", "zsh", "shell", "console", "Bash"] {
            assert!(is_shell(Some(shell)), "{shell}");
        }
        for other in ["rust", "ts", "text", ""] {
            assert!(!is_shell(Some(other)), "{other}");
        }
        assert!(!is_shell(None));
    }

    #[test]
    fn a_command_takes_the_shells_colors() {
        let command =
            "cargo test -p glint 2>&1 | grep -E \"^test \" # the names\ncd \"$HOME\" && ls";
        let syntax = highlight_shell(command);
        let lines: Vec<&str> = command.split('\n').collect();
        assert_eq!(syntax.len(), 2, "one list per line");
        let kind = |row: usize, needle: &str| {
            let at = lines[row].find(needle).expect(needle);
            syntax[row]
                .iter()
                .find(|(range, _)| range.start <= at && at < range.end)
                .map(|(_, kind)| *kind)
        };
        // The commands, a string, a comment; a plain argument has no color.
        assert_eq!(kind(0, "cargo"), Some(HighlightKind::Function));
        assert_eq!(kind(0, "grep"), Some(HighlightKind::Function));
        assert_eq!(kind(0, "\"^test \""), Some(HighlightKind::String));
        assert_eq!(kind(0, "# the names"), Some(HighlightKind::Comment));
        assert_eq!(kind(0, "glint"), None);
        // The second line is colored by itself, from its own start.
        assert_eq!(kind(1, "cd"), Some(HighlightKind::Function));
        assert!(kind(1, "HOME").is_some(), "the variable");
        for (row, spans) in syntax.iter().enumerate() {
            let mut end = 0;
            for (range, _) in spans {
                assert!(range.start >= end && range.end <= lines[row].len());
                end = range.end;
            }
        }
        // Nothing to color is no trouble.
        assert_eq!(highlight_shell(""), vec![Vec::new()]);
    }

    /// Each side of a diff takes the colours of its own text in the file's language, on each side
    /// of a gap. A file in no language Glint knows has none.
    #[test]
    fn a_diff_takes_the_colors_of_its_language() {
        use HighlightKind::{Comment, Keyword, Number, String as Quoted};
        let lines = [
            (DiffKind::Context, "fn glide(&self) -> f32 {"),
            (DiffKind::Removed, "    let label = \"old\"; // gone"),
            (DiffKind::Added, "    let label = \"new\";"),
            (DiffKind::Added, "    return 1.0;"),
            (DiffKind::Context, "}"),
            (DiffKind::Gap, ""),
            (DiffKind::Added, "const LIMIT: usize = 40;"),
        ];
        let lines = lines.map(|(kind, text)| DiffLine {
            kind,
            text: text.to_string(),
        });
        let syntax = highlight_diff(Path::new("/proj/src/caret.rs"), &lines);
        assert_eq!(syntax.len(), lines.len(), "one list per line");
        for (row, words, kind) in [
            (0, "fn", Keyword),
            (1, "let", Keyword),
            (1, "\"old\"", Quoted),
            (1, "// gone", Comment),
            (2, "\"new\"", Quoted),
            (3, "1.0", Number),
            (6, "const", Keyword),
            (6, "40", Number),
        ] {
            let at = lines[row].text.find(words).expect(words);
            let mut spans = syntax[row].iter();
            let span = spans.find(|(range, _)| range.contains(&at));
            assert_eq!(span.map(|(_, kind)| *kind), Some(kind), "{words}");
        }
        assert!(syntax[5].is_empty(), "a gap has no code");
        // Spans stay inside their line and in order.
        for (line, spans) in lines.iter().zip(syntax.iter()) {
            let mut end = 0;
            for (range, _) in spans {
                assert!(range.start >= end && range.end <= line.text.len());
                end = range.end;
            }
        }
        for path in ["/proj/notes.txt", "/proj/LICENSE", "/proj/data.unknownext"] {
            let syntax = highlight_diff(Path::new(path), &lines);
            assert!(syntax.iter().all(Vec::is_empty), "{path}");
        }
    }

    #[test]
    fn changes_open_by_themselves() {
        let view = |kind, body| ToolView {
            kind,
            title: String::new(),
            detail: None,
            path: None,
            lines: None,
            body,
        };
        let diff = || {
            ToolBody::Diff(vec![DiffLine {
                kind: DiffKind::Added,
                text: "x".into(),
            }])
        };
        let opens = |view: ToolView, status| {
            let mut tool = ToolCall::new("t1", "Tool", Value::Null);
            tool.status = status;
            opens_by_default(&tool, &view)
        };
        assert!(opens(view(ToolKind::Edit, diff()), ToolStatus::Done));
        assert!(opens(view(ToolKind::Write, diff()), ToolStatus::Running));
        // A failed edit shows its error only when asked; so does a command.
        assert!(!opens(
            view(ToolKind::Edit, ToolBody::Text("no match".into())),
            ToolStatus::Failed
        ));
        let command = ToolBody::Command {
            command: "ls".into(),
            output: "a".into(),
        };
        assert!(!opens(view(ToolKind::Command, command), ToolStatus::Done));
        assert!(opens(
            view(ToolKind::Todos, ToolBody::None),
            ToolStatus::Done
        ));
        assert!(opens(
            view(ToolKind::Agent, ToolBody::None),
            ToolStatus::Running
        ));
        assert!(!opens(
            view(ToolKind::Agent, ToolBody::None),
            ToolStatus::Done
        ));
    }

    #[test]
    fn answers_join_the_picked_labels() {
        let questions = vec![
            json!({"question": "Which?", "options": [{"label": "A"}, {"label": "B"}, {"label": "C"}]}),
            json!({"question": "How?", "options": [{"label": "Fast"}, {"label": "Safe"}]}),
        ];
        let answers = question_answers(&questions, &[vec![0, 2], vec![1]]);
        assert_eq!(answers["Which?"], "A, C");
        assert_eq!(answers["How?"], "Safe");
    }

    #[test]
    fn long_output_is_cut_with_a_count() {
        let text: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let cut = clamp_lines(&text, 3);
        assert_eq!(cut, "line 1\nline 2\nline 3\n… 97 more lines");
        assert_eq!(clamp_lines("a\nb", 3), "a\nb");
    }
}

/// One chat drawn in two windows: the session, the agent's process, the thread, the permissions and
/// the draft are the chat's; each window has its own field and list.
#[cfg(test)]
#[cfg(unix)]
mod two_windows {
    use super::*;
    use glint_agent::fake::{self, Step};
    use glint_tools::test_support::views;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, TestAppContext};

    /// A window that draws a chat, as a project window's tab does.
    struct Host(Entity<AgentView>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    impl Focusable for Host {
        fn focus_handle(&self, cx: &App) -> FocusHandle {
            self.0.read(cx).focus_handle(cx)
        }
    }

    /// What is typed in one window's field stands in the other's too. Sending it empties both and
    /// the one process hears it once, as it does the one answer to what it asks. The chat is seen
    /// when either window that draws it is in front, and lives on in the other when one is
    /// closed, with its draft.
    #[gpui_kit::test]
    fn one_chat_in_two_windows_has_one_draft_and_one_process(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        views::setup(cx);
        cx.update(crate::init);
        let root = glint_platform::temp::run_dir("glint-one-chat-two-windows");
        let agent = root.join(".fake-agent");
        let asks = r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},"tool_use_id":"t1"}}"#;
        let ends = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
        let script = [
            Step::Read,
            fake::initialized(),
            fake::session_started("two-windows"),
            Step::Read,
            Step::Say(asks.into()),
            Step::Read,
            Step::Say(ends.into()),
            Step::Read,
        ];
        let program = fake::write(&agent, &script).expect("the stand-in CLI");
        let program = program.display().to_string();
        let (first, host) = views::open(cx, move |window, cx| {
            Host(cx.new(|cx| AgentView::new(Some(root), &program, window, cx)))
        });
        let chat = cx.update(|cx| host.read(cx).0.clone());
        let shown = chat.clone();
        let (second, _) = views::open(cx, move |_, _| Host(shown));
        let drawn_in = |cx: &mut TestAppContext| cx.update(|cx| chat.read(cx).windows(cx));
        assert_eq!(drawn_in(cx), [first, second]);

        let field = |cx: &mut TestAppContext, window: AnyWindowHandle| {
            cx.update(|cx| {
                let mut surfaces = chat.read(cx).surfaces.iter();
                let surface = surfaces.find(|surface| surface.window == window);
                let field = &surface.expect("the chat is drawn there").input;
                field.read(cx).value().to_string()
            })
        };
        let type_in = |cx: &mut TestAppContext, window: AnyWindowHandle, text: &str| {
            views::with_window(cx, window, &chat, |chat, window, cx| {
                chat.focus_prompt(window, cx)
            });
            views::frame(cx, window);
            views::type_text(cx, window, text);
            cx.run_until_parked();
        };
        type_in(cx, first, "Run the");
        assert_eq!(field(cx, second), "Run the");
        type_in(cx, second, " tests");
        assert_eq!(field(cx, first), "Run the tests");

        let until = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&AgentView) -> bool| {
            let started = Instant::now();
            loop {
                cx.run_until_parked();
                chat.update(cx, |chat, cx| chat.pump(cx));
                if cx.update(|cx| done(chat.read(cx))) {
                    return;
                }
                let waited = started.elapsed();
                assert!(waited < glint_platform::timing::HANG_GUARD, "{what}");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        views::with_window(cx, second, &chat, |chat, window, cx| {
            chat.submit(window, cx)
        });
        cx.run_until_parked();
        assert_eq!([field(cx, first), field(cx, second)], ["", ""]);
        until(cx, "the question", &|chat| {
            !chat.session().thread().pending_permissions().is_empty()
        });
        views::frame(cx, first);
        cx.update_window(first, |_, window, cx| window.click("agent-allow", cx))
            .expect("the window");
        until(cx, "the turn's end", &|chat| {
            !chat.session().thread().is_running()
        });
        let heard = fake::received(&agent);
        for words in ["\"initialize\"", "Run the tests", "\"p1\""] {
            let times = heard.iter().filter(|line| line.contains(words)).count();
            assert_eq!(times, 1, "{words} in {heard:?}");
        }

        let activity = |cx: &mut TestAppContext| cx.update(|cx| chat.read(cx).activity());
        for window in [first, second] {
            views::frame(cx, window);
        }
        assert_eq!(activity(cx), Activity::Finished, "no window is in front");
        cx.update_window(second, |_, window, _| window.activate_window())
            .expect("the window");
        cx.run_until_parked();
        views::frame(cx, second);
        assert_eq!(activity(cx), Activity::Idle, "seen in the second window");

        type_in(cx, first, "Keep me");
        cx.update_window(first, |_, window, _| window.remove_window())
            .expect("the window");
        cx.run_until_parked();
        views::frame(cx, second);
        assert_eq!(drawn_in(cx), [second]);
        type_in(cx, second, " going");
        assert_eq!(field(cx, second), "Keep me going");
        assert_eq!(cx.update(|cx| chat.read(cx).draft(cx)), "Keep me going");
    }

    /// The plans that are asked about follow each other under one id. The question never stands
    /// over the plan before, whose view would keep it until it has read the next one; a plan that
    /// grows as it is written stays in its view.
    #[gpui_kit::test]
    fn another_text_is_never_shown_as_the_one_before(cx: &mut TestAppContext) {
        views::setup(cx);
        cx.update(crate::init);
        let (window, chat) = views::open(cx, |window, cx| {
            AgentView::new(None, "/nonexistent/claude", window, cx)
        });
        let shown = |cx: &mut TestAppContext, plan: &str| {
            views::with_window(cx, window, &chat, |chat, _, cx| {
                let id = (EntryId(u64::MAX), 0);
                chat.kept_text(id, plan, cx);
                let view = chat.surfaces[0].texts[&id].1.view.clone();
                let text = view.read(cx).rendered_text().source().to_owned();
                (view.entity_id(), text)
            })
        };
        let [first, second] = ["Delete it.\n\n", "Keep it.\n\n"].map(|step| step.repeat(800));
        shown(cx, &first);
        cx.run_until_parked();
        let (view, text) = shown(cx, &first);
        assert_eq!(text, first);
        let grown = format!("{first}The end.\n");
        assert_eq!(shown(cx, &grown), (view, first));
        assert_eq!(shown(cx, &second).1, "");
        cx.run_until_parked();
        assert_eq!(shown(cx, &second).1, second);
    }
}
