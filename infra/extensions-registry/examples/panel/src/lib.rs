//! A panel can choose its own layout, but the host supplies every actionable
//! question. No file, process or network access is needed.
#![forbid(unsafe_code)]

use glint_extension_api::Extension;
use serde_json::{Value, json};

struct Activity;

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
        let mut sections = Vec::new();
        let mut filters =
            vec![json!({"id":"all","label":word("All","Все"),"selected":scope=="all"})];
        let mut total = 0;
        for (key, label) in [
            ("chats", word("Chats", "Чаты")),
            ("tasks", word("Tasks", "Задачи")),
        ] {
            let items = input[key].as_array().map_or(&[][..], Vec::as_slice);
            total += items.len();
            filters.push(json!({"id":key,"label":label,"selected":scope==key}));
            if scope != "all" && scope != key {
                continue;
            }
            let rows: Vec<_> = items
                .iter()
                .take(50)
                .map(|item| {
                    let status = item["stage"].as_str().or_else(|| item["status"].as_str());
                    let meta = match status {
                        Some("waiting") => word("Waiting", "Ждёт"),
                        Some("working" | "in-progress") => word("In progress", "В работе"),
                        Some("queued") => word("Queued", "В очереди"),
                        Some("finished" | "done") => word("Done", "Готово"),
                        Some("idle") => word("Idle", "Пауза"),
                        Some("inbox") => word("Inbox", "Входящие"),
                        Some("plan") => word("Plan", "План"),
                        Some("review") => word("Review", "Проверка"),
                        _ => "",
                    };
                    let mut row = json!({
                        "id":item["id"], "target":item["id"], "title":item["title"],
                        "detail":item["project"], "meta":meta,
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
        Ok(json!({
            "title": title,
            "filters": filters, "sections": sections,
            "empty":word("Nothing to show yet","Пока ничего нет"),
            "state":{"scope":scope},
            "status":{"text":format!("{} {total}",word("Activity","Активность")),"tooltip":title}
        })
        .to_string())
    }
}

glint_extension_api::register!(Activity);
