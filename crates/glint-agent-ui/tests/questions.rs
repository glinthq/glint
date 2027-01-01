//! The agent's questions come one at a time: what a click, a key and the buttons under a question
//! do, and what the agent hears in the end.
//!
//! The agent is the stand-in of `glint_agent::fake` (a shell script, so these run on macOS and
//! Linux).

#![cfg(unix)]

use crate::common;

use std::time::{Duration, Instant};

use common::{open, press, settle, type_text, with_window};
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::AgentView;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::TempDir;
use gpui_kit::{AnyWindowHandle, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    dir: TempDir,
}

/// Three questions: the second takes several answers.
fn questions() -> Value {
    let option = |label: &str, about: &str| json!({"label": label, "description": about});
    json!([
        {"question": "Where should the caret stop gliding?", "header": "Caret", "multiSelect": false,
            "options": [option("In long lines", "It glides everywhere else."), option("Everywhere", "")]},
        {"question": "Which themes need it?", "header": "Themes", "multiSelect": true,
            "options": [option("Dark", ""), option("Light", ""), option("Imported", "")]},
        {"question": "Add a setting?", "header": "Setting", "multiSelect": false,
            "options": [option("Yes", ""), option("No", "")]}
    ])
}

/// A chat whose agent asked `questions` and waits.
fn asked(cx: &mut TestAppContext, questions: &Value) -> Chat {
    asked_after(cx, None, questions)
}

/// The same, after the agent wrote `words`.
fn asked_after(cx: &mut TestAppContext, words: Option<&str>, questions: &Value) -> Chat {
    cx.executor().allow_parking();
    let dir = TempDir::new("questions").expect("a folder");
    let request = json!({"type": "control_request", "request_id": "ask-1", "request": {
        "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "tool_use_id": "q1",
        "input": {"questions": questions}}});
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("questions"),
        Step::Read,
    ];
    steps.extend(words.map(|text| {
        let content = json!([{"type": "text", "text": text}]);
        let said = json!({"type": "assistant", "message": {"id": "m1", "content": content}});
        Step::Say(said.to_string())
    }));
    steps.extend([
        Step::Say(request.to_string()),
        Step::ReadFor("ask-1".into()),
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        ),
    ]);
    let program = fake::write(&dir.path().join("bin"), &steps).expect("the stand-in");
    let (root, program) = (dir.path().to_path_buf(), program.display().to_string());
    let (window, view) = open(cx, move |window, cx| {
        AgentView::new(Some(root), &program, window, cx)
    });
    let chat = Chat { window, view, dir };
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.focus_prompt(window, cx);
        view.send("Make the caret respect Reduce Motion", cx);
    });
    chat.until(cx, |view| {
        !view.session().thread().pending_permissions().is_empty()
    });
    chat
}

impl Chat {
    fn until(&self, cx: &mut TestAppContext, done: impl Fn(&AgentView) -> bool) {
        let started = Instant::now();
        while !cx.update(|cx| {
            self.view.update(cx, |view, cx| {
                view.pump(cx);
                done(view)
            })
        }) {
            assert!(started.elapsed() < HANG_GUARD, "the agent says nothing");
            std::thread::sleep(Duration::from_millis(1));
        }
        settle(cx, self.window);
    }

    /// Whether the piece of the card `name` is there: `0` a question, `0-1` its second answer,
    /// `next` a button.
    fn has(&self, cx: &mut TestAppContext, name: &str) -> bool {
        let name = format!("agent-question-{name}");
        VisualTestContext::from_window(self.window, cx)
            .debug_bounds(name.leak())
            .is_some()
    }

    fn click(&self, cx: &mut TestAppContext, name: &str) {
        let selector = format!("agent-question-{name}");
        let mut window = VisualTestContext::from_window(self.window, cx);
        let bounds = window.debug_bounds(selector.leak());
        let bounds = bounds.unwrap_or_else(|| panic!("{name} is drawn"));
        window.simulate_click(bounds.center(), Modifiers::none());
        settle(cx, self.window);
    }

    /// The question in sight, by its place.
    fn in_sight(&self, cx: &mut TestAppContext) -> Vec<usize> {
        (0..3).filter(|at| self.has(cx, &at.to_string())).collect()
    }

    fn draft(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| self.view.read(cx).draft(cx))
    }

    /// Whether the card is gone: the agent has its answer.
    fn is_answered(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            let view = self.view.read(cx);
            view.session().thread().pending_permissions().is_empty()
        })
    }

    /// What the agent read as its answer.
    fn answer(&self, cx: &mut TestAppContext) -> Value {
        assert!(self.is_answered(cx), "the card is gone");
        self.until(cx, |view| !view.session().thread().is_running());
        let lines = fake::received(&self.dir.path().join("bin"));
        let answer = lines.iter().find(|line| line.contains("ask-1"));
        let answer: Value = serde_json::from_str(answer.expect("an answer")).expect("JSON");
        answer["response"]["response"].clone()
    }
}

#[gpui_kit::test]
fn they_come_one_at_a_time(cx: &mut TestAppContext) {
    let chat = asked(cx, &questions());
    assert_eq!(chat.in_sight(cx), [0]);
    assert!(!chat.has(cx, "previous") && !chat.has(cx, "submit"));

    // Next waits for an answer, and a click on an answer does not go on, however long one waits.
    chat.click(cx, "next");
    assert_eq!(chat.in_sight(cx), [0], "nothing is picked yet");
    chat.click(cx, "0-1");
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, chat.window);
    assert_eq!(chat.in_sight(cx), [0], "a click picks and does no more");
    chat.click(cx, "next");
    assert_eq!(chat.in_sight(cx), [1]);

    // Back at the first, its answer is still there: Next goes on at once.
    chat.click(cx, "previous");
    assert_eq!(chat.in_sight(cx), [0]);
    chat.click(cx, "next");
    assert_eq!(chat.in_sight(cx), [1]);

    // ↵ on a picked answer goes on too.
    chat.click(cx, "1-0");
    press(cx, chat.window, "enter");
    settle(cx, chat.window);
    assert_eq!(chat.in_sight(cx), [2]);

    // The last has Submit in place of Next, and it waits as well.
    assert!(!chat.has(cx, "next"));
    chat.click(cx, "submit");
    assert!(!chat.is_answered(cx), "the last question has no answer");
    chat.click(cx, "2-0");
    chat.click(cx, "submit");
    assert!(chat.is_answered(cx));
    // The keyboard was in the card, and is back in the message field.
    type_text(cx, chat.window, "and then");
    assert_eq!(chat.draft(cx), "and then");
}

#[gpui_kit::test]
fn the_agent_gets_the_answers(cx: &mut TestAppContext) {
    // Every question answered: one answer, several, and one that was changed.
    let chat = asked(cx, &questions());
    chat.click(cx, "0-0");
    chat.click(cx, "0-1");
    chat.click(cx, "next");
    for answer in ["1-0", "1-1", "1-2", "1-1"] {
        chat.click(cx, answer);
    }
    chat.click(cx, "next");
    chat.click(cx, "2-1");
    chat.click(cx, "submit");
    let answer = chat.answer(cx);
    assert_eq!(answer["behavior"], "allow");
    assert_eq!(
        answer["updatedInput"],
        json!({"questions": questions(), "answers": {
            "Where should the caret stop gliding?": "Everywhere",
            "Which themes need it?": "Dark, Imported",
            "Add a setting?": "No",
        }})
    );

    // A skipped one says so, also when it had an answer; Skip on the last sends the rest.
    let chat = asked(cx, &questions());
    chat.click(cx, "0-0");
    chat.click(cx, "skip");
    chat.click(cx, "1-1");
    chat.click(cx, "next");
    chat.click(cx, "skip");
    let answer = chat.answer(cx);
    assert_eq!(answer["behavior"], "allow");
    assert_eq!(
        answer["updatedInput"]["answers"],
        json!({
            "Where should the caret stop gliding?": "The user skipped this question.",
            "Which themes need it?": "Light",
            "Add a setting?": "The user skipped this question.",
        })
    );

    // All of them skipped.
    let chat = asked(cx, &questions());
    for _ in 0..3 {
        chat.click(cx, "skip");
    }
    let answer = chat.answer(cx);
    assert_eq!(answer["behavior"], "deny");
    assert_eq!(answer["message"], "The user skipped the question.");

    // One that offers nothing to pick can still be skipped.
    let chat = asked(cx, &json!([{"question": "Ready?", "options": []}]));
    chat.click(cx, "skip");
    assert_eq!(chat.answer(cx)["behavior"], "deny");
}

/// Reserving the question hides its controls. The agent is still waiting
/// until the writer has reported whether the reply reached its input.
#[gpui_kit::test]
fn a_reserved_panel_answer_still_counts_as_waiting(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::{Activity, panel::Answer};
    let chat = asked(cx, &questions());
    cx.update(|cx| {
        chat.view.update(cx, |view, cx| {
            let question = view.panel_questions().remove(0);
            let choices = [Answer::Choice(vec![0]), Answer::Skip, Answer::Skip];
            assert!(view.answer_panel(&question, &choices, cx));
            assert!(view.panel_questions().is_empty());
            assert_eq!(view.activity(), Activity::Waiting);
        })
    });
    let response = chat.answer(cx);
    assert_eq!(response["behavior"], "allow");
    assert_ne!(
        cx.update(|cx| chat.view.read(cx).activity()),
        Activity::Waiting
    );
}

/// The panel and the regular chat compete for one live question. Only the
/// first valid answer can reach the agent.
#[gpui_kit::test]
fn panel_answers_only_a_live_question_once(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::panel::Answer::{Choice, Text};
    let chat = asked(cx, &questions());
    let question = cx.update(|cx| chat.view.read(cx).panel_questions().remove(0));
    assert_eq!(question.items.len(), 3);
    let answer = |cx: &mut TestAppContext, choices: &[glint_agent_ui::agent::panel::Answer]| {
        cx.update(|cx| {
            chat.view
                .update(cx, |view, cx| view.answer_panel(&question, choices, cx))
        })
    };
    assert!(!answer(cx, &[Choice(vec![0])]));
    assert!(!answer(
        cx,
        &[Choice(vec![9]), Choice(vec![1]), Choice(vec![0])]
    ));
    assert!(!answer(
        cx,
        &[Choice(vec![0, 1]), Choice(vec![1]), Choice(vec![0])]
    ));
    let all = [
        Choice(vec![1]),
        Choice(vec![0, 1]),
        Text("Only on this computer".into()),
    ];
    assert!(answer(cx, &all));
    assert!(!answer(cx, &all));
    let reply = chat.answer(cx);
    let given = &reply["updatedInput"]["answers"];
    assert_eq!(given["Where should the caret stop gliding?"], "Everywhere");
    assert_eq!(given["Which themes need it?"], "Dark, Light");
    assert_eq!(given["Add a setting?"], "Only on this computer");
}

#[gpui_kit::test]
fn panel_honours_skip(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::panel::Answer;
    let chat = asked(cx, &questions());
    let q = cx.update(|cx| chat.view.read(cx).panel_questions().remove(0));
    assert!(cx.update(|cx| chat.view.update(cx, |v, cx| v.answer_panel(
        &q,
        &[Answer::Skip, Answer::Skip, Answer::Skip],
        cx
    ))));
    assert_eq!(chat.answer(cx)["behavior"], "deny");
}

/// Claude writes its advice into the label. A panel shows it as a star, and the agent gets back
/// the label it knows.
#[gpui_kit::test]
fn a_label_that_ends_in_recommended_is_starred_and_sent_whole(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::panel::Answer;
    let options = |labels: &[&str]| -> Vec<Value> {
        labels.iter().map(|label| json!({"label": label})).collect()
    };
    let mut marked = options(&["One (Recommended)", "Two"]);
    marked[1]["recommended"] = json!(true);
    let chat = asked(
        cx,
        &json!([
            {"question": "Which name?", "options": options(&["Short", "Long (Recommended)"])},
            {"question": "Which mark?", "options": marked},
            {"question": "Which word?", "options": options(&["(Recommended)", "Recommended"])}
        ]),
    );
    let question = cx.update(|cx| chat.view.read(cx).panel_questions().remove(0));
    let recommended: Vec<_> = question.items.iter().map(|q| q.recommended).collect();
    assert_eq!(recommended, [Some(1), Some(1), None]);
    let shown = |at: usize| [0, 1].map(|choice| question.items[at].shown(choice));
    assert_eq!(shown(0), ["Short", "Long"]);
    // The agent's own mark comes first, and the other label keeps its words.
    assert_eq!(shown(1), ["One (Recommended)", "Two"]);
    assert_eq!(shown(2), ["(Recommended)", "Recommended"]);
    let answer = Answer::Choice(vec![1]);
    assert_eq!(question.items[0].said(&answer).as_deref(), Some("Long"));
    let answers = [answer, Answer::Skip, Answer::Skip];
    assert_eq!(question.said(&answers), "Long");
    assert!(cx.update(|cx| {
        chat.view
            .update(cx, |v, cx| v.answer_panel(&question, &answers, cx))
    }));
    let given = chat.answer(cx);
    assert_eq!(
        given["updatedInput"]["answers"]["Which name?"],
        "Long (Recommended)"
    );
}

#[gpui_kit::test]
fn a_panel_shows_what_the_agent_wrote_before_it_asked(cx: &mut TestAppContext) {
    let words = |chat: &Chat, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let view = chat.view.read(cx);
            view.words_before(&view.panel_questions()[0])
        })
    };
    let chat = asked_after(cx, Some("The caret **glides** in `edit.rs`."), &questions());
    assert_eq!(
        words(&chat, cx).as_deref(),
        Some("The caret glides in edit.rs.")
    );
    // The person's own message is not the agent's, and what is above it is about something else.
    let chat = asked(cx, &questions());
    assert_eq!(words(&chat, cx), None);
}

#[gpui_kit::test]
fn stopping_a_turn_refuses_an_already_offered_panel_answer(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::panel::Answer;
    let chat = asked(cx, &questions());
    cx.update(|cx| {
        chat.view.update(cx, |v, cx| {
            let q = v.panel_questions().remove(0);
            v.stop(cx);
            assert!(!v.answer_panel(
                &q,
                &[Answer::Choice(vec![0]), Answer::Skip, Answer::Skip],
                cx
            ));
        })
    });
}

#[gpui_kit::test]
fn a_number_in_the_field_is_text(cx: &mut TestAppContext) {
    let chat = asked(cx, &questions());
    // The card came while the person was in the message field, and left them there.
    type_text(cx, chat.window, "2");
    settle(cx, chat.window);
    assert_eq!(chat.draft(cx), "2");
    chat.click(cx, "next");
    assert_eq!(chat.in_sight(cx), [0], "nothing is picked");

    // Once the card has the keyboard, a number picks its answer.
    chat.click(cx, "0-0");
    press(cx, chat.window, "2");
    press(cx, chat.window, "enter");
    settle(cx, chat.window);
    assert_eq!(chat.in_sight(cx), [1]);
    assert_eq!(chat.draft(cx), "2", "and is no text");
    press(cx, chat.window, "1");
    press(cx, chat.window, "3");
    press(cx, chat.window, "enter");
    settle(cx, chat.window);
    chat.click(cx, "2-0");
    chat.click(cx, "submit");
    assert_eq!(
        chat.answer(cx)["updatedInput"]["answers"],
        json!({
            "Where should the caret stop gliding?": "Everywhere",
            "Which themes need it?": "Dark, Imported",
            "Add a setting?": "Yes",
        })
    );
}
