//! A guest for panel contract tests. A real panel would choose its own view from the sources.
use std::sync::atomic::{AtomicBool, Ordering};

use glint_extension_api::{Extension, Level, host};
use serde_json::{Value, json};

struct Panel;

impl Extension for Panel {
    fn update_panel(id: String, input: String) -> Result<String, String> {
        let request: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        match request["test"].as_str() {
            Some("bad") => return Ok("not json".into()),
            Some("large") => return Ok("x".repeat(2 * 1024 * 1024)),
            Some("trap") => panic!("a broken panel"),
            Some("fail") => return Err("no panel".into()),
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
