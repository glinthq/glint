//! An MCP server's question to the person (MCP elicitation), as the question card shows it.
//!
//! Claude Code sends it as its `elicitation` control request, Codex as
//! `mcpServer/elicitation/request`; both carry the server's name, its message, and either a
//! form (a flat JSON schema of text, number, yes/no and one-of-a-list items) or a page to
//! open. The answer is `accept` with the form's content, `decline` or `cancel`, as MCP
//! names them; nothing is declined unseen.

use serde_json::{Map, Value, json};

/// One question, pending until the person answers it.
#[derive(Clone, Debug, PartialEq)]
pub struct McpQuestion {
    /// The agent's id for the request, to answer it by.
    pub request_id: String,
    /// The server that asks, as the agent names it: the card's "Linear asks".
    pub server: String,
    /// The server's message.
    pub message: String,
    /// A form, or a page to open.
    pub kind: QuestionKind,
}

/// What a question asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum QuestionKind {
    /// A form: a field per item of the server's schema, in its order.
    Form(Vec<Field>),
    /// A page to open in the browser (the card shows its host, with Open and Decline).
    Url(String),
}

/// One field of a form.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The key the answer carries it under.
    pub name: String,
    /// Its label: the schema's `title`, else its name.
    pub title: String,
    /// The schema's `description`, shown under the field.
    pub description: Option<String>,
    /// What it takes.
    pub kind: FieldKind,
    /// Whether the server requires it (the card marks it).
    pub required: bool,
    /// The schema's `default`.
    pub default: Option<Value>,
}

/// What a field takes.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    /// Text.
    Text,
    /// A number; `integer`: whole numbers only.
    Number {
        /// Whole numbers only.
        integer: bool,
    },
    /// Yes or no.
    Bool,
    /// One of a list: `(value, label)`.
    Choice(Vec<(String, String)>),
}

/// How the person answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Submit (a form, with its values by field name) or Open (a page).
    Accept(Map<String, Value>),
    /// Decline.
    Decline,
    /// Cancel.
    Cancel,
}

impl Answer {
    /// The answer as MCP's `ElicitResult` (`{action, content?}`), which both agents take.
    pub fn to_value(&self) -> Value {
        match self {
            Answer::Accept(content) if content.is_empty() => json!({ "action": "accept" }),
            Answer::Accept(content) => json!({ "action": "accept", "content": content }),
            Answer::Decline => json!({ "action": "decline" }),
            Answer::Cancel => json!({ "action": "cancel" }),
        }
    }
}

impl McpQuestion {
    /// Reads a question: `server`, `message`, `mode` (`"url"` with `url`, else a form) and
    /// `schema` (the server's `requestedSchema`), `order` the keys' order where the agent
    /// gives it (JSON objects keep none).
    pub fn new(
        request_id: String,
        server: &str,
        message: &str,
        mode: Option<&str>,
        url: Option<&str>,
        schema: Option<&Value>,
        order: Option<&[String]>,
    ) -> Self {
        let kind = match (mode, url) {
            (Some("url"), Some(url)) => QuestionKind::Url(url.to_owned()),
            _ => QuestionKind::Form(fields(schema, order)),
        };
        McpQuestion {
            request_id,
            server: server.to_owned(),
            message: message.to_owned(),
            kind,
        }
    }
}

/// The fields of a flat schema, in `order` where given, else as the schema lists them.
fn fields(schema: Option<&Value>, order: Option<&[String]>) -> Vec<Field> {
    let Some(properties) = schema
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let required: Vec<&str> = schema
        .and_then(|schema| schema.get("required"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut names: Vec<&String> = properties.keys().collect();
    if let Some(order) = order {
        names.sort_by_key(|name| order.iter().position(|o| o == *name).unwrap_or(usize::MAX));
    }
    names
        .into_iter()
        .map(|name| {
            let item = &properties[name];
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
            let kind = match item.get("type").and_then(Value::as_str) {
                Some("boolean") => FieldKind::Bool,
                Some("number") => FieldKind::Number { integer: false },
                Some("integer") => FieldKind::Number { integer: true },
                _ => choices(item).map_or(FieldKind::Text, FieldKind::Choice),
            };
            Field {
                name: name.clone(),
                title: text("title").unwrap_or_else(|| name.clone()),
                description: text("description"),
                kind,
                required: required.contains(&name.as_str()),
                default: item.get("default").cloned(),
            }
        })
        .collect()
}

/// A string item's choices: `enum` (with `enumNames` as labels) or `oneOf` of `{const,
/// title}`.
fn choices(item: &Value) -> Option<Vec<(String, String)>> {
    if let Some(values) = item.get("enum").and_then(Value::as_array) {
        let names = item.get("enumNames").and_then(Value::as_array);
        return Some(
            values
                .iter()
                .enumerate()
                .filter_map(|(i, value)| {
                    let value = value.as_str()?.to_owned();
                    let label = names
                        .and_then(|names| names.get(i))
                        .and_then(Value::as_str)
                        .map_or_else(|| value.clone(), str::to_owned);
                    Some((value, label))
                })
                .collect(),
        );
    }
    let options = item.get("oneOf").and_then(Value::as_array)?;
    Some(
        options
            .iter()
            .filter_map(|option| {
                let value = option.get("const")?.as_str()?.to_owned();
                let label = option
                    .get("title")
                    .and_then(Value::as_str)
                    .map_or_else(|| value.clone(), str::to_owned);
                Some((value, label))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_and_a_page() {
        let schema = json!({
            "type": "object",
            "properties": {
                "team": { "type": "string", "title": "Team", "enum": ["eng", "ops"], "enumNames": ["Engineering", "Operations"] },
                "priority": { "type": "integer", "minimum": 0 },
                "urgent": { "type": "boolean", "default": false },
                "note": { "type": "string", "description": "Anything else" },
                "size": { "type": "string", "oneOf": [{ "const": "s", "title": "Small" }, { "const": "l", "title": "Large" }] }
            },
            "required": ["team"]
        });
        let order = ["team", "priority", "urgent", "note", "size"].map(String::from);
        let question = McpQuestion::new(
            "r1".into(),
            "linear",
            "Which team?",
            Some("form"),
            None,
            Some(&schema),
            Some(&order),
        );
        let QuestionKind::Form(fields) = &question.kind else {
            panic!("a form")
        };
        assert_eq!(
            fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            order
        );
        assert_eq!(fields[0].title, "Team");
        assert!(fields[0].required);
        assert_eq!(
            fields[0].kind,
            FieldKind::Choice(vec![
                ("eng".into(), "Engineering".into()),
                ("ops".into(), "Operations".into())
            ])
        );
        assert_eq!(fields[1].kind, FieldKind::Number { integer: true });
        assert!(!fields[1].required);
        assert_eq!(fields[2].kind, FieldKind::Bool);
        assert_eq!(fields[2].default, Some(json!(false)));
        assert_eq!(fields[3].kind, FieldKind::Text);
        assert_eq!(fields[3].description.as_deref(), Some("Anything else"));
        assert_eq!(
            fields[4].kind,
            FieldKind::Choice(vec![
                ("s".into(), "Small".into()),
                ("l".into(), "Large".into())
            ])
        );

        let page = McpQuestion::new(
            "r2".into(),
            "github",
            "Authorize",
            Some("url"),
            Some("https://github.com/login/device"),
            None,
            None,
        );
        assert_eq!(
            page.kind,
            QuestionKind::Url("https://github.com/login/device".into())
        );

        let mut content = Map::new();
        content.insert("team".into(), json!("eng"));
        assert_eq!(
            Answer::Accept(content).to_value(),
            json!({ "action": "accept", "content": { "team": "eng" } })
        );
        assert_eq!(
            Answer::Accept(Map::new()).to_value(),
            json!({ "action": "accept" })
        );
        assert_eq!(Answer::Decline.to_value(), json!({ "action": "decline" }));
        assert_eq!(Answer::Cancel.to_value(), json!({ "action": "cancel" }));
    }
}
