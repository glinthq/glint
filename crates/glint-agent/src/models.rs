//! The models and commands an agent offers, as every part of the crate names them, and the
//! catalogue of Claude Code's. What each agent listed last is asked through
//! [`crate::session::known_models`].

use std::fmt;

use serde::{Deserialize, Serialize};

/// A model the CLI offers (from its `initialize` answer), or one of the
/// catalogue ([`current_models`], [`more_models`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// What `set_model` takes: `default`, `opus`, `sonnet`, an id.
    pub value: String,
    /// The CLI's name for it ("Default (recommended)", "Opus"), or the
    /// catalogue's ("Opus 5.6").
    pub name: String,
    /// "Opus 4.8 with 1M context · Best for everyday, complex tasks".
    pub description: String,
    /// The effort levels it takes (empty: unknown, or none).
    pub effort_levels: Vec<String>,
    /// The id Claude Code's alias stands for today (`opus`: `claude-opus-5-6`);
    /// `None`: it did not say (an older CLI, another agent).
    pub resolved_id: Option<String>,
    /// Whether fast mode speeds it up; `None`: unknown.
    pub fast_mode: Option<bool>,
}

impl ModelInfo {
    /// The model as a menu names it: the version the CLI's alias stands for
    /// ("Opus 4.8 (1M)" for the CLI's "Opus"), else the name.
    pub fn title(&self) -> String {
        if self.value == "default" {
            return "Default".into();
        }
        match self.resolved() {
            Some(resolved) => resolved,
            None => self.name.clone(),
        }
    }

    /// What an alias stands for, from the CLI's description: "Opus 4.8 (1M)".
    pub fn resolved(&self) -> Option<String> {
        let (first, _) = self.description.split_once(" · ")?;
        let first = first.trim();
        // The catalogue's own entries describe themselves, not a version.
        first
            .chars()
            .any(|c| c.is_ascii_digit())
            .then(|| first.replace(" with 1M context", " (1M)"))
    }

    /// What it is good for: the description without the version.
    pub fn summary(&self) -> &str {
        match self.description.split_once(" · ") {
            Some((_, rest)) if self.resolved().is_some() => rest,
            _ => &self.description,
        }
    }
}

fn catalogue(models: &[(&str, &str, &str)]) -> Vec<ModelInfo> {
    models
        .iter()
        .map(|(value, name, description)| ModelInfo {
            value: (*value).into(),
            name: (*name).into(),
            description: (*description).into(),
            effort_levels: EFFORT_LEVELS
                .iter()
                .map(|level| level.to_string())
                .collect(),
            ..ModelInfo::default()
        })
        .collect()
}

/// Every effort level, weakest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// An effort level as a menu names it.
pub fn effort_label(level: &str) -> &str {
    match level {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra",
        "max" => "Max",
        // Codex's own.
        "none" => "None",
        "minimal" => "Minimal",
        "ultra" => "Ultra",
        other => other,
    }
}

/// The current models as this version of Glint knows them, for a menu opened
/// before Claude Code listed its own ([`claude_models`]). They are named by
/// their ids, so an older CLI passes them on as they are.
pub fn current_models() -> Vec<ModelInfo> {
    catalogue(&[
        (
            "claude-opus-5-6",
            "Opus 5.6",
            "Most capable for everyday, complex work",
        ),
        (
            "claude-fable-5-2",
            "Fable 5.2",
            "For the hardest and longest-running tasks",
        ),
        (
            "claude-sonnet-5-5",
            "Sonnet 5.5",
            "Fast and capable, for routine work",
        ),
        (
            "claude-haiku-5-5",
            "Haiku 5.5",
            "Fastest, for quick answers",
        ),
    ])
}

/// Earlier models that are still served ("More models").
pub fn more_models() -> Vec<ModelInfo> {
    catalogue(&[
        ("claude-opus-5-5", "Opus 5.5", ""),
        ("claude-fable-5-1", "Fable 5.1", ""),
        ("claude-haiku-4-5", "Haiku 4.5", ""),
        ("claude-sonnet-5", "Sonnet 5", ""),
        ("claude-opus-5", "Opus 5", ""),
        ("claude-fable-5", "Fable 5", ""),
        ("claude-opus-4-8", "Opus 4.8", ""),
        ("claude-opus-4-7", "Opus 4.7", ""),
        ("claude-opus-4-6", "Opus 4.6", ""),
        ("claude-sonnet-4-6", "Sonnet 4.6", ""),
    ])
    .into_iter()
    .map(|mut info| {
        // They came before the Extra level, and so before ultracode.
        if ["claude-haiku-4-5", "claude-opus-4-6", "claude-sonnet-4-6"]
            .contains(&info.value.as_str())
        {
            info.effort_levels.retain(|level| level != "xhigh");
        }
        info
    })
    .collect()
}

/// What Claude's model menu lists, from what the CLI said it has (`models`):
/// the current models, and the earlier ones ("More models").
///
/// The current ones are the CLI's own, so a model Glint has not heard of is
/// there as soon as Claude Code has it. They are named by the ids its aliases
/// stand for: a chat stays on the version picked in it. A CLI that does not
/// give the ids leaves Glint's own list.
pub fn claude_models(models: &[ModelInfo]) -> (Vec<ModelInfo>, Vec<ModelInfo>) {
    let mut current: Vec<ModelInfo> = Vec::new();
    for info in models.iter().filter(|info| info.value != "default") {
        let Some(id) = &info.resolved_id else {
            continue;
        };
        if current.iter().all(|known| &known.value != id) {
            current.push(ModelInfo {
                value: id.clone(),
                name: name_from_id(id),
                ..info.clone()
            });
        }
    }
    if current.is_empty() {
        return (current_models(), more_models());
    }
    let more = [current_models(), more_models()]
        .concat()
        .into_iter()
        .filter(|info| current.iter().all(|known| known.value != info.value))
        .collect();
    (current, more)
}

/// A Claude model Glint has no name for, by its id: `claude-opus-5-7` is
/// "Opus 5.7". Any other id stays as it is.
pub(crate) fn name_from_id(id: &str) -> String {
    let bare = bare_model_id(id);
    let mut parts = bare.strip_prefix("claude-").unwrap_or_default().split('-');
    let family = parts.next().unwrap_or_default();
    let version: Vec<&str> = parts.collect();
    let is_version = matches!(version.len(), 1 | 2)
        && version
            .iter()
            .all(|part| matches!(part.len(), 1 | 2) && part.bytes().all(|b| b.is_ascii_digit()));
    let mut letters = family.chars();
    match letters.next() {
        Some(first) if is_version => format!(
            "{}{} {}",
            first.to_ascii_uppercase(),
            letters.as_str(),
            version.join(".")
        ),
        _ => bare.to_string(),
    }
}

/// A slash command the CLI knows (`/compact`, skills, custom commands).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
}

/// The one of `models` that `name` names as people and other agents write it: its id, what it
/// is called ("Auto", "Opus 5.6"), or its id without the settings behind it.
pub(crate) fn model_named<'a>(models: &'a [ModelInfo], name: &str) -> Option<&'a ModelInfo> {
    let name = name.trim();
    let is = |text: &str| text.eq_ignore_ascii_case(name);
    models
        .iter()
        .find(|model| model.value == name)
        .or_else(|| models.iter().find(|model| is(&model.value)))
        .or_else(|| {
            models
                .iter()
                .find(|model| is(&model.name) || is(&model.title()))
        })
        .or_else(|| models.iter().find(|model| is(bare_model_id(&model.value))))
}

/// An agent was asked for a model it does not offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoModel {
    /// The agent's name: "Cursor".
    pub agent: String,
    /// The model asked for.
    pub name: String,
    /// Those it offers, by name; the id behind one that says something else.
    pub offered: Vec<String>,
}

impl NoModel {
    pub(crate) fn new(agent: &str, name: &str, models: &[ModelInfo]) -> Self {
        let offered = models.iter().map(|model| {
            if model.name.is_empty() || model.name.eq_ignore_ascii_case(&model.value) {
                model.value.clone()
            } else {
                format!("{} ({})", model.name, model.value)
            }
        });
        NoModel {
            agent: agent.to_owned(),
            name: name.trim().to_owned(),
            offered: offered.collect(),
        }
    }
}

impl fmt::Display for NoModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let NoModel {
            agent,
            name,
            offered,
        } = self;
        match offered.as_slice() {
            [] => write!(
                f,
                "{agent} lets nobody choose its model, so \"{name}\" cannot be used."
            ),
            offered => write!(
                f,
                "{agent} has no model \"{name}\". It has: {}.",
                offered.join(", ")
            ),
        }
    }
}

impl std::error::Error for NoModel {}

/// A model id without the settings an agent appends to it: Cursor's
/// `kimi-k3[reasoning=medium]` is `kimi-k3`.
pub fn bare_model_id(model: &str) -> &str {
    model.split('[').next().unwrap_or(model)
}

/// The models offered before the CLI has said which it has.
pub fn default_models() -> Vec<ModelInfo> {
    [
        ("default", "Default", "The model Claude Code is set to use"),
        ("opus", "Opus", "Most capable, for complex work"),
        ("sonnet", "Sonnet", "Fast and capable, for everyday work"),
        ("haiku", "Haiku", "Fastest, for quick answers"),
    ]
    .into_iter()
    .map(|(value, name, description)| ModelInfo {
        value: value.into(),
        name: name.into(),
        description: description.into(),
        ..ModelInfo::default()
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Agent;
    use crate::session::choose_model;

    /// A model is found by what a chat's agent or a person calls it. What Glint does not know is
    /// left for the CLI to refuse, and an agent that has listed its models has no other. A menu
    /// names an alias by the version it stands for.
    #[test]
    fn a_model_is_found_and_named() {
        let newest = current_models()[0].clone();
        for (name, id) in [
            (newest.name.as_str(), newest.value.as_str()),
            (&newest.value.to_uppercase(), &newest.value),
            (" Haiku ", "haiku"),
            ("Default", "default"),
            ("", "default"),
            ("some-model-of-2030", "some-model-of-2030"),
        ] {
            assert_eq!(choose_model(Agent::Claude, name), Ok(id.to_owned()));
        }
        // Codex and an ACP agent have listed nothing yet.
        for agent in [Agent::Codex, Agent::Cursor] {
            assert_eq!(choose_model(agent, "Auto"), Ok("Auto".to_owned()));
        }

        let model = |value: &str, name: &str, description: &str| ModelInfo {
            value: value.into(),
            name: name.into(),
            description: description.into(),
            ..ModelInfo::default()
        };
        let models = [
            model("default[]", "Auto", ""),
            model("kimi-k3[reasoning=medium]", "Kimi K3", ""),
            model("auto-review", "auto-review", ""),
        ];
        let found = |name| model_named(&models, name).map(|model| model.value.as_str());
        assert_eq!(found("auto"), Some("default[]"));
        assert_eq!(found("KIMI-K3"), Some("kimi-k3[reasoning=medium]"));
        assert_eq!(found("kimi"), None);
        assert_eq!(
            NoModel::new("Cursor", "kimi", &models).to_string(),
            "Cursor has no model \"kimi\". It has: Auto (default[]), Kimi K3 \
             (kimi-k3[reasoning=medium]), auto-review."
        );

        let opus = "Opus 4.8 with 1M context · Best for everyday, complex tasks";
        let quick = "Fastest · For quick answers";
        #[rustfmt::skip]
        let rows = [
            ("opus[1m]", "Opus", opus, "Opus 4.8 (1M)", Some("Opus 4.8 (1M)"), "Best for everyday, complex tasks"),
            ("default", "Default (recommended)", opus, "Default", Some("Opus 4.8 (1M)"),
                "Best for everyday, complex tasks"),
            // The words before the dot name no version.
            ("haiku", "Haiku", quick, "Haiku", None, quick),
        ];
        for (value, name, description, title, stands_for, summary) in rows {
            let model = model(value, name, description);
            assert_eq!(model.title(), title);
            assert_eq!(model.resolved().as_deref(), stands_for, "{value}");
            assert_eq!(model.summary(), summary);
        }
        assert_eq!(effort_label("xhigh"), "Extra");
    }
}
