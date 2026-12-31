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

glint_extension_api::register!(Panel);
