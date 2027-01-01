//! A guest for panel contract tests. A real panel would choose its own view from the sources.
use std::sync::atomic::{AtomicBool, Ordering};

use glint_extension_api::{Extension, Level, host};
use serde_json::{Value, json};

struct Panel;

impl Extension for Panel {
    fn update_panel(id: String, input: String) -> Result<String, String> {
        let request: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        if id == "probe.crash" {
            panic!("Stop this extension after three traps");
        }
        if id == "probe.counter" {
            if request["event"]["type"] == "refresh" {
                return Ok("malformed".into());
            }
            return Ok(json!({"status":{"text":"0"}}).to_string());
        }
        if id == "probe.answers" {
            let mut rows = Vec::new();
            for chat in request["chats"].as_array().into_iter().flatten() {
                if let Some(question) = chat["questions"][0]["id"].as_str() {
                    rows.push(json!({
                        "id":chat["id"],"title":chat["title"],"target":question,"reply":{"undoMs":60000}
                    }));
                }
            }
            return Ok(
                json!({"sections":[{"id":"now","title":"Questions","rows":rows}]}).to_string(),
            );
        }
        if id == "probe.inbox" {
            return Ok(inbox(&request).to_string());
        }
        if id == "probe.clock" {
            let mut count = request["state"]["count"].as_u64().unwrap_or(0);
            let mut next = request["memory"]["next"].as_u64();
            let mut notify = None;
            match request["event"]["type"].as_str() {
                Some("timer") => {
                    count += 1;
                    next = None;
                    notify = Some("Timer fired");
                }
                Some("action") => next = request["now"].as_u64().map(|now| now + 60_000),
                _ => {}
            }
            return Ok(json!({
                "title": format!("Count {count}"), "wakeAt":next,
                "memory":{"next":next}, "state":{"count":count}, "notify":notify,
                "actions":[{"id":"start","label":"Start","key":"s"}]
            })
            .to_string());
        }
        if id == "probe.error" {
            return Err("This example needs a different data source.".into());
        }
        if id == "probe.sources" {
            return Ok(json!({
                "actions":[{"id":"order","label":"Order","options":[{"id":"recent","label":"Recent"}]}],
                "memory":{
                    "chats":request["chats"],"tasks":request["tasks"],
                    "partial":request["partial"],"event":request["event"]
                }
            })
            .to_string());
        }
        match request["test"].as_str() {
            Some("bad") => return Ok("not json".into()),
            Some("setting") => return Ok(json!({"value":host::setting("probe.style")}).to_string()),
            Some("large") => return Ok("x".repeat(2 * 1024 * 1024)),
            Some("trap") => panic!("a broken panel"),
            Some("fail") => return Err("no panel".into()),
            Some("long-error") => return Err("x".repeat(2 * 1024 * 1024)),
            Some("isolation") => {
                static CALLED: AtomicBool = AtomicBool::new(false);
                let first = !CALLED.swap(true, Ordering::Relaxed);
                let isolated = host::read_file("/", "notes.txt").is_err()
                    && host::active_document().is_none()
                    && host::download("server").is_err()
                    && host::notify(Level::Info, "note", &[]).is_none()
                    && host::open("notes.txt", None).is_err();
                return Ok(json!({"id": id, "first": first, "isolated": isolated}).to_string());
            }
            _ => {}
        }
        Ok(request.to_string())
    }
}

/// One row for each chat with a question, with everything a row can have. Its own keys say what
/// the next view is like: L gives the letters C and ? to the extension, N takes the time for Undo
/// away.
fn inbox(request: &Value) -> Value {
    let (event, memory) = (&request["event"], &request["memory"]);
    let pressed = |id: &str| event["type"] == "action" && event["id"] == id;
    let letters = memory["letters"] == true || pressed("letters");
    let hurry = memory["hurry"] == true || pressed("hurry");
    let scope = match event["type"].as_str() {
        Some("filter") => &event["id"],
        _ => &memory["scope"],
    };
    let scope = scope.as_str().unwrap_or("all");
    let undo = if hurry { 0 } else { 60_000 };
    let mut rows = Vec::new();
    for chat in request["chats"].as_array().into_iter().flatten() {
        let mut row = json!({
            "id":chat["id"], "title":chat["title"], "target":chat["id"], "meta":"1 min",
            "detail":chat["project"],
            "actions":[
                {"id":"snooze","label":"Snooze","icon":"clock","options":[
                    {"id":"hour","label":"One hour","key":"h"},
                    {"id":"day","label":"One day","key":"d"}
                ]},
                {"id":"note","label":"Note"}
            ]
        });
        if let Some(question) = chat["questions"][0]["id"].as_str() {
            row["target"] = question.into();
            row["reply"] = json!({"undoMs":undo});
        }
        rows.push(row);
    }
    let own = |label: &str, id: &str, key: &str| json!({"id":id,"label":label,"key":key});
    let mut actions = vec![own("Letters", "letters", "l"), own("No Undo", "hurry", "n")];
    if letters {
        actions.extend([own("Copy", "copy", "c"), own("Help", "help", "?")]);
    }
    let filter = |id: &str| {
        json!({"id":id,"label":id,"selected":scope==id,"count":rows.len()})
    };
    json!({
        "title":"Inbox", "description":format!("{} in {scope}", rows.len()),
        "filters":[filter("all"), filter("mine")],
        "actions":actions,
        "sections":[{"id":"now","title":"Now","tone":"warning","rows":rows}],
        "memory":{
            "letters":letters, "hurry":hurry, "scope":scope,
            "event":event, "chats":request["chats"]
        }
    })
}

glint_extension_api::register!(Panel);
