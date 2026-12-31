//! The agent's questions (`AskUserQuestion`), one at a time in a card over the message field.
//!
//! What is picked and which question is in sight is the kit's `QuestionnaireState`, one for each
//! request. The agent hears of it once: when the last question is answered or skipped.

use glint_agent::{Decision, PendingPermission};
use glint_kit::button::Button;
use glint_kit::questionnaire::{
    Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
    QuestionnaireChoiceDescription, QuestionnaireChoices, QuestionnaireEvent, QuestionnaireItem,
    QuestionnaireItemDefinition, QuestionnaireProgress, QuestionnaireShortcutMode,
    QuestionnaireState, QuestionnaireTitle, questionnaire_next, questionnaire_previous,
    questionnaire_skip, questionnaire_submit,
};
use glint_l10n::tr;
use glint_ui::Card;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div,
};
use serde_json::{Value, json};

use super::{AgentView, question_answers};

/// What the agent reads as the answer to a question that was skipped while another was answered.
pub(super) const SKIPPED: &str = "The user skipped this question.";

/// A request with questions that waits for the person.
pub(super) struct Asked {
    ticket: u64,
    /// The questions as the agent wrote them.
    questions: Vec<Value>,
    /// What is picked. `None` when the kit cannot ask them (a question without answers): then the
    /// card shows their words, and Skip.
    state: Option<Entity<QuestionnaireState>>,
    _subscriptions: Vec<Subscription>,
}

impl AgentView {
    /// Forgets the questions that nobody waits for any more, and gives the keyboard back to the
    /// message field when it was in one of their cards.
    pub(super) fn forget_answered(
        &mut self,
        waiting: &[PendingPermission],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut had_keyboard = false;
        self.asked.retain(|id, asked| {
            let waits = waiting
                .iter()
                .any(|request| request.request_id == *id && request.ticket() == asked.ticket);
            had_keyboard |= !waits
                && asked.state.as_ref().is_some_and(|state| {
                    let focus = state.read(cx).focus_handle();
                    focus.contains_focused(window, cx)
                });
            waits
        });
        if had_keyboard {
            cx.defer_in(window, |this, window, cx| this.focus_prompt(window, cx));
        }
    }

    /// The card of a request's questions: the one in sight, its answers, and the ways on.
    pub(super) fn render_question(
        &mut self,
        card: Card,
        pending: &PendingPermission,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let id = &pending.request_id;
        if self
            .asked
            .get(id)
            .is_none_or(|a| a.ticket != pending.ticket())
        {
            let asked = ask(id, pending.ticket(), &pending.request.input, cx);
            self.asked.insert(id.clone(), asked);
        }
        let Some(asked) = self.asked.get(id) else {
            return card.into_any_element();
        };
        let Some(state) = &asked.state else {
            let words = asked.questions.iter().map(|question| {
                div().child(SharedString::from(text(question, "question").to_owned()))
            });
            let id = id.clone();
            let ticket = pending.ticket();
            return card
                .children(words)
                .child(
                    div().flex().child(
                        Button::new("questionnaire-skip")
                            .debug_selector(|| "agent-question-skip".into())
                            .outline()
                            .label(tr!(locale, "Skip"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.session.accepts_question(&id, ticket) {
                                    this.decide(&id, skipped(), cx);
                                }
                            })),
                    ),
                )
                .into_any_element();
        };
        let progress = state.read(cx).progress();
        let (at, of) = (progress.current(), progress.total());
        let items = asked.questions.iter().enumerate().map(|(index, question)| {
            let name = SharedString::from(index.to_string());
            let answers = options(question).iter().enumerate().map(|(at, option)| {
                let about = text(option, "description");
                QuestionnaireChoice::new(state, name.clone(), at.to_string())
                    .debug_selector(move || format!("agent-question-{index}-{at}"))
                    .child(SharedString::from(text(option, "label").to_owned()))
                    .when(!about.is_empty(), |choice| {
                        choice.description(
                            QuestionnaireChoiceDescription::new()
                                .child(SharedString::from(about.to_owned())),
                        )
                    })
            });
            QuestionnaireItem::new(state, name.clone())
                .debug_selector(move || format!("agent-question-{index}"))
                .title(
                    QuestionnaireTitle::new()
                        .child(SharedString::from(text(question, "question").to_owned())),
                )
                .child(QuestionnaireChoices::new().children(answers))
        });
        let named = |button: Button, name: &'static str, label: &'static str| {
            button
                .debug_selector(move || format!("agent-question-{name}"))
                .label(label)
        };
        let actions = QuestionnaireActions::new(state)
            .previous(named(
                questionnaire_previous(state),
                "previous",
                tr!(locale, "Previous"),
            ))
            .skip(named(
                questionnaire_skip(state),
                "skip",
                tr!(locale, "Skip"),
            ))
            .next(named(
                questionnaire_next(state),
                "next",
                tr!(locale, "Next"),
            ))
            .submit(named(
                questionnaire_submit(state),
                "submit",
                tr!(locale, "Submit"),
            ));
        card.child(
            Questionnaire::new(state)
                .when(of > 1, |card| {
                    card.child(QuestionnaireProgress::new().child(tr!(
                        locale,
                        "Question {at} of {of}",
                        at = at,
                        of = of
                    )))
                })
                .children(items)
                .child(actions),
        )
        .into_any_element()
    }

    /// The questions of the request `id` are answered or skipped: `picked` has the answers to each,
    /// none for one that was skipped.
    fn answer_questions(&mut self, id: &str, picked: &[Vec<usize>], cx: &mut Context<Self>) {
        let Some(asked) = self.asked.get(id) else {
            return;
        };
        let decision = if picked.iter().all(Vec::is_empty) {
            skipped()
        } else {
            let answers = question_answers(&asked.questions, picked);
            Decision::Allow {
                input: json!({"questions": asked.questions, "answers": answers}),
                permissions: Vec::new(),
            }
        };
        self.decide(id, decision, cx);
    }
}

/// What the agent hears when every question was skipped.
pub(super) fn skipped() -> Decision {
    Decision::Deny {
        message: "The user skipped the question.".into(),
        interrupt: false,
    }
}

/// The words `key` of a question or an answer.
fn text<'a>(of: &'a Value, key: &str) -> &'a str {
    of.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The answers a question offers.
fn options(question: &Value) -> &[Value] {
    question
        .get("options")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Makes the questions of the request `id`, whose tool was given `input`.
fn ask(id: &str, ticket: u64, input: &Value, cx: &mut Context<AgentView>) -> Asked {
    let questions = input
        .get("questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let state = state_of(&questions, cx);
    let subscriptions = state.iter().flat_map(|state| {
        let id = id.to_owned();
        [
            cx.observe(state, |_, _, cx| cx.notify()),
            cx.subscribe(state, move |this, _, event: &QuestionnaireEvent, cx| {
                let QuestionnaireEvent::Submit(submission) = event else {
                    return;
                };
                let picked: Vec<Vec<usize>> = submission
                    .items()
                    .iter()
                    .map(|item| {
                        let choices = item.answer().choices().iter();
                        choices.filter_map(|choice| choice.parse().ok()).collect()
                    })
                    .collect();
                if this.asked.get(&id).is_some_and(|a| a.ticket == ticket)
                    && this.session.accepts_question(&id, ticket)
                {
                    this.answer_questions(&id, &picked, cx);
                }
            }),
        ]
    });
    let subscriptions = subscriptions.collect();
    Asked {
        ticket,
        questions,
        state,
        _subscriptions: subscriptions,
    }
}

/// The kit's state of `questions`: a question and an answer go by their place. `None` when it does
/// not take them.
fn state_of(questions: &[Value], cx: &mut App) -> Option<Entity<QuestionnaireState>> {
    if questions.is_empty() || questions.iter().any(|it| options(it).is_empty()) {
        return None;
    }
    let items = questions.iter().enumerate().map(|(index, question)| {
        let several = question.get("multiSelect").and_then(Value::as_bool) == Some(true);
        let choices = options(question).iter().enumerate().map(|(at, option)| {
            let label = text(option, "label").to_owned();
            let about = text(option, "description");
            let choice = QuestionnaireChoiceDefinition::new(at.to_string(), label);
            if about.is_empty() {
                choice
            } else {
                choice.with_description(about.to_owned())
            }
        });
        QuestionnaireItemDefinition::new(index.to_string(), text(question, "question").to_owned())
            .with_required(false)
            .with_multiple(several)
            .with_choices(choices)
    });
    let items: Vec<_> = items.collect();
    Some(cx.new(|cx| {
        // It refuses only two questions, or two answers to one, of the same name.
        QuestionnaireState::new(items, cx)
            .expect("each goes by its place")
            .with_shortcuts(QuestionnaireShortcutMode::Numbers)
    }))
}
