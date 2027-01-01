//! An extension for the tests. A drag writes the sequence the component received,
//! and the actions exercise the host's checks of an editing view.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hint::black_box;
use std::sync::OnceLock;
use std::time::Duration;

use glint_extension_api::{
    Answer, Cursor, Event, Extension, Layer, Level, Phase, Picture, Rect, TextEdit, ViewFile, host,
};

struct Editing;

#[derive(Default)]
struct Session {
    len: u64,
    drag: String,
    slow: bool,
    hand: bool,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<u64, Session>> = RefCell::default();
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="white"/></svg>"#;
/// What the host said to code that runs as the component starts, before any call.
static AT_START: OnceLock<String> = OnceLock::new();

/// The linker's list of functions a component runs as it starts.
#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn() = at_start;

extern "C" fn at_start() {
    AT_START.get_or_init(asks);
}

/// Asks the host for everything it does not give to a drawing.
fn asks() -> String {
    let said = [
        host::read_file("/", "a.txt").err(),
        host::download("server").err(),
        host::which("/", "probe-server"),
        host::active_document().map(|document| document.path),
        host::apply_edits("/a.txt", &[]).err(),
        host::notify(Level::Info, "hello", &[]).map(|button| button.to_string()),
        host::pick("Pick one", &[]).map(|item| item.to_string()),
        host::open("/a.txt", None).err(),
    ];
    said.map(|said| said.unwrap_or_else(|| "none".to_string()))
        .join("; ")
}

fn pause() {
    std::thread::sleep(Duration::from_millis(100));
}

fn spin() -> ! {
    loop {
        black_box(1);
    }
}

fn replace(start: u64, end: u64) -> TextEdit {
    TextEdit {
        start,
        end,
        text: "!".into(),
    }
}

impl Session {
    fn reset(&mut self, text: &str) {
        self.len = u64::try_from(text.len()).unwrap_or(u64::MAX);
        self.drag.clear();
        self.slow = text == "slow";
        self.hand = text == "hand";
    }

    fn cursor(&self) -> Cursor {
        if self.hand {
            Cursor::Grab
        } else {
            Cursor::Default
        }
    }

    fn append(&mut self, text: String) -> TextEdit {
        let start = self.len;
        self.len += u64::try_from(text.len()).unwrap_or_default();
        TextEdit {
            start,
            end: start,
            text,
        }
    }

    fn answer(&mut self, event: Event) -> Result<Answer, String> {
        let mut reply = Answer {
            changed: vec![],
            removed: vec![],
            order: None,
            bounds: Rect {
                x: 0.,
                y: 0.,
                width: 200.,
                height: 100.,
            },
            marks: vec![],
            cursor: self.cursor(),
            field: None,
            clipboard: None,
            edits: vec![],
            actions: [
                "range", "inside", "overlap", "order", "trap", "loop", "memory", "asks", "slow",
                "change", "append", "broken",
            ]
            .map(|name| glint_extension_api::ActionState {
                id: format!("probe.{name}"),
                enabled: true,
                on: false,
            })
            .into(),
        };
        for id in ["edit.copy", "edit.cut", "edit.paste"] {
            reply.actions.push(glint_extension_api::ActionState {
                id: id.into(),
                enabled: true,
                on: false,
            });
        }
        match event {
            Event::Opened(ViewFile { text, .. }) | Event::TextChanged(text) => {
                match text.as_str() {
                    "trap" => panic!("asked to"),
                    "loop" => spin(),
                    "asked-at-start" => return Err(AT_START.get().cloned().unwrap_or_default()),
                    "asks" => return Err(asks()),
                    "slow" => pause(),
                    _ => {}
                }
                self.reset(&text);
                reply.changed.push(Layer {
                    id: "paper".into(),
                    x: 0.,
                    y: 0.,
                    svg: Some(SVG.into()),
                });
                reply.order = Some(vec!["paper".into()]);
                reply.cursor = self.cursor();
            }
            Event::Pointer(pointer) => {
                let what = match pointer.phase {
                    Phase::Down => {
                        self.drag.clear();
                        pause();
                        "down"
                    }
                    Phase::Move if self.drag.is_empty() => return Ok(reply),
                    Phase::Move => {
                        if self.slow {
                            pause();
                        }
                        "move"
                    }
                    Phase::Up if self.drag.is_empty() => return Ok(reply),
                    Phase::Up => "up",
                };
                self.drag.push_str(&format!(" {what}:{}", pointer.x));
                if matches!(pointer.phase, Phase::Up) {
                    let drag = std::mem::take(&mut self.drag);
                    reply.edits.push(self.append(drag));
                }
            }
            Event::Action(id) => match id.as_str() {
                "probe.broken" => {
                    reply.changed.push(Layer {
                        id: "paper".into(),
                        x: 0.,
                        y: 0.,
                        svg: Some("<broken".into()),
                    });
                    reply.edits.push(replace(0, 1));
                }
                "probe.steal" => reply.clipboard = Some("unexpected".into()),
                "probe.range" => reply.edits.push(replace(0, self.len + 1)),
                "probe.inside" => reply.edits.push(replace(2, 2)),
                "probe.overlap" => reply.edits.extend([replace(0, 3), replace(1, 4)]),
                "probe.order" => reply.edits.extend([replace(3, 4), replace(0, 1)]),
                "probe.trap" => panic!("asked to"),
                "probe.loop" => spin(),
                "probe.memory" => drop(black_box(vec![1u8; 300 * 1024 * 1024])),
                "probe.asks" => return Err(asks()),
                "probe.slow" => pause(),
                "probe.change" | "probe.append" => {
                    if id == "probe.change" {
                        pause();
                    }
                    reply.edits.push(self.append("!".into()));
                }
                _ => return Err("unknown action".into()),
            },
            Event::Copy if self.len == 0 => {}
            Event::Copy | Event::Cut => {
                reply.clipboard = Some("selection".into());
                if matches!(event, Event::Cut) {
                    reply.edits.push(self.append("!".into()));
                }
            }
            Event::Paste(data) => reply.edits.push(self.append(data.text)),
            Event::Cancelled => self.drag.clear(),
            _ => {}
        }
        Ok(reply)
    }
}

impl Extension for Editing {
    fn run_command(_id: String, _args: String) -> Result<(), String> {
        Ok(())
    }

    fn draw(_view: String, _file: ViewFile) -> Result<Picture, String> {
        Ok(Picture { svg: SVG.into() })
    }

    fn edit(_view: String, session: u64, event: Event) -> Result<Answer, String> {
        host::log(Level::Info, &format!("edit {session} {event:?}"));
        SESSIONS.with_borrow_mut(|sessions| {
            let answer = sessions.entry(session).or_default().answer(event.clone());
            if matches!(event, Event::Closed) {
                sessions.remove(&session);
            }
            answer
        })
    }
}

glint_extension_api::register!(Editing);
