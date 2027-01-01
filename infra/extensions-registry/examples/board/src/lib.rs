//! A board is a small JSON array. Each open tab has its own selection and
//! preview. Only a release, a finished rename or Delete changes the document.

use glint_extension_api::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;

struct Board;

thread_local! {
    static TABS: RefCell<HashMap<u64, Tab>> = RefCell::default();
}

#[derive(Default)]
struct Tab {
    source: String,
    boxes: Vec<Value>,
    dark: bool,
    selected: Option<usize>,
    drag: Option<Drag>,
    typing: Option<String>,
}

struct Drag {
    start: Point,
    original: Rect,
    resize: bool,
}

fn rect(item: &Value) -> Rect {
    let number = |key: &str| item[key].as_f64().unwrap_or_default();
    Rect {
        x: number("x"),
        y: number("y"),
        width: number("width"),
        height: number("height"),
    }
}

/// The size of a label's letters and the height of its lines.
const SIZE: f64 = 18.;
const LINE: f64 = SIZE * 1.25;

fn label(item: &Value) -> &str {
    item["text"].as_str().unwrap_or_default()
}

fn ink(dark: bool) -> &'static str {
    if dark { "#e5f9f3" } else { "#123c35" }
}

fn svg(item: &Value, dark: bool, writing: bool) -> String {
    let Rect { width, height, .. } = rect(item);
    let fill = if dark { "#193832" } else { "#def7ef" };
    let text = if writing { "" } else { label(item) };
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let color = ink(dark);
    // The lines stand where the field shows them, together in the middle.
    let top = (height - LINE * text.split('\n').count() as f64) / 2. + 17.;
    let lines: String = text
        .split('\n')
        .enumerate()
        .map(|(i, line)| format!(r#"<tspan x="50%" y="{}">{line}</tspan>"#, top + LINE * i as f64))
        .collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect x="1" y="1" width="{}" height="{}" rx="10" fill="{fill}" stroke="#10b981" stroke-width="2"/><text fill="{color}" font-family="Arial" font-size="{SIZE}" text-anchor="middle">{lines}</text></svg>"##,
        width - 2.,
        height - 2.
    )
}

impl Tab {
    fn load(&mut self, text: String) -> Result<(), String> {
        let items: Vec<Value> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        for item in &items {
            let r = rect(item);
            if !item["text"].is_string()
                || !item["x"].is_number()
                || !item["y"].is_number()
                || r.width < 32.
                || r.height < 32.
            {
                return Err(
                    "Give each box x, y, width and height of at least 32, and text.".into(),
                );
            }
        }
        self.boxes = items;
        self.source = text;
        self.selected = None;
        self.typing = None;
        self.drag = None;
        Ok(())
    }

    fn bounds(&self) -> Rect {
        let mut left = 0f64;
        let mut top = 0f64;
        let mut right = 120f64;
        let mut bottom = 80f64;
        for r in self.boxes.iter().map(rect) {
            left = left.min(r.x - 24.);
            top = top.min(r.y - 24.);
            right = right.max(r.x + r.width + 24.);
            bottom = bottom.max(r.y + r.height + 24.);
        }
        Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }

    fn pointer(&mut self, p: Pointer) -> bool {
        let margin = 6. * p.units_per_pixel;
        let handle = |r: Rect| {
            (p.x - r.x - r.width).abs() <= margin && (p.y - r.y - r.height).abs() <= margin
        };
        if p.phase == Phase::Down && p.button == Button::Left {
            let resize = self.selected.filter(|&i| handle(rect(&self.boxes[i])));
            self.selected = resize.or_else(|| {
                self.boxes.iter().rposition(|item| {
                    let r = rect(item);
                    p.x >= r.x && p.y >= r.y && p.x <= r.x + r.width && p.y <= r.y + r.height
                })
            });
            self.drag = None;
            if let Some(i) = self.selected {
                if p.clicks >= 2 {
                    self.typing = Some(label(&self.boxes[i]).into());
                } else {
                    self.drag = Some(Drag {
                        start: Point { x: p.x, y: p.y },
                        original: rect(&self.boxes[i]),
                        resize: resize.is_some(),
                    });
                }
            }
        } else if let (Some(d), Some(i)) = (&self.drag, self.selected) {
            let (dx, dy) = (p.x - d.start.x, p.y - d.start.y);
            let item = &mut self.boxes[i];
            let r = d.original;
            if d.resize {
                item["width"] = json!((r.width + dx).max(32.));
                item["height"] = json!((r.height + dy).max(32.));
            } else {
                item["x"] = json!(r.x + dx);
                item["y"] = json!(r.y + dy);
            }
            if p.phase == Phase::Up {
                let now = rect(item);
                self.drag = None;
                return (r.x, r.y, r.width, r.height) != (now.x, now.y, now.width, now.height);
            }
        }
        false
    }

    fn event(&mut self, event: Event) -> Result<Answer, String> {
        let before = self.boxes.clone();
        let was_typing = self.selected.filter(|_| self.typing.is_some());
        let mut commit = false;
        let reset = matches!(event, Event::Opened(_));
        let repaint = matches!(event, Event::Opened(_) | Event::Dark(_));
        match event {
            Event::Opened(file) => {
                self.dark = file.dark;
                self.load(file.text)?;
            }
            Event::TextChanged(text) => self.load(text)?,
            Event::Dark(dark) => self.dark = dark,
            Event::Pointer(p) => commit = self.pointer(p),
            Event::Cancelled => {
                let source = self.source.clone();
                self.load(source)?;
            }
            Event::Action(id) => {
                if let Some(i) = self.selected {
                    self.drag = None;
                    match id.as_str() {
                        "board.rename" => self.typing = Some(label(&self.boxes[i]).into()),
                        "board.delete" => {
                            self.boxes.remove(i);
                            self.selected = None;
                            self.typing = None;
                            commit = true;
                        }
                        _ => {}
                    }
                }
            }
            Event::Typed(text) => {
                if let Some(current) = &mut self.typing {
                    *current = text;
                }
            }
            Event::TypingEnded => {
                if let (Some(i), Some(text)) = (self.selected, self.typing.take())
                    && label(&self.boxes[i]) != text
                {
                    self.boxes[i]["text"] = Value::String(text);
                    commit = true;
                }
            }
            Event::Copy | Event::Cut | Event::Paste(_) | Event::Closed => {}
        }
        let mut edits = vec![];
        if commit {
            // The sample format is small enough to replace in one edit.
            let text = serde_json::to_string(&self.boxes).map_err(|e| e.to_string())?;
            let end = u64::try_from(self.source.len()).map_err(|e| e.to_string())?;
            edits.push(TextEdit {
                start: 0,
                end,
                text: text.clone(),
            });
            self.source = text;
        }
        let mut changed = vec![];
        let typing = self.selected.filter(|_| self.typing.is_some());
        for (i, item) in self.boxes.iter().enumerate() {
            let r = rect(item);
            let redraw = repaint
                || (typing == Some(i)) != (was_typing == Some(i))
                || before.get(i).is_none_or(|old| {
                    let previous = rect(old);
                    label(item) != label(old)
                        || (previous.width, previous.height) != (r.width, r.height)
                });
            if redraw || before.get(i) != Some(item) {
                changed.push(Layer {
                    id: i.to_string(),
                    x: r.x,
                    y: r.y,
                    svg: redraw.then(|| svg(item, self.dark, typing == Some(i))),
                });
            }
        }
        let mut marks = vec![];
        let mut field = None;
        if let Some(i) = self.selected {
            let r = rect(&self.boxes[i]);
            if let Some(text) = &self.typing {
                let height = LINE * text.split('\n').count() as f64;
                field = Some(TextField {
                    bounds: Rect {
                        x: r.x + 4.,
                        y: r.y + (r.height - height) / 2.,
                        width: r.width - 8.,
                        height,
                    },
                    font: "Arial".into(),
                    size: SIZE,
                    line_height: LINE / SIZE,
                    wrap: None,
                    text: text.clone(),
                    color: ink(self.dark).into(),
                    align: Align::Center,
                });
            } else {
                marks.push(Mark::Frame(r));
                marks.push(Mark::Handle(Point {
                    x: r.x + r.width,
                    y: r.y + r.height,
                }));
            }
        }
        let n = self.boxes.len();
        let actions = ["board.rename", "board.delete"]
            .map(|id| ActionState {
                id: id.into(),
                enabled: self.selected.is_some() && self.drag.is_none() && field.is_none(),
                on: false,
            })
            .into();
        let cursor = match &self.drag {
            Some(d) if d.resize => Cursor::ResizeNwse,
            Some(_) => Cursor::Move,
            None => Cursor::Default,
        };
        Ok(Answer {
            clipboard: None,
            changed,
            removed: (n..if reset { n } else { before.len() })
                .map(|i| i.to_string())
                .collect(),
            order: (reset || before.len() != n).then(|| (0..n).map(|i| i.to_string()).collect()),
            bounds: self.bounds(),
            marks,
            cursor,
            field,
            edits,
            actions,
        })
    }
}

impl Extension for Board {
    fn draw(_: String, file: ViewFile) -> Result<Picture, String> {
        let mut tab = Tab::default();
        tab.load(file.text)?;
        let r = tab.bounds();
        let contents = tab
            .boxes
            .iter()
            .map(|item| {
                let b = rect(item);
                format!(
                    r#"<g transform="translate({} {})">{}</g>"#,
                    b.x,
                    b.y,
                    svg(item, file.dark, false)
                )
            })
            .collect::<String>();
        Ok(Picture {
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}">{contents}</svg>"#,
                r.width, r.height, r.x, r.y, r.width, r.height
            ),
        })
    }

    fn edit(_: String, session: u64, event: Event) -> Result<Answer, String> {
        TABS.with_borrow_mut(|tabs| {
            if matches!(event, Event::Closed) {
                return tabs.remove(&session).unwrap_or_default().event(event);
            }
            tabs.entry(session).or_default().event(event)
        })
    }
}

glint_extension_api::register!(Board);
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_then_commits_one_drag() {
        let file = ViewFile {
            name: "one.board".into(),
            text: r#"[{"x":10,"y":20,"width":100,"height":60,"text":"Tea"}]"#.into(),
            dark: false,
        };
        let send = |event| Board::edit("board.canvas".into(), 1, event).unwrap();
        assert_eq!(send(Event::Opened(file)).changed.len(), 1);
        let pointer = |phase, x| {
            Event::Pointer(Pointer {
                phase,
                x,
                y: 40.,
                button: Button::Left,
                clicks: 1,
                units_per_pixel: 1.,
                shift: false,
                alt: false,
                control: false,
                command: false,
            })
        };
        send(pointer(Phase::Down, 30.));
        let preview = send(pointer(Phase::Move, 55.));
        assert_eq!(preview.changed[0].x, 35.);
        assert!(preview.changed[0].svg.is_none());
        assert!(preview.edits.is_empty());
        let commit = send(pointer(Phase::Up, 55.));
        assert_eq!(commit.edits.len(), 1);
        assert!(commit.edits[0].text.contains(r#""x":35"#));
        send(Event::Closed);
    }
}
