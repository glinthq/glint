//! Random edits, undo and redo with several selections, against a plain model (a `String` and a
//! list of ranges). After every step the editor's text and selections are the model's.
//!
//! Replay a failure with the seed it prints:
//! `SEED=<seed> cargo test -p glint-text random_edits_undo_and_redo`.

use glint_platform::seeds::{self, Rng};
use glint_text::{Buffer, EditConfig, Editor, Selection};

/// The model: the text, the selections as sorted, merged ranges, and the undo and redo
/// stacks as whole states (one step per edit: the test seals every edit's group).
#[derive(Clone, Debug, PartialEq)]
struct State {
    text: String,
    selections: Vec<(usize, usize)>,
}

struct Model {
    now: State,
    undo: Vec<(State, State)>,
    redo: Vec<(State, State)>,
}

/// Adds a selection, or a caret when both ends are one: the newest, as after an ⌥-click.
fn add_selection(editor: &mut Editor, anchor: usize, head: usize) {
    let mut set = editor.selections().clone();
    set.push(Selection::new(anchor, head));
    editor.set_selections(set);
}

/// Sorts selections and merges those that overlap, or touch when one is a caret: the
/// rule the editor states for its selection set.
fn normalize(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        if let Some(last) = out.last_mut() {
            let either_empty = last.0 == last.1 || start == end;
            let touches = if either_empty {
                start <= last.1
            } else {
                start < last.1
            };
            if touches {
                last.1 = last.1.max(end);
                continue;
            }
        }
        out.push((start, end));
    }
    out
}

impl Model {
    /// A command's result. `edited`: the command changed text somewhere, so it is one
    /// undo step, also when the text reads the same after it (a selection typed over
    /// with its own text, which Undo selects again).
    fn edit(&mut self, next: State, edited: bool) {
        if !edited {
            self.now.selections = next.selections;
            return;
        }
        let before = std::mem::replace(&mut self.now, next);
        self.undo.push((before, self.now.clone()));
        self.redo.clear();
    }

    /// Every selection replaced by `text`, carets after it.
    fn insert(&mut self, text: &str) {
        let mut out = String::new();
        let mut carets = Vec::new();
        let mut at = 0;
        for &(start, end) in &self.now.selections {
            out.push_str(&self.now.text[at..start]);
            out.push_str(text);
            carets.push((out.len(), out.len()));
            at = end;
        }
        out.push_str(&self.now.text[at..]);
        self.edit(
            State {
                text: out,
                selections: normalize(carets),
            },
            true,
        );
    }

    /// Deletes each selection, or the character before (`backward`) or after each caret.
    fn delete(&mut self, backward: bool) {
        let len = self.now.text.len();
        let ranges: Vec<(usize, usize)> = self
            .now
            .selections
            .iter()
            .map(|&(start, end)| match (start == end, backward) {
                (false, _) => (start, end),
                (true, true) => (start.saturating_sub(1), start),
                (true, false) => (start, (start + 1).min(len)),
            })
            .collect();
        let gone = |i: usize| ranges.iter().any(|&(s, e)| s <= i && i < e);
        let kept_before = |offset: usize| (0..offset).filter(|&i| !gone(i)).count();
        let text: String = self
            .now
            .text
            .char_indices()
            .filter(|&(i, _)| !gone(i))
            .map(|(_, c)| c)
            .collect();
        let carets = ranges
            .iter()
            .map(|&(start, _)| (kept_before(start), kept_before(start)))
            .collect();
        let edited = ranges.iter().any(|&(start, end)| start < end);
        self.edit(
            State {
                text,
                selections: normalize(carets),
            },
            edited,
        );
    }

    fn undo(&mut self) {
        if let Some((before, after)) = self.undo.pop() {
            self.now = before.clone();
            self.redo.push((before, after));
        }
    }

    fn redo(&mut self) {
        if let Some((before, after)) = self.redo.pop() {
            self.now = after.clone();
            self.undo.push((before, after));
        }
    }
}

fn state_of(editor: &Editor) -> State {
    State {
        text: editor.text(),
        selections: editor
            .selections()
            .iter()
            .map(|s| (s.start(), s.end()))
            .collect(),
    }
}

fn random_text(rng: &mut Rng, min: usize, max: usize) -> String {
    const CHARS: &[char] = &['a', 'b', 'x', ' ', '\n'];
    (0..rng.in_range(min..max + 1))
        .map(|_| *rng.pick(CHARS).unwrap_or(&'a'))
        .collect()
}

#[test]
fn random_edits_undo_and_redo_with_several_selections() {
    seeds::run(
        "glint-text",
        "random_edits_undo_and_redo",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            // Plain editing: no pairs, no indentation rules, no tab stops, so the
            // model's rules are the whole behavior.
            let config = EditConfig {
                auto_closing_brackets: false,
                auto_closing_quotes: false,
                auto_closing_overtype: false,
                auto_closing_delete: false,
                auto_surround: false,
                auto_indent: false,
                use_tab_stops: false,
                ..EditConfig::default()
            };
            let initial = random_text(rng, 0, 20);
            let mut editor = Editor::new(Buffer::from_str(&initial), config);
            editor.set_cursor(0);
            let mut model = Model {
                now: State {
                    text: initial,
                    selections: vec![(0, 0)],
                },
                undo: Vec::new(),
                redo: Vec::new(),
            };
            let mut log = Vec::new();
            for step in 0..60 {
                let len = model.now.text.len();
                match rng.weighted(&[3, 3, 2, 1, 5, 3, 2, 2, 1]) {
                    0 => {
                        let at = rng.below(len + 1);
                        log.push(format!("add caret {at}"));
                        add_selection(&mut editor, at, at);
                        let mut sels = model.now.selections.clone();
                        sels.push((at, at));
                        model.now.selections = normalize(sels);
                    }
                    1 => {
                        let (a, b) = (rng.below(len + 1), rng.below(len + 1));
                        log.push(format!("add selection {a}..{b}"));
                        add_selection(&mut editor, a, b);
                        let mut sels = model.now.selections.clone();
                        sels.push((a.min(b), a.max(b)));
                        model.now.selections = normalize(sels);
                    }
                    2 => {
                        let at = rng.below(len + 1);
                        log.push(format!("caret {at}"));
                        editor.set_cursor(at);
                        model.now.selections = vec![(at, at)];
                    }
                    3 => {
                        let (a, b) = (rng.below(len + 1), rng.below(len + 1));
                        log.push(format!("select {a}..{b}"));
                        editor.select_range(a, b);
                        model.now.selections = vec![(a.min(b), a.max(b))];
                    }
                    4 => {
                        // Two characters or more: one character is typing, with its own
                        // rules for brackets and quotes.
                        let text = random_text(rng, 2, 5);
                        log.push(format!("insert {text:?}"));
                        editor.insert(&text);
                        model.insert(&text);
                    }
                    5 => {
                        log.push("backspace".into());
                        editor.backspace();
                        model.delete(true);
                    }
                    6 => {
                        log.push("delete".into());
                        editor.delete();
                        model.delete(false);
                    }
                    7 => {
                        log.push("undo".into());
                        editor.undo();
                        model.undo();
                    }
                    _ => {
                        log.push("redo".into());
                        editor.redo();
                        model.redo();
                    }
                }
                // One undo step per edit, as when the person pauses between them.
                editor.buffer_mut().seal_undo_group();
                assert_eq!(
                    state_of(&editor),
                    model.now,
                    "after step {step}; steps: {log:#?}"
                );
            }
        },
    );
}
