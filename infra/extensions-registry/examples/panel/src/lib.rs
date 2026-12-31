//! A panel can choose its own layout, but the host supplies every actionable
//! question. No file, process or network access is needed.
#![forbid(unsafe_code)]

use glint_extension_api::Extension;
use serde_json::{Value, json};

struct Activity;

/// Where a task stands on the board, or what a chat does.
fn status(item: &Value) -> &str {
    let stage = item["stage"].as_str();
    stage.or_else(|| item["status"].as_str()).unwrap_or_default()
}

impl Extension for Activity {
    fn update_panel(_id: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let en = input["locale"] != "ru";
        let word =
            |english: &'static str, russian: &'static str| if en { english } else { russian };
        let mut scope = input["state"]["scope"].as_str().unwrap_or("all");
        if input["event"]["type"] == "filter" {
            scope = input["event"]["id"].as_str().unwrap_or("all");
        }
        let all = || {
            let lists = ["chats", "tasks"].iter().filter_map(|key| input[*key].as_array());
            lists.flatten()
        };
        // What the person hid, with the status it had then. A row whose status changed is let go
        // for good: hidden by the old note, a chat that waits a second time would never be seen.
        // Memory lasts as long as the panel: nothing has to be remembered after a restart.
        let mut hidden = serde_json::Map::new();
        for item in all() {
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            let event = &input["event"];
            let now = event["type"] == "action" && event["id"] == "hide" && event["owner"] == id;
            if now || input["memory"]["hidden"][id] == status(item) {
                hidden.insert(id.to_owned(), status(item).into());
            }
        }
        if input["event"]["type"] == "action" && input["event"]["id"] == "show" {
            hidden.clear();
        }
        let mut sections = Vec::new();
        let mut filters =
            vec![json!({"id":"all","label":word("All","Все"),"selected":scope=="all"})];
        let mut total = 0;
        let mut any_hidden = false;
        for (key, label) in [
            ("chats", word("Chats", "Чаты")),
            ("tasks", word("Tasks", "Задачи")),
        ] {
            let all = input[key].as_array().map_or(&[][..], Vec::as_slice);
            let items: Vec<_> = all
                .iter()
                .filter(|item| {
                    let id = item["id"].as_str().unwrap_or_default();
                    !hidden.contains_key(id)
                })
                .collect();
            any_hidden |= items.len() < all.len();
            total += items.len();
            // The number stands on the filter itself.
            filters.push(json!({"id":key,"label":label,"selected":scope==key,"count":items.len()}));
            if scope != "all" && scope != key {
                continue;
            }
            let rows: Vec<_> = items
                .iter()
                .take(50)
                .map(|item| {
                    let meta = match status(item) {
                        "waiting" => word("Waiting", "Ждёт"),
                        "working" | "in-progress" => word("In progress", "В работе"),
                        "queued" => word("Queued", "В очереди"),
                        "finished" | "done" => word("Done", "Готово"),
                        "idle" => word("Idle", "Пауза"),
                        "inbox" => word("Inbox", "Входящие"),
                        "plan" => word("Plan", "План"),
                        "review" => word("Review", "Проверка"),
                        _ => "",
                    };
                    // An action with an icon stands in the row's corner.
                    let hide = json!({
                        "id":"hide", "icon":"archive", "key":"h",
                        "label":word("Hide until it changes", "Скрыть до изменений"),
                    });
                    let mut row = json!({
                        "id":item["id"], "target":item["id"], "title":item["title"],
                        "detail":item["project"], "meta":meta, "actions":[hide],
                    });
                    if let Some(question) = item["questions"].as_array().and_then(|q| q.first()) {
                        row["target"] = question["id"].clone();
                        row["reply"] = json!({"undoMs":2500});
                    }
                    row
                })
                .collect();
            if !rows.is_empty() {
                sections.push(json!({"id":key, "title":label, "count":items.len(), "rows":rows}));
            }
        }
        let title = word("Project activity", "Активность проектов");
        let show = json!({"id":"show","icon":"undo","label":word("Show hidden","Показать скрытые")});
        let actions = if any_hidden { vec![show] } else { Vec::new() };
        Ok(json!({
            "title": title,
            "filters": filters, "actions": actions, "sections": sections,
            "empty":word("Nothing to show yet","Пока ничего нет"),
            "state":{"scope":scope}, "memory":{"hidden":hidden},
            "status":{"text":format!("{} {total}",word("Activity","Активность")),"tooltip":title}
        })
        .to_string())
    }
}

glint_extension_api::register!(Activity);
