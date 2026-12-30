//! Issues as Glint uses them, read from the API's JSON. Fields the answer lacks are empty: a
//! server older or newer than the documentation still gives what it has.

use serde_json::Value;

/// A person of the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    /// The login.
    pub login: String,
    /// The full name, empty when the server gave none.
    pub name: String,
}

impl User {
    /// The full name, else the login.
    pub fn shown_name(&self) -> &str {
        if self.name.is_empty() {
            &self.login
        } else {
            &self.name
        }
    }

    pub(crate) fn read(value: &Value) -> Self {
        Self {
            login: text(value, "login"),
            name: [text(value, "fullName"), text(value, "name")]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_default(),
        }
    }
}

/// A custom field that has a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Its name, as the project calls it.
    pub name: String,
    /// Its value as text; several values are joined with `, `.
    pub value: String,
}

/// An issue as a list shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueRow {
    /// The database id (`2-1734`), which stays when the issue moves to another project.
    pub entity: String,
    /// The id people use (`ADM-12`).
    pub id: String,
    /// The title.
    pub title: String,
    /// The state as the server names it; `None` when the project has no state field.
    pub state: Option<String>,
    /// The priority as the server names it.
    pub priority: Option<String>,
    /// Whether it is resolved.
    pub resolved: bool,
    /// When it last changed, in Unix milliseconds.
    pub updated: i64,
}

impl IssueRow {
    pub(crate) fn read(value: &Value) -> Option<Self> {
        let entity = text(value, "id");
        let id = text(value, "idReadable");
        if entity.is_empty() || id.is_empty() {
            return None;
        }
        Some(Self {
            entity,
            id,
            title: text(value, "summary"),
            state: state_of(value),
            priority: priority_of(value),
            resolved: value["resolved"].is_number(),
            updated: value["updated"].as_i64().unwrap_or_default(),
        })
    }
}

/// An issue, whole.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Issue {
    /// What a list shows of it.
    pub row: IssueRow,
    /// Its page.
    pub url: String,
    /// The description, Markdown (or YouTrack's older wiki text), as written.
    pub description: String,
    /// Who reported it.
    pub reporter: User,
    /// When it was made, in Unix milliseconds.
    pub created: i64,
    /// When it was resolved, in Unix milliseconds.
    pub resolved_at: Option<i64>,
    /// Every custom field that has a value, in the project's order.
    pub fields: Vec<Field>,
    /// The comments, oldest first, without the deleted ones.
    pub comments: Vec<Comment>,
    /// The files, without the deleted ones.
    pub attachments: Vec<Attachment>,
}

/// A comment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    /// Its id.
    pub entity: String,
    /// Who wrote it.
    pub author: User,
    /// When, in Unix milliseconds.
    pub created: i64,
    /// What it says.
    pub text: String,
    /// Only some people see it.
    pub limited: bool,
}

impl Comment {
    /// The comment; `None` when it was deleted.
    pub(crate) fn read(value: &Value) -> Option<Self> {
        (value["deleted"] != true).then(|| Self {
            entity: text(value, "id"),
            author: User::read(&value["author"]),
            created: value["created"].as_i64().unwrap_or_default(),
            text: text(value, "text"),
            limited: is_limited(value),
        })
    }
}

/// A file of an issue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attachment {
    /// Its id.
    pub entity: String,
    /// Its name, as the person who attached it had it: not safe as a path.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where it is: a full address, signed by the server, so it needs no token.
    pub url: String,
    /// Only some people see it, or the comment it is attached to.
    pub limited: bool,
}

impl Attachment {
    /// The file on a server at `origin`; `None` when it was deleted or not published.
    pub(crate) fn read(value: &Value, origin: &str) -> Option<Self> {
        if value["removed"] == true || value["draft"] == true || value["comment"]["deleted"] == true
        {
            return None;
        }
        let url = text(value, "url");
        Some(Self {
            entity: text(value, "id"),
            name: text(value, "name"),
            size: value["size"].as_u64().unwrap_or_default(),
            url: if url.starts_with('/') && !url.starts_with("//") {
                format!("{origin}{url}")
            } else {
                url
            },
            limited: is_limited(value) || is_limited(&value["comment"]),
        })
    }
}

pub(crate) fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// Whether only some people see it. A visibility of a kind Glint does not know counts as
/// limited: showing too little is the safer mistake.
fn is_limited(value: &Value) -> bool {
    match value["visibility"]["$type"].as_str() {
        Some(kind) => kind != "UnlimitedVisibility",
        None => false,
    }
}

fn custom(value: &Value) -> impl Iterator<Item = &Value> {
    value["customFields"].as_array().into_iter().flatten()
}

/// Every custom field that has a value.
pub(crate) fn fields_of(issue: &Value) -> Vec<Field> {
    custom(issue)
        .filter_map(|field| {
            Some(Field {
                name: text(field, "name"),
                value: value_of(field)?,
            })
        })
        .collect()
}

fn type_of(field: &Value) -> &str {
    field["projectCustomField"]["field"]["fieldType"]["id"]
        .as_str()
        .unwrap_or_default()
}

/// The state, found by the field's type: a project may call the field anything.
fn state_of(issue: &Value) -> Option<String> {
    custom(issue)
        .filter(|field| {
            matches!(
                field["$type"].as_str(),
                Some("StateIssueCustomField" | "StateMachineIssueCustomField")
            ) || type_of(field).starts_with("state")
        })
        .find_map(value_of)
}

/// The priority. It is an ordinary list field, so only its name tells it: YouTrack makes
/// every project's as "Priority", and a server may show it translated.
fn priority_of(issue: &Value) -> Option<String> {
    let named = |name: &str| ["priority", "приоритет"].contains(&name.to_lowercase().as_str());
    custom(issue)
        .filter(|field| {
            named(field["name"].as_str().unwrap_or_default())
                || named(
                    field["projectCustomField"]["field"]["name"]
                        .as_str()
                        .unwrap_or_default(),
                )
        })
        .find_map(value_of)
}

fn value_of(field: &Value) -> Option<String> {
    let kind = field["$type"].as_str().unwrap_or_default();
    let field_type = type_of(field);
    let one = |value: &Value| -> Option<String> {
        let text = match value {
            Value::Null => return None,
            Value::Bool(b) => b.to_string(),
            Value::String(text) => text.clone(),
            Value::Number(number) => match number.as_i64() {
                // A date has no time of day: YouTrack keeps it as noon UTC.
                Some(at) if kind == "DateIssueCustomField" || field_type == "date" => day(at),
                Some(at) if field_type == "date and time" => moment(at),
                _ => number.to_string(),
            },
            Value::Object(object) => [
                "localizedName",
                "fullName",
                "name",
                "presentation",
                "text",
                "login",
                "id",
            ]
            .iter()
            .filter_map(|key| object.get(*key)?.as_str())
            .find(|text| !text.trim().is_empty())?
            .to_owned(),
            Value::Array(_) => return None,
        };
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    match &field["value"] {
        Value::Array(values) => {
            let all: Vec<String> = values.iter().filter_map(one).collect();
            (!all.is_empty()).then(|| all.join(", "))
        }
        value => one(value),
    }
}

/// A day, `2026-12-22`, from Unix milliseconds.
fn day(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// A moment, `2026-12-22 14:05 UTC`, from Unix milliseconds. In UTC, as the other times of a
/// task's copy: its folder is read on more than one machine.
pub fn moment(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}
