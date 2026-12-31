//! Questions are supplied by the chat. The guest can offer to show a
//! question, but never gets the form's contents or the ability to submit it.

use super::{Interaction, PanelItem};
use glint_agent_ui::agent::panel::{Answer, Question};
use glint_kit::questionnaire::{
    Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
    QuestionnaireChoiceDescription, QuestionnaireChoices, QuestionnaireError, QuestionnaireEvent,
    QuestionnaireInput, QuestionnaireInputDefinition, QuestionnaireItem,
    QuestionnaireItemDefinition, QuestionnaireProgress, QuestionnaireShortcutMode,
    QuestionnaireState, QuestionnaireTitle, questionnaire_next, questionnaire_previous,
    questionnaire_skip, questionnaire_submit,
};
use glint_l10n::tr;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, ParentElement,
    SharedString, Subscription, Window, base::input::InputState, prelude::FluentBuilder as _,
};

pub(super) struct Form {
    target: String,
    question: Question,
    undo_ms: u64,
    state: Entity<QuestionnaireState>,
    away: bool,
    /// The answer that had the keyboard when the form left the screen.
    back_to: Option<FocusHandle>,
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
                    let limit = tr!(glint_ui::locale(cx), "Use at most 4096 bytes per answer.");
                    definition = definition
                        .with_input(QuestionnaireInputDefinition::new(state, label))
                        .with_validator(move |item| {
                            if item
                                .answer()
                                .freeform()
                                .is_some_and(|text| text.len() > 4096)
                            {
                                Err(limit.into())
                            } else {
                                Ok(())
                            }
                        });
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
                            let picked = value
                                .choices()
                                .iter()
                                .filter_map(|choice| choice.parse().ok())
                                .collect::<Vec<usize>>();
                            let text = value.freeform().filter(|value| !value.trim().is_empty());
                            match (picked.is_empty(), text) {
                                (true, None) => Answer::Skip,
                                (false, None) => Answer::Choice(picked),
                                (true, Some(text)) => Answer::Text(text.to_string()),
                                (false, Some(text)) => Answer::Mixed(picked, text.to_string()),
                            }
                        })
                        .collect::<Vec<_>>();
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
            away: false,
            back_to: None,
            _subscriptions: subscriptions,
        })
    }

    pub(super) fn matches(&self, id: &str, question: &Question, undo_ms: u64) -> bool {
        self.target == id && self.question.same_request(question) && self.undo_ms == undo_ms
    }

    /// Whether the person answers with the keyboard in this form now.
    pub(super) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.state
            .read(cx)
            .focus_handle()
            .contains_focused(window, cx)
    }

    /// The question this form answers.
    pub(super) fn target(&self) -> &str {
        &self.target
    }

    /// The form leaves the screen with the keyboard in it.
    pub(super) fn leave(&mut self, window: &Window, cx: &App) {
        let state = self.state.read(cx);
        let choice = state
            .current_item()
            .zip(state.focused_current_choice(window))
            .and_then(|(item, value)| state.choice_focus_handle(item, value).cloned());
        // A button is made anew when the form is drawn again: only an answer outlives that.
        self.back_to = choice.or_else(|| {
            let input = state.is_current_input_focused(window);
            input.then(|| window.focused(cx)).flatten()
        });
        self.away = true;
    }

    /// Whether the form took the keyboard with it when it left the screen.
    pub(super) fn is_away(&self) -> bool {
        self.away
    }

    /// The form is on the screen again. It takes the keyboard when that `waits` for it.
    pub(super) fn come_back(&mut self, waits: bool, window: &mut Window, cx: &mut App) {
        self.away = false;
        let field = self.back_to.take();
        if !waits {
            return;
        }
        if let Some(field) = field {
            window.focus(&field, cx);
            return;
        }
        self.state.update(cx, |state, cx| {
            if let Some(item) = state.current_item().cloned() {
                // The kit's way to the answer that is given, or to the first one.
                state.focus_invalid_item(&item, window, cx);
            }
        });
    }

    pub(super) fn still_current(
        &self,
        targets: &std::collections::HashMap<String, super::Target>,
    ) -> bool {
        targets
            .get(&self.target)
            .and_then(|target| target.question.as_ref())
            .is_some_and(|q| self.question.same_request(q))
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
                .when(state.read(cx).error(&name).is_some(), |it| {
                    it.child(
                        QuestionnaireError::new()
                            .debug_selector(|| "panel-text-too-long".into())
                            .child(tr!(locale, "Use at most 4096 bytes per answer.")),
                    )
                })
                .when(self.question.accepts_text, |it| {
                    it.child(
                        QuestionnaireInput::new(state, name)
                            .debug_selector(move || format!("panel-input-{index}")),
                    )
                })
        });
        let actions = QuestionnaireActions::new(state)
            .previous(questionnaire_previous(state).label(tr!(locale, "Previous")))
            .skip(
                questionnaire_skip(state)
                    .debug_selector(|| "panel-skip".into())
                    .label(tr!(locale, "Skip")),
            )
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
