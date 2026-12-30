//! What the message field suggests while its text is a slash command being
//! typed: "/" lists the commands, "/com" those it matches, "/model op" the
//! models whose names match.
//!
//! There are two kinds of command of their own:
//!
//! - **The agent's own** go as the message's text, as in the agent's own app. Claude Code's
//!   handshake lists them: its built-in ones, the project's and the person's commands, and skills.
//!   An ACP agent (Cursor) sends its list. Codex's server takes none: `/compact`, `/review` and
//!   `/goal` are requests Glint makes of it.
//! - **The chat's** — `/model`, `/effort`, `/permissions`, `/plan`, `/fast`,
//!   `/new`, `/history`, `/btw` — Glint carries out itself, as its menus would.
//!
//! Between them are the **skills** the agent does not know itself, whose text Glint sends.
//!
//! Everything here is plain data: the chat's view draws the [`Section`]s and
//! does a row's [`Action`].

use glint_agent::skills::Skill;
use glint_agent::{Agent, PermissionMode, SlashCommand};

use super::side;

/// One of the chat's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatCommand {
    /// Picks the model (the model menu's).
    Model,
    /// Picks the effort (the model menu's Effort).
    Effort,
    /// Picks the permission mode (the mode menu's).
    Permissions,
    /// Turns plan mode on or off.
    Plan,
    /// Turns Claude Code's fast mode on or off.
    Fast,
    /// Starts a new chat.
    New,
    /// Opens Past Chats.
    History,
    /// Continues the chat in another agent.
    Continue,
    /// Asks a question beside the chat.
    Side,
}

impl ChatCommand {
    /// Every one, in the list's order.
    pub const ALL: [ChatCommand; 9] = [
        ChatCommand::Model,
        ChatCommand::Effort,
        ChatCommand::Permissions,
        ChatCommand::Plan,
        ChatCommand::Fast,
        ChatCommand::New,
        ChatCommand::History,
        ChatCommand::Continue,
        ChatCommand::Side,
    ];

    /// What follows the slash.
    pub fn name(self) -> &'static str {
        match self {
            ChatCommand::Model => "model",
            ChatCommand::Effort => "effort",
            ChatCommand::Permissions => "permissions",
            ChatCommand::Plan => "plan",
            ChatCommand::Fast => "fast",
            ChatCommand::New => "new",
            ChatCommand::History => "history",
            ChatCommand::Continue => "continue",
            ChatCommand::Side => side::NAMES[0],
        }
    }

    fn description(self) -> &'static str {
        match self {
            ChatCommand::Model => "Choose the model",
            ChatCommand::Effort => "Choose how much the model reasons",
            ChatCommand::Permissions => "Choose what the agent may do without asking",
            ChatCommand::Plan => "Plan mode: the agent plans before it edits",
            ChatCommand::Fast => "Fast mode: faster output where the model has it",
            ChatCommand::New => "Start a new chat",
            ChatCommand::History => "Open Past Chats",
            ChatCommand::Continue => "Continue in another agent",
            ChatCommand::Side => "Ask about this chat without adding to it",
        }
    }

    /// Whether `/name` is this command: a side question has two names, one from each agent.
    pub(super) fn is_called(self, name: &str) -> bool {
        self.name() == name || (self == ChatCommand::Side && side::NAMES.contains(&name))
    }

    /// Whether a chat with `agent` has it: the rest depends on what the agent offers now.
    pub(super) fn is_for(self, agent: Agent) -> bool {
        self != ChatCommand::Side || !agent.speaks_acp()
    }

    /// Whether it picks from a list ("/model opus") rather than acting at once.
    fn has_list(self) -> bool {
        matches!(
            self,
            ChatCommand::Model
                | ChatCommand::Effort
                | ChatCommand::Permissions
                | ChatCommand::Continue
        )
    }
}

/// What picking a row does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Puts the text in the field, for more to follow ("/model ", "/review ").
    Insert(String),
    /// Sends the text as the message.
    Send(String),
    /// Starts a new chat.
    NewChat,
    /// Opens Past Chats.
    History,
    /// Picks the model of this value.
    Model(String),
    /// `None`: the model's default.
    Effort(Option<String>),
    /// Puts the chat in this permission mode.
    Mode(PermissionMode),
    /// Turns fast mode on (true) or off.
    Fast(bool),
    /// Continues the chat in this agent.
    ContinueIn(Agent),
    /// Opens the panel of the side questions.
    SideQuestion,
}

/// An item of a list: a model, an effort level.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice<T> {
    /// What picking it sets.
    pub value: T,
    /// Its name in the list ("Opus 5.5", "High").
    pub title: String,
    /// A line about it, faint.
    pub detail: String,
}

/// What the chat's agent offers, and what is chosen now.
pub struct Offer<'a> {
    /// The chat's agent.
    pub agent: Agent,
    /// The agent's own commands.
    pub commands: &'a [SlashCommand],
    /// The skills it does not know itself.
    pub skills: Vec<&'a Skill>,
    /// The agent has yet to list its commands (Claude Code before its
    /// handshake's answer).
    pub commands_pending: bool,
    /// The model menu's models.
    pub models: Vec<Choice<String>>,
    /// The chosen model's value.
    pub model: &'a str,
    /// Empty: the agent's effort is not set from the chat.
    pub efforts: Vec<Choice<Option<String>>>,
    /// The chosen effort (`None`: the model's default).
    pub effort: Option<&'a str>,
    /// The chat's permission mode.
    pub mode: PermissionMode,
    /// `None`: the agent has no fast mode.
    pub fast: Option<bool>,
    /// The installed agents the chat can continue in, by name.
    pub continue_in: Vec<Choice<Agent>>,
    /// Why it cannot continue now ("Stop the agent first"), if it cannot.
    pub continue_blocked: Option<String>,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// "/compact", or an item's title ("Opus 5.5").
    pub title: String,
    /// What the command takes, as the agent writes it ("[instructions]").
    pub hint: String,
    /// What it does, or a line about the item, faint.
    pub detail: String,
    /// The current choice: the chosen model, Plan mode while it is on.
    pub checked: bool,
    /// What Enter (and a click) does.
    pub enter: Action,
    /// What Tab does.
    pub tab: Action,
}

/// A group of rows under its title.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// "Claude Code", "Chat", "Model".
    pub title: String,
    /// Its rows, the best matches first.
    pub rows: Vec<Row>,
    /// A line in place of rows ("Claude Code lists its commands once it starts").
    pub note: Option<String>,
}

/// What the field suggests for its `text`; empty: nothing (the text is not a
/// command being typed, or nothing matches).
pub fn suggestions(text: &str, offer: &Offer) -> Vec<Section> {
    let Some(rest) = text.strip_prefix('/') else {
        return Vec::new();
    };
    if rest.contains(['\n', '\r']) {
        return Vec::new();
    }
    match rest.split_once(' ') {
        None => commands(rest, offer),
        // Past the name: a chat command's list, or nothing (the agent's own
        // command's text is the agent's to read).
        // `/continue` lists the agents, or says why there are none, even where `/` leaves
        // it out (no other agent installed): the palette's Continue in Another Agent…
        // writes it.
        Some((name, query)) => chat_commands(offer)
            .chain(std::iter::once(ChatCommand::Continue))
            .find(|command| command.name() == name && command.has_list())
            .map(|command| list(command, query.trim(), offer))
            .unwrap_or_default(),
    }
}

/// The rows of `sections`, top to bottom (the rows ↑↓ move through).
pub fn rows(sections: &[Section]) -> Vec<&Row> {
    sections.iter().flat_map(|section| &section.rows).collect()
}

/// Where row `row` (of [`rows`]) is among the lines drawn for `sections`: each
/// section draws its title, then its rows or its note.
pub fn line_of(sections: &[Section], row: usize) -> usize {
    let mut line = 0;
    let mut left = row;
    for section in sections {
        line += 1;
        if left < section.rows.len() {
            return line + left;
        }
        left -= section.rows.len();
        line += section.rows.len().max(usize::from(section.note.is_some()));
    }
    line
}

/// The chat's commands for `offer`'s agent.
fn chat_commands<'a>(offer: &'a Offer) -> impl Iterator<Item = ChatCommand> + 'a {
    ChatCommand::ALL
        .into_iter()
        .filter(move |command| match command {
            ChatCommand::Effort => !offer.efforts.is_empty(),
            ChatCommand::Fast => offer.fast.is_some(),
            ChatCommand::Continue => !offer.continue_in.is_empty(),
            ChatCommand::Plan => {
                PermissionMode::offered(offer.agent).contains(&PermissionMode::Plan)
            }
            command => command.is_for(offer.agent),
        })
}

/// The commands `query` (what follows the slash) matches.
fn commands(query: &str, offer: &Offer) -> Vec<Section> {
    let chat: Vec<ChatCommand> = chat_commands(offer).collect();
    // The agent's own, but for a name the chat's take.
    let own: Vec<(u8, Row)> = offer
        .commands
        .iter()
        .filter(|command| !chat.iter().any(|chat| chat.is_called(&command.name)))
        .filter_map(|command| {
            sent_row(
                query,
                &command.name,
                &command.argument_hint,
                &command.description,
            )
        })
        .collect();
    let skills: Vec<(u8, Row)> = offer
        .skills
        .iter()
        .filter(|skill| !chat.iter().any(|chat| chat.is_called(&skill.name)))
        .filter_map(|skill| sent_row(query, &skill.name, &skill.argument_hint, &skill.description))
        .collect();
    let chats: Vec<(u8, Row)> = chat
        .iter()
        .filter_map(|&command| {
            let names = side::NAMES.iter().filter(|_| command == ChatCommand::Side);
            let rank = std::iter::once(&command.name())
                .chain(names)
                .filter_map(|name| rank(query, name))
                .min()?;
            let (checked, action) = match command {
                ChatCommand::Plan => {
                    let on = offer.mode == PermissionMode::Plan;
                    let mode = if on {
                        PermissionMode::Ask
                    } else {
                        PermissionMode::Plan
                    };
                    (on, Action::Mode(mode))
                }
                ChatCommand::Fast => {
                    let on = offer.fast == Some(true);
                    (on, Action::Fast(!on))
                }
                ChatCommand::New => (false, Action::NewChat),
                ChatCommand::History => (false, Action::History),
                ChatCommand::Side => (false, Action::SideQuestion),
                ChatCommand::Model
                | ChatCommand::Effort
                | ChatCommand::Permissions
                | ChatCommand::Continue => (false, Action::Insert(format!("/{} ", command.name()))),
            };
            // Its words may follow the name.
            let tab = match command {
                ChatCommand::Side => Action::Insert(format!("/{} ", command.name())),
                _ => action.clone(),
            };
            Some((
                rank,
                Row {
                    title: format!("/{}", command.name()),
                    hint: String::new(),
                    detail: command.description().to_string(),
                    checked,
                    enter: action,
                    tab,
                },
            ))
        })
        .collect();
    let mut own_section = section(offer.agent.product(), own);
    if offer.commands_pending && own_section.rows.is_empty() {
        own_section.note = Some(format!(
            "{} lists its commands once it starts",
            offer.agent.product()
        ));
    }
    let chat_section = section("Chat", chats);
    let skill_section = section("Skills", skills);
    // The agent's first (its note too, where its rows will come), then the skills, but for a
    // better match among the chat's.
    let sent = best_rank(query, &own_section).min(best_rank(query, &skill_section));
    let sent_rows = !own_section.rows.is_empty() || !skill_section.rows.is_empty();
    let mut ordered = [own_section, skill_section, chat_section];
    if sent_rows && best_rank(query, &ordered[2]) < sent {
        ordered.rotate_right(1);
    }
    ordered
        .into_iter()
        .filter(|section| !section.rows.is_empty() || section.note.is_some())
        .collect()
}

/// The row of a command that goes as the message's text, if `query` matches it.
fn sent_row(query: &str, name: &str, hint: &str, detail: &str) -> Option<(u8, Row)> {
    let rank = rank(query, name)?;
    let insert = Action::Insert(format!("/{name} "));
    let hint = hint.trim();
    let row = Row {
        title: format!("/{name}"),
        hint: hint.to_string(),
        detail: detail.to_string(),
        checked: false,
        // One that takes nothing goes at once, as in Claude Code.
        enter: if hint.is_empty() {
            Action::Send(format!("/{name}"))
        } else {
            insert.clone()
        },
        tab: insert,
    };
    Some((rank, row))
}

/// The best rank among `section`'s rows.
fn best_rank(query: &str, section: &Section) -> u8 {
    section
        .rows
        .iter()
        .filter_map(|row| rank(query, row.title.trim_start_matches('/')))
        .min()
        .unwrap_or(u8::MAX)
}

/// The list of a chat command, its items matching `query`.
fn list(command: ChatCommand, query: &str, offer: &Offer) -> Vec<Section> {
    let rows: Vec<(u8, Row)> = match command {
        ChatCommand::Model => offer
            .models
            .iter()
            .filter_map(|choice| {
                let rank = rank_item(query, &choice.title, &choice.value)?;
                Some((
                    rank,
                    item(
                        choice,
                        choice.value == offer.model,
                        Action::Model(choice.value.clone()),
                    ),
                ))
            })
            .collect(),
        ChatCommand::Effort => offer
            .efforts
            .iter()
            .filter_map(|choice| {
                let value = choice.value.as_deref().unwrap_or("default");
                let rank = rank_item(query, &choice.title, value)?;
                let checked = choice.value.as_deref() == offer.effort;
                Some((
                    rank,
                    item(choice, checked, Action::Effort(choice.value.clone())),
                ))
            })
            .collect(),
        ChatCommand::Permissions => PermissionMode::offered(offer.agent)
            .iter()
            .filter_map(|&mode| {
                let choice = Choice {
                    value: mode,
                    title: mode.label_for(offer.agent).to_string(),
                    detail: mode.description_for(offer.agent),
                };
                let rank = rank_item(query, &choice.title, mode.as_str())?;
                Some((rank, item(&choice, mode == offer.mode, Action::Mode(mode))))
            })
            .collect(),
        // While a turn runs the list says why it cannot be picked, in place of its rows.
        ChatCommand::Continue => match &offer.continue_blocked {
            Some(why) => {
                return vec![Section {
                    title: "Continue in".to_string(),
                    rows: Vec::new(),
                    note: Some(why.clone()),
                }];
            }
            None if offer.continue_in.is_empty() => {
                return vec![Section {
                    title: "Continue in".to_string(),
                    rows: Vec::new(),
                    note: Some("No other agent is installed".to_string()),
                }];
            }
            None => offer
                .continue_in
                .iter()
                .filter_map(|choice| {
                    let rank = rank_item(query, &choice.title, choice.value.as_str())?;
                    Some((rank, item(choice, false, Action::ContinueIn(choice.value))))
                })
                .collect(),
        },
        _ => return Vec::new(),
    };
    let title = match command {
        ChatCommand::Model => "Model",
        ChatCommand::Effort => "Effort",
        ChatCommand::Continue => "Continue in",
        _ => "Permissions",
    };
    let section = section(title, rows);
    if section.rows.is_empty() {
        Vec::new()
    } else {
        vec![section]
    }
}

/// A list's row for `choice`.
fn item<T>(choice: &Choice<T>, checked: bool, action: Action) -> Row {
    Row {
        title: choice.title.clone(),
        hint: String::new(),
        detail: choice.detail.clone(),
        checked,
        enter: action.clone(),
        tab: action,
    }
}

/// A section of `rows`, the best matches first (in their order otherwise).
fn section(title: &str, mut rows: Vec<(u8, Row)>) -> Section {
    rows.sort_by_key(|(rank, _)| *rank);
    Section {
        title: title.to_string(),
        rows: rows.into_iter().map(|(_, row)| row).collect(),
        note: None,
    }
}

/// How well `query` names a row (lower is better): all of its name, its
/// start, a part of it; `None`: not at all. Descriptions are not searched:
/// their words ("model", "mode") would bring rows no one asked for.
fn rank(query: &str, name: &str) -> Option<u8> {
    let query = query.to_lowercase();
    let name = name.to_lowercase();
    if name == query {
        Some(0)
    } else if name.starts_with(&query) {
        Some(1)
    } else if name.contains(&query) {
        Some(2)
    } else {
        None
    }
}

/// How well `query` names a list's item: by its title, else its value
/// ("opus", "high").
fn rank_item(query: &str, title: &str, value: &str) -> Option<u8> {
    rank(query, title).or_else(|| rank(query, value))
}

#[cfg(test)]
mod tests {
    use glint_tools::test_support::at_row;

    use super::*;

    fn command(name: &str, hint: &str) -> SlashCommand {
        SlashCommand {
            name: name.into(),
            description: "Keeps a summary".into(),
            argument_hint: hint.into(),
        }
    }

    fn claude_commands() -> Vec<SlashCommand> {
        vec![
            command("compact", "[instructions]"),
            command("context", ""),
            command("costs", ""),
            command("cost", ""),
            // Claude Code's own /model is the chat's here.
            command("model", "[model]"),
        ]
    }

    fn choice<T>(value: T, title: &str) -> Choice<T> {
        Choice {
            value,
            title: title.into(),
            detail: String::new(),
        }
    }

    fn offer<'a>(agent: Agent, commands: &'a [SlashCommand]) -> Offer<'a> {
        Offer {
            agent,
            commands,
            skills: Vec::new(),
            commands_pending: false,
            models: vec![
                choice("default".into(), "Default"),
                choice("claude-opus-5-5".into(), "Opus 5.5"),
                choice("claude-sonnet-5-5".into(), "Sonnet 5.5"),
            ],
            model: "claude-opus-5-5",
            efforts: vec![choice(None, "Default"), choice(Some("high".into()), "High")],
            effort: Some("high"),
            mode: PermissionMode::Ask,
            fast: (agent == Agent::Claude).then_some(false),
            continue_in: Vec::new(),
            continue_blocked: None,
        }
    }

    /// The list for `text`: a line for each section, with its title, then its rows, what each
    /// takes and what is chosen now, or its note.
    fn listed(text: &str, offer: &Offer) -> Vec<String> {
        let row = |row: &Row| {
            let chosen = if row.checked { "✓ " } else { "" };
            format!("{chosen}{} {}", row.title, row.hint)
                .trim_end()
                .to_string()
        };
        let sections = suggestions(text, offer);
        let lines = sections.iter().map(|section| {
            let rows: Vec<String> = section.rows.iter().map(row).collect();
            let rest = section.note.clone().unwrap_or_else(|| rows.join(", "));
            format!("{}: {rest}", section.title)
        });
        lines.collect()
    }

    /// The skills of a folder that has three.
    fn skills() -> Vec<Skill> {
        let root = glint_platform::temp::run_dir("glint-agent-ui-slash-skills");
        for (name, header) in [
            (
                "implement",
                "description: Builds a spec\nargument-hint: <spec>",
            ),
            ("lesson", "description: Learns"),
            ("model", "description: Not the chat's"),
        ] {
            let folder = root.join(".claude/skills").join(name);
            std::fs::create_dir_all(&folder).expect("the skill's folder");
            let text = format!("---\n{header}\n---\nText");
            std::fs::write(folder.join("SKILL.md"), text).expect("SKILL.md");
        }
        glint_agent::skills::read(&root, None, true)
    }

    /// Only a command being typed is suggested to. `/` lists the agent's own commands, then the
    /// skills it does not know, then the chat's, which win over the others of their name. Typing
    /// narrows the list by the names alone, the best matches first: the whole name, its start, a
    /// part of it. An agent has only the commands that work with it.
    #[test]
    #[rustfmt::skip]
    fn what_a_slash_lists() {
        let commands = claude_commands();
        let claude = offer(Agent::Claude, &commands);
        for (text, sections) in [
            ("", &[][..]),
            ("compact", &[]),
            (" /compact", &[]),
            ("/compact\nmore", &[]),
            ("/compact now", &[]),
            ("/zzz", &[]),
            ("/summary", &[]),
            ("/", &["Claude Code: /compact [instructions], /context, /costs, /cost",
                "Chat: /model, /effort, /permissions, /plan, /fast, /new, /history, /btw"]),
            ("/co", &["Claude Code: /compact [instructions], /context, /costs, /cost"]),
            ("/ost", &["Claude Code: /costs, /cost"]),
            ("/cost", &["Claude Code: /cost, /costs"]),
            ("/PLA", &["Chat: /plan"]),
            ("/side", &["Chat: /btw"]),
            ("/model ", &["Model: Default, ✓ Opus 5.5, Sonnet 5.5"]),
            ("/model zzz", &[]),
            ("/effort ", &["Effort: Default, ✓ High"]),
            ("/permissions ", &["Permissions: ✓ Ask permissions, Auto accept edits, Plan mode, \
                Auto, Bypass permissions"]),
            // No list, and the agent's own text.
            ("/new ", &[]),
            ("/compact ", &[]),
        ] {
            assert_eq!(listed(text, &claude), sections, "{text:?}");
        }

        let started = Offer { commands_pending: true, ..offer(Agent::Claude, &[]) };
        let note = "Claude Code: Claude Code lists its commands once it starts";
        assert_eq!(listed("/mod", &started), [note, "Chat: /model"]);

        // Codex's own three are there before anything has started. It has no fast mode.
        let folder = std::env::temp_dir();
        let session = glint_agent::Session::with_agent(Agent::Codex, &folder, "/nonexistent/codex");
        assert_eq!(listed("/", &offer(Agent::Codex, session.commands())), [
            "Codex: /compact, /review [branch or instructions], \
                /goal [goal | clear | edit | pause | resume]",
            "Chat: /model, /effort, /permissions, /plan, /new, /history, /btw",
        ]);

        // Cursor's effort is a part of its models' names, and it takes no side question.
        let (skills, commands) = (skills(), [command("summarize", "")]);
        let cursor = Offer {
            skills: skills.iter().collect(),
            efforts: Vec::new(),
            ..offer(Agent::Cursor, &commands)
        };
        assert_eq!(listed("/", &cursor), [
            "Cursor: /summarize",
            "Skills: /implement <spec>, /lesson",
            "Chat: /model, /permissions, /plan, /new, /history",
        ]);
        // The chat's come first where they match better.
        assert_eq!(listed("/pl", &cursor), ["Chat: /plan", "Skills: /implement <spec>"]);
        assert_eq!(listed("/m", &cursor), [
            "Chat: /model, /permissions",
            "Cursor: /summarize",
            "Skills: /implement <spec>",
        ]);
        assert_eq!(suggestions("/imp", &cursor)[0].rows[0].detail, "Builds a spec");
    }

    /// Enter sends a command that takes nothing and lets the person go on writing one that does;
    /// Tab completes both. The chat's own act at once, or open their list, whose items are found
    /// by their name and by their value.
    #[test]
    #[rustfmt::skip]
    fn what_enter_and_tab_do_to_a_command() {
        let insert = |text: &str| Action::Insert(text.into());
        let (skills, commands) = (skills(), claude_commands());
        let mut offer = Offer { skills: skills.iter().collect(), ..offer(Agent::Claude, &commands) };
        // The row on top, what Enter does to it, and Tab where that is something else.
        for (text, title, enter, tab) in [
            ("/cost", "/cost", Action::Send("/cost".into()), Some(insert("/cost "))),
            ("/comp", "/compact", insert("/compact "), None),
            ("/less", "/lesson", Action::Send("/lesson".into()), Some(insert("/lesson "))),
            ("/imp", "/implement", insert("/implement "), None),
            ("/new", "/new", Action::NewChat, None),
            ("/hist", "/history", Action::History, None),
            ("/fast", "/fast", Action::Fast(true), None),
            ("/plan", "/plan", Action::Mode(PermissionMode::Plan), None),
            ("/btw", "/btw", Action::SideQuestion, Some(insert("/btw "))),
            ("/model", "/model", insert("/model "), None),
            ("/model son", "Sonnet 5.5", Action::Model("claude-sonnet-5-5".into()), None),
            ("/model claude-op", "Opus 5.5", Action::Model("claude-opus-5-5".into()), None),
            ("/effort ", "Default", Action::Effort(None), None),
            ("/effort hi", "High", Action::Effort(Some("high".into())), None),
            ("/permissions bypass", "Bypass permissions",
                Action::Mode(PermissionMode::Bypass), None),
        ] {
            let _row = at_row(text);
            let sections = suggestions(text, &offer);
            let row = rows(&sections)[0];
            assert_eq!((row.title.as_str(), &row.enter), (title, &enter));
            assert_eq!(row.tab, tab.unwrap_or(enter), "{text}");
        }
        // On already: once more turns them off.
        (offer.mode, offer.fast) = (PermissionMode::Plan, Some(true));
        assert_eq!(listed("/plan", &offer), ["Chat: ✓ /plan"]);
        assert_eq!(rows(&suggestions("/plan", &offer))[0].enter, Action::Mode(PermissionMode::Ask));
        assert_eq!(listed("/fast", &offer), ["Chat: ✓ /fast"]);
        assert_eq!(rows(&suggestions("/fast", &offer))[0].enter, Action::Fast(false));
    }

    /// `/continue` lists the agents the chat can go on in, and says why it cannot while a turn
    /// runs, or where there is none.
    #[test]
    fn continue_lists_the_other_agents() {
        let commands = claude_commands();
        let mut offer = offer(Agent::Claude, &commands);
        let none = ["Continue in: No other agent is installed"];
        assert_eq!(listed("/continue ", &offer), none);
        offer.continue_in = vec![choice(Agent::Codex, "Codex")];
        assert_eq!(listed("/conti", &offer), ["Chat: /continue"]);
        assert_eq!(listed("/continue ", &offer), ["Continue in: Codex"]);
        let codex = &suggestions("/continue ", &offer)[0].rows[0];
        assert_eq!(codex.enter, Action::ContinueIn(Agent::Codex));
        offer.continue_blocked = Some("Stop the agent first".into());
        let blocked = ["Continue in: Stop the agent first"];
        assert_eq!(listed("/continue ", &offer), blocked);
    }

    /// Where a row is among the lines drawn: each section draws its title, then its rows or its
    /// note.
    #[test]
    fn rows_sit_below_titles_and_notes() {
        let commands = claude_commands();
        let sections = suggestions("/", &offer(Agent::Claude, &commands));
        let lines = [0, 3, 4].map(|row| line_of(&sections, row));
        assert_eq!(
            lines,
            [1, 4, 6],
            "the agent's first and last, the chat's first"
        );
        let started = Offer {
            commands_pending: true,
            ..offer(Agent::Claude, &[])
        };
        assert_eq!(line_of(&suggestions("/", &started), 0), 3);
    }
}
