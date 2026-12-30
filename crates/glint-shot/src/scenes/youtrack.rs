//! YouTrack's issues in Work.

use glint_app::workspace::work_asks::*;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glint_base::tools::ToolId;
use gpui_kit::App;

use super::work::make_work_tasks;
use crate::demo::Demo;
use crate::scene::{Scene, Step, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    // The form, the picker, the card's mark, the panel's row.
    "youtrack-connect",
    "youtrack-connect-error",
    "youtrack-picker",
    "youtrack-picker-empty",
    "youtrack-picker-failure",
    "work-board-youtrack",
    "work-panel-youtrack",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    youtrack_scenes()
}

/// What a YouTrack scene shows.
#[derive(Clone, Copy, PartialEq)]
enum YouTrackShot {
    /// The Connect form, empty.
    Form,
    /// The form with an unencrypted address and a refused token.
    FormError,
    /// The issues, two of them in Work.
    Picker,
    /// No issue for the text.
    Empty,
    /// A server that does not answer.
    Failure,
    /// The board: an issue's id on its card, a dot on the one that changed.
    Board,
    /// The panel of the task whose issue changed.
    Panel,
}

/// The stand-in YouTrack of the scenes, with one project's issues.
fn youtrack_server() -> &'static glint_youtrack::fake::Server {
    use glint_youtrack::fake::{FakeIssue, Server};
    static SERVER: std::sync::OnceLock<Server> = std::sync::OnceLock::new();
    SERVER.get_or_init(|| {
        let server = Server::start();
        for (n, id, title, state) in [
            (
                1,
                "ADM-412",
                "Notebook list takes nine seconds to open",
                "In Progress",
            ),
            (2, "ADM-409", "Export to CSV loses the time zone", "Open"),
            (
                3,
                "ADM-398",
                "Reminder form accepts a date in the past",
                "Open",
            ),
            (
                4,
                "OPS-77",
                "Rotate the staging certificates",
                "To be discussed",
            ),
            (
                5,
                "ADM-371",
                "Remember the filter between visits",
                "Submitted",
            ),
        ] {
            server.put(
                FakeIssue::new(&format!("2-{n}"), id, title)
                    .state(state)
                    .description("Steps, what is expected and what happens instead.")
                    .updated(1_797_928_000_000 - i64::from(n)),
            );
        }
        server
    })
}

/// YouTrack in Work: the form, the picker, a card's mark and the panel's row.
fn youtrack_scenes() -> Vec<Scene> {
    use glint_l10n::Locale;
    [
        ("youtrack-connect", YouTrackShot::Form, Locale::En),
        (
            "youtrack-connect-error",
            YouTrackShot::FormError,
            Locale::En,
        ),
        ("youtrack-picker", YouTrackShot::Picker, Locale::En),
        ("youtrack-picker-empty", YouTrackShot::Empty, Locale::En),
        ("youtrack-picker-failure", YouTrackShot::Failure, Locale::En),
        ("work-board-youtrack", YouTrackShot::Board, Locale::En),
        ("work-panel-youtrack", YouTrackShot::Panel, Locale::En),
        ("ru-youtrack-connect", YouTrackShot::FormError, Locale::Ru),
        ("ru-youtrack-picker", YouTrackShot::Picker, Locale::Ru),
        ("ru-work-panel-youtrack", YouTrackShot::Panel, Locale::Ru),
    ]
    .into_iter()
    .map(|(name, shot, locale)| Scene {
        fresh: true,
        locale,
        ..scene(name, youtrack_steps(shot))
    })
    .collect()
}

fn youtrack_steps(shot: YouTrackShot) -> Vec<Step> {
    use glint_agent::mcp::oauth::{MemoryStore, Store as _};
    use glint_app::youtrack::{Connection, token_item, use_store};
    use glint_tabs::items::work::BoardItem;
    let settle = || step(|_, _, _| std::thread::sleep(Duration::from_millis(400)));
    let take_two = |root: &Path, cx: &mut App| {
        let server = youtrack_server();
        let address = glint_youtrack::Address::parse(&server.url())?;
        let connection = Connection::to(address, cx);
        let config = glint_tasks::Config::new("tasks", &[]);
        for (entity, stage) in [("2-1", "in-progress"), ("2-3", "inbox")] {
            let taken = glint_app::youtrack::take(&connection, root, &config, entity).ok()?;
            let glint_tasks::issue::Taken::Made(_, folder) = taken else {
                continue;
            };
            glint_tasks::json::update(&folder, |task| {
                task["stage"] = stage.into();
                if entity == "2-1" {
                    // Changed since it was taken. The server's own date stays, for it is asked
                    // as soon as the board shows.
                    task["issue"]["seen"] = 1_790_000_000_000_i64.into();
                }
                Ok(())
            })
            .ok()?;
        }
        Some(())
    };
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        ws.pause_runner();
        let server = youtrack_server();
        let url = if shot == YouTrackShot::Failure {
            "http://127.0.0.1:9".to_owned()
        } else {
            server.url()
        };
        let store = MemoryStore::default();
        if let Some(address) = glint_youtrack::Address::parse(&url) {
            store
                .write(
                    &token_item(&address),
                    glint_youtrack::fake::TOKEN.as_bytes(),
                )
                .ok();
        }
        use_store(Arc::new(store), cx);
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        if take_two(&root, cx).is_none() && shot != YouTrackShot::Failure {
            eprintln!("no task was made of an issue");
        }
        if !matches!(shot, YouTrackShot::Form | YouTrackShot::FormError) {
            glint_base::config::set_user_settings_text(
                &format!(r#"{{ "glint.youtrack.url": "{url}" }}"#),
                cx,
            );
        }
        if shot == YouTrackShot::Panel {
            ws.focus_tool(ToolId::Task, window, cx);
        }
        ws.open_board(window, cx);
        ws.read_work(cx);
    })];
    steps.push(settle());
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| match shot {
        YouTrackShot::Form | YouTrackShot::FormError => {
            ws.run_command("glint.work.connectYouTrack", window, cx);
        }
        YouTrackShot::Picker | YouTrackShot::Empty | YouTrackShot::Failure => {
            ws.run_command("glint.work.takeFromYouTrack", window, cx);
        }
        YouTrackShot::Board | YouTrackShot::Panel => {
            let number = ws
                .work_snapshot()
                .tasks
                .iter()
                .find(|task| task.issue().is_some_and(|issue| issue.id == "ADM-412"))
                .map(|task| task.number());
            for item in ws.items_of::<BoardItem>(cx) {
                let board = item.read(cx).board().clone();
                board.update(cx, |board, cx| {
                    if let Some(number) = number {
                        board.select(number, cx);
                    }
                });
            }
        }
    }));
    steps.push(settle());
    if shot == YouTrackShot::FormError {
        // The command opens the form after its own step.
        steps.push(step(|ws, window, cx| match ws.youtrack_form().cloned() {
            Some(form) => form.update(cx, |form, cx| {
                form.fill(&youtrack_server().url(), "perm-refused", window, cx);
                form.connect(cx);
            }),
            None => eprintln!("the Connect form is not open"),
        }));
        steps.push(settle());
        steps.push(settle());
    }
    if shot == YouTrackShot::Empty {
        steps.push(step(|ws, window, cx| {
            if let Some(picker) = ws.youtrack_picker().cloned() {
                picker.update(cx, |picker, cx| picker.set_query("warehouse", window, cx));
            }
        }));
        steps.push(settle());
        steps.push(settle());
    }
    steps.push(step(|_, _, _| {}));
    steps
}
