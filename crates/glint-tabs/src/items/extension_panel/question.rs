//! Questions are supplied by the chat. The guest can offer to show a
//! question, but never gets the form's contents or the ability to submit it.

use super::{Interaction, PanelItem};
use glint_agent_ui::agent::panel::{Answer, Question};
use glint_kit::questionnaire::{
    Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
    QuestionnaireChoiceDescription, QuestionnaireChoices, QuestionnaireEvent, QuestionnaireInput,
    QuestionnaireInputDefinition, QuestionnaireItem, QuestionnaireItemDefinition,
    QuestionnaireProgress, QuestionnaireShortcutMode, QuestionnaireState, QuestionnaireTitle,
    questionnaire_next, questionnaire_previous, questionnaire_skip, questionnaire_submit,
};
use glint_l10n::tr;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, ParentElement, SharedString,
    Subscription, Window, base::input::InputState, prelude::FluentBuilder as _,
};

pub(super) struct Form {
    target: String,
    question: Question,
    undo_ms: u64,
    state: Entity<QuestionnaireState>,
    _subscriptions: [Subscription; 2],
}

impl Form {
    pub(super) fn new(
        target: String,
        question: Question,
        undo_ms: u64,
        window: &mut Window,
        cx: &mut Context<PanelItem>,
    ) -> Option<Self> {
        let items = question
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut definition =
                    QuestionnaireItemDefinition::new(index.to_string(), item.text.clone())
                        .with_multiple(item.multiple)
                        .with_choices(item.choices.iter().enumerate().map(|(i, label)| {
                            QuestionnaireChoiceDefinition::new(i.to_string(), label.clone())
                        }));
                if question.accepts_text {
                    let label = tr!(glint_ui::locale(cx), "Your answer");
                    let state = cx.new(|cx| InputState::new(window, cx).placeholder(label));
                    definition =
                        definition.with_input(QuestionnaireInputDefinition::new(state, label));
                }
                definition
            })
            .collect::<Vec<_>>();
        let state = cx.new(|cx| {
            QuestionnaireState::new(items, cx)
                .expect("item and choice ids are unique array indices")
                .with_shortcuts(QuestionnaireShortcutMode::Numbers)
        });
        let view = window.window_handle();
        let subscriptions = [
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(
                &state,
                move |this, source, event: &QuestionnaireEvent, cx| {
                    let QuestionnaireEvent::Submit(submission) = event else {
                        return;
                    };
                    let Some(current) = this.form.as_ref().filter(|form| form.state == source)
                    else {
                        return;
                    };
                    let answers = submission
                        .items()
                        .iter()
                        .map(|answer| {
                            let value = answer.answer();
                            if let Some(text) = value.freeform() {
                                return Answer::Text(text.to_string());
                            }
                            let picked = value
                                .choices()
                                .iter()
                                .filter_map(|choice| choice.parse().ok())
                                .collect::<Vec<usize>>();
                            if picked.is_empty() {
                                Answer::Skip
                            } else {
                                Answer::Choice(picked)
                            }
                        })
                        .collect::<Vec<_>>();
                    if answers.iter().all(|v| matches!(v, Answer::Skip)) {
                        return;
                    }
                    let action = Interaction::Answer {
                        target: current.target.clone(),
                        question: Box::new(current.question.clone()),
                        answers,
                        undo_ms: current.undo_ms,
                    };
                    this.content.update(cx, |data, cx| {
                        cx.emit(super::Gesture {
                            window: view,
                            revision: data.revision,
                            action,
                        })
                    });
                },
            ),
        ];
        Some(Self {
            target,
            question,
            undo_ms,
            state,
            _subscriptions: subscriptions,
        })
    }

    pub(super) fn matches(&self, id: &str, question: &Question, undo_ms: u64) -> bool {
        self.target == id && self.question.same_request(question) && self.undo_ms == undo_ms
    }

    pub(super) fn draw(&self, cx: &App) -> Questionnaire {
        let state = &self.state;
        let locale = glint_ui::locale(cx);
        let progress = state.read(cx).progress();
        let (at, of) = (progress.current(), progress.total());
        let items = self.question.items.iter().enumerate().map(|(index, item)| {
            let name = SharedString::from(index.to_string());
            let answers = item.choices.iter().enumerate().map(|(i, label)| {
                let about = &item.descriptions[i];
                QuestionnaireChoice::new(state, name.clone(), i.to_string())
                    .debug_selector(move || format!("panel-choice-{index}-{i}"))
                    .child(SharedString::from(label.clone()))
                    .when(!about.is_empty(), |choice| {
                        choice.description(
                            QuestionnaireChoiceDescription::new()
                                .child(SharedString::from(about.clone())),
                        )
                    })
            });
            QuestionnaireItem::new(state, name.clone())
                .title(QuestionnaireTitle::new().child(SharedString::from(item.text.clone())))
                .child(QuestionnaireChoices::new().children(answers))
                .when(self.question.accepts_text, |it| {
                    it.child(QuestionnaireInput::new(state, name))
                })
        });
        let actions = QuestionnaireActions::new(state)
            .previous(questionnaire_previous(state).label(tr!(locale, "Previous")))
            .skip(questionnaire_skip(state).label(tr!(locale, "Skip")))
            .next(questionnaire_next(state).label(tr!(locale, "Next")))
            .submit(
                questionnaire_submit(state)
                    .debug_selector(|| "panel-submit".into())
                    .label(tr!(locale, "Submit")),
            );
        Questionnaire::new(state)
            .when(of > 1, |q| {
                q.child(QuestionnaireProgress::new().child(tr!(
                    locale,
                    "Question {at} of {of}",
                    at = at,
                    of = of
                )))
            })
            .children(items)
            .child(actions)
    }
}
