//! Custom fields of every kind as text.

use glint_youtrack::fake::{FakeIssue, Server, TOKEN};
use glint_youtrack::{Address, Client, Token};
use serde_json::{Value, json};

#[test]
fn custom_fields() {
    let server = Server::start();
    let mut issue = FakeIssue::new("2-1", "ADM-1", "Fields")
        .field(
            "MultiVersionIssueCustomField",
            "version[*]",
            "Fix versions",
            json!([{"name": "1.0"}, {"name": "1.1"}]),
        )
        .field(
            "SingleUserIssueCustomField",
            "user[1]",
            "Assignee",
            Value::Null,
        )
        .field(
            "MultiUserIssueCustomField",
            "user[*]",
            "Reviewers",
            json!([]),
        )
        .field(
            "SingleUserIssueCustomField",
            "user[1]",
            "Tester",
            json!({"id": "1-3", "login": "jane", "name": "Jane Doe"}),
        )
        .field(
            "TextIssueCustomField",
            "text",
            "Steps",
            json!({"text": "One\nTwo"}),
        )
        .field(
            "DateIssueCustomField",
            "date",
            "Due Date",
            json!(1_797_940_800_000_i64),
        )
        .field(
            "SimpleIssueCustomField",
            "date and time",
            "Seen at",
            json!(1_797_940_800_000_i64),
        )
        .field(
            "PeriodIssueCustomField",
            "period",
            "Estimation",
            json!({"minutes": 90, "presentation": "1h 30m"}),
        )
        .field("SimpleIssueCustomField", "integer", "Votes", json!(7))
        .field(
            "SimpleIssueCustomField",
            "string",
            "Browser",
            json!("Firefox"),
        );
    // The state is known by its type, whatever the project calls it.
    issue = issue.field(
        "StateMachineIssueCustomField",
        "state[1]",
        "Этап",
        json!({"name": "In Review", "localizedName": "На проверке"}),
    );
    server.put(issue);
    let client = Client::new(
        Address::parse(&server.url()).expect("an address"),
        Token::new(TOKEN).expect("a token"),
    );
    let issue = client.issue("ADM-1").expect("the issue");
    let fields: Vec<(&str, &str)> = issue
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.value.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            ("State", "In Progress"),
            ("Priority", "Major"),
            ("Fix versions", "1.0, 1.1"),
            ("Tester", "Jane Doe"),
            ("Steps", "One\nTwo"),
            ("Due Date", "2026-12-22"),
            ("Seen at", "2026-12-22 12:00 UTC"),
            ("Estimation", "1h 30m"),
            ("Votes", "7"),
            ("Browser", "Firefox"),
            ("Этап", "На проверке"),
        ]
    );
    assert_eq!(issue.row.state.as_deref(), Some("In Progress"));
    assert_eq!(issue.row.priority.as_deref(), Some("Major"));

    // Only the renamed one, and a project without a state at all.
    let by = |fields: Value| {
        server.route(
            "/api/issues/ADM-2",
            glint_youtrack::fake::Reply::json(
                200,
                &json!({"id": "2-2", "idReadable": "ADM-2", "summary": "x", "customFields": fields})
                    .to_string(),
            ),
        );
        let state = client.issue_row("ADM-2").expect("the row").state;
        server.unroute("/api/issues/ADM-2");
        state
    };
    assert_eq!(
        by(json!([{"$type": "StateIssueCustomField", "name": "Этап", "value": {"name": "Open"}}]))
            .as_deref(),
        Some("Open")
    );
    assert_eq!(by(json!([])), None);
}
