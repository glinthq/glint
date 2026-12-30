//! "Run workflow": the form that starts a workflow by hand, in the git prompt's pattern (a 440px
//! card over the scrim, as Sign In…).
//!
//! It is built from the workflow file's `on.workflow_dispatch.inputs`: **Branch or tag**
//! first, then one control per input in the file's order — a text field for `string`,
//! `number` and any type GitHub may add, a checkbox for `boolean`, a dropdown of `options`
//! for `choice` and of the repository's environments for `environment`. A required field
//! left empty, or a number that is not one, sends nothing and says so under the field.
//! GitHub's refusal shows at the foot, and the form stays with what was typed. ↵ in a text
//! field runs, esc cancels, Tab goes through all of it.
//!
//! What is typed is never logged or kept.

use glint_kit::button::Button;
use glint_kit::select::{Select, SelectOption};

use glint_github::{DispatchInput, InputKind};
use glint_kit::checkbox::Checkbox;
use glint_kit::field::{FieldDescription, FieldError, FieldLabel};
use glint_kit::input::Input;
use glint_ui::DialogCard;
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};

use glint_base::github::{Refusal, RunRequest};

/// Width of the card (the git prompt's).
const WIDTH: f32 = 440.;

/// The form is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunFormEvent {
    /// Run: start the workflow on `git_ref` with `inputs` (every value a string).
    Run {
        /// The branch or tag.
        git_ref: String,
        /// The inputs, as they are sent.
        inputs: Vec<(String, String)>,
    },
    /// Cancelled.
    Cancelled,
}

/// How an input is asked for, as the form shows it (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlKind {
    /// A text field.
    Text,
    /// A text field that takes a number.
    Number,
    /// A checkbox.
    Checkbox,
    /// A dropdown of these choices.
    Dropdown(Vec<String>),
    /// The repository's environments are being listed.
    Loading,
}

enum Control {
    Text(Entity<InputState>),
    Number(Entity<InputState>),
    Check(bool),
    Choice {
        options: Vec<String>,
        chosen: Option<String>,
    },
    /// An `environment` input whose environments are being listed.
    Loading,
}

struct Field {
    input: DispatchInput,
    control: Control,
    /// "Required", "Not a number".
    error: Option<&'static str>,
    /// A muted line under the control ("Glint could not list …").
    note: Option<String>,
}

/// The Run workflow form. See the [module docs](self).
pub struct RunWorkflowDialog {
    request: RunRequest,
    git_ref: Entity<InputState>,
    ref_error: Option<&'static str>,
    fields: Vec<Field>,
    refusal: Option<Refusal>,
    sending: bool,
    /// A Run found wrong fields: the first of them takes the keyboard at the next frame.
    focus_first_error: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<RunFormEvent> for RunWorkflowDialog {}

impl Focusable for RunWorkflowDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RunWorkflowDialog {
    /// A form for `request`, starting on `git_ref`. An `environment` input waits for
    /// [`Self::set_environments`].
    pub fn new(
        request: RunRequest,
        git_ref: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let mut text =
            |value: String, placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
                let state =
                    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
                state.update(cx, |state, cx| state.set_value(value, window, cx));
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    |this, _, event: &InputEvent, _, cx| {
                        match event {
                            InputEvent::PressEnter { .. } => this.submit(cx),
                            // A field that changes is checked again at the next Run.
                            InputEvent::Change => this.clear_errors(cx),
                            _ => {}
                        }
                    },
                ));
                state
            };
        let branch_or_tag = glint_l10n::tr!(glint_ui::locale(cx), "Branch or tag");
        let ref_field = text(git_ref, branch_or_tag, window, cx);
        let fields = request
            .workflow
            .dispatch
            .inputs
            .iter()
            .map(|input| {
                let default = input.default.clone().unwrap_or_default();
                let control = match &input.kind {
                    InputKind::Boolean => Control::Check(default.trim() == "true"),
                    InputKind::Choice => {
                        let chosen = input
                            .options
                            .iter()
                            .find(|o| **o == default)
                            .or(input.options.first())
                            .cloned();
                        Control::Choice {
                            options: input.options.clone(),
                            chosen,
                        }
                    }
                    InputKind::Environment => Control::Loading,
                    InputKind::Number => Control::Number(text(default, "", window, cx)),
                    InputKind::String | InputKind::Other(_) => {
                        Control::Text(text(default, "", window, cx))
                    }
                };
                Field {
                    input: input.clone(),
                    control,
                    error: None,
                    note: None,
                }
            })
            .collect();
        Self {
            request,
            git_ref: ref_field,
            ref_error: None,
            fields,
            refusal: None,
            sending: false,
            focus_first_error: false,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The workflow the form starts.
    pub fn request(&self) -> &RunRequest {
        &self.request
    }

    /// Whether an `environment` input asks for the repository's environments.
    pub fn wants_environments(&self) -> bool {
        self.fields
            .iter()
            .any(|f| matches!(f.control, Control::Loading))
    }

    /// The repository's environments, or why they could not be listed: an `environment`
    /// input becomes a dropdown of them, or a text field that says why.
    pub fn set_environments(
        &mut self,
        environments: Result<Vec<String>, glint_github::Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for ix in 0..self.fields.len() {
            if !matches!(self.fields[ix].control, Control::Loading) {
                continue;
            }
            let default = self.fields[ix].input.default.clone().unwrap_or_default();
            match &environments {
                Ok(names) if !names.is_empty() => {
                    let chosen = names
                        .iter()
                        .find(|n| **n == default)
                        .or(names.first())
                        .cloned();
                    self.fields[ix].control = Control::Choice {
                        options: names.clone(),
                        chosen,
                    };
                }
                other => {
                    let note = match other {
                        Ok(_) => "This repository has no environments on GitHub".to_string(),
                        Err(why) => format!("Glint could not list the environments: {why}"),
                    };
                    let state = cx.new(|cx| InputState::new(window, cx));
                    state.update(cx, |state, cx| state.set_value(default, window, cx));
                    self._subscriptions.push(cx.subscribe_in(
                        &state,
                        window,
                        |this, _, event: &InputEvent, _, cx| match event {
                            InputEvent::PressEnter { .. } => this.submit(cx),
                            InputEvent::Change => this.clear_errors(cx),
                            _ => {}
                        },
                    ));
                    self.fields[ix].control = Control::Text(state);
                    self.fields[ix].note = Some(note);
                }
            }
        }
        cx.notify();
    }

    /// The controls, by input id (tests).
    pub fn controls(&self) -> Vec<(String, ControlKind)> {
        self.fields
            .iter()
            .map(|f| {
                let kind = match &f.control {
                    Control::Text(_) => ControlKind::Text,
                    Control::Number(_) => ControlKind::Number,
                    Control::Check(_) => ControlKind::Checkbox,
                    Control::Choice { options, .. } => ControlKind::Dropdown(options.clone()),
                    Control::Loading => ControlKind::Loading,
                };
                (f.input.id.clone(), kind)
            })
            .collect()
    }

    /// Each field's label as drawn, with `*` after a required one (tests).
    pub fn labels(&self) -> Vec<String> {
        self.fields
            .iter()
            .map(|f| {
                let mut label = f.input.label().to_string();
                if f.input.required {
                    label.push_str(" *");
                }
                label
            })
            .collect()
    }

    /// What Branch or tag holds.
    pub fn git_ref(&self, cx: &App) -> String {
        self.git_ref.read(cx).value().to_string()
    }

    /// What the control of input `id` holds now, as text.
    pub fn value(&self, id: &str, cx: &App) -> Option<String> {
        let field = self.fields.iter().find(|f| f.input.id == id)?;
        Some(match &field.control {
            Control::Text(state) | Control::Number(state) => state.read(cx).value().to_string(),
            Control::Check(checked) => checked.to_string(),
            Control::Choice { chosen, .. } => chosen.clone().unwrap_or_default(),
            Control::Loading => String::new(),
        })
    }

    /// Types `text` into Branch or tag, or into the text field of input `id` (what a paste
    /// does).
    pub fn set_text(
        &mut self,
        id: Option<&str>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = match id {
            None => Some(self.git_ref.clone()),
            Some(id) => {
                self.fields
                    .iter()
                    .find(|f| f.input.id == id)
                    .and_then(|f| match &f.control {
                        Control::Text(state) | Control::Number(state) => Some(state.clone()),
                        _ => None,
                    })
            }
        };
        if let Some(state) = state {
            state.update(cx, |state, cx| {
                state.set_value(text.to_string(), window, cx)
            });
        }
    }

    /// Ticks or clears the checkbox of input `id`.
    fn set_checked(&mut self, id: &str, checked: bool, cx: &mut Context<Self>) {
        if let Some(field) = self.fields.iter_mut().find(|f| f.input.id == id)
            && let Control::Check(value) = &mut field.control
        {
            *value = checked;
            cx.notify();
        }
    }

    /// Chooses `option` in the dropdown of input `id`.
    fn choose(&mut self, id: &str, option: &str, cx: &mut Context<Self>) {
        if let Some(field) = self.fields.iter_mut().find(|f| f.input.id == id)
            && let Control::Choice { options, chosen } = &mut field.control
            && options.iter().any(|o| o == option)
        {
            *chosen = Some(option.to_string());
            field.error = None;
            cx.notify();
        }
    }

    /// The error under a field ("Required", "Not a number"); `None` for Branch or tag.
    pub fn field_error(&self, id: Option<&str>) -> Option<&'static str> {
        match id {
            None => self.ref_error,
            Some(id) => self.fields.iter().find(|f| f.input.id == id)?.error,
        }
    }

    /// The muted line under a field, if it has one.
    pub fn field_note(&self, id: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|f| f.input.id == id)?
            .note
            .as_deref()
    }

    /// GitHub's refusal at the foot.
    pub fn refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }

    /// GitHub refused: its words at the foot; the form stays with what was typed.
    pub fn set_refused(&mut self, refusal: Refusal, cx: &mut Context<Self>) {
        self.sending = false;
        self.refusal = Some(refusal);
        cx.notify();
    }

    fn clear_errors(&mut self, cx: &mut Context<Self>) {
        let mut cleared = self.ref_error.take().is_some();
        for field in &mut self.fields {
            cleared |= field.error.take().is_some();
        }
        if cleared {
            cx.notify();
        }
    }

    /// The inputs to send, or the fields that are wrong (their errors set).
    fn inputs(&mut self, cx: &App) -> Option<Vec<(String, String)>> {
        let mut inputs = Vec::new();
        let mut wrong = false;
        self.ref_error = None;
        if self.git_ref.read(cx).value().trim().is_empty() {
            self.ref_error = Some("Required");
            wrong = true;
        }
        for field in &mut self.fields {
            field.error = None;
            let id = field.input.id.clone();
            match &field.control {
                Control::Check(checked) => inputs.push((id, checked.to_string())),
                Control::Choice { chosen, .. } => match chosen {
                    Some(chosen) => inputs.push((id, chosen.clone())),
                    None if field.input.required => {
                        field.error = Some("Required");
                        wrong = true;
                    }
                    None => {}
                },
                Control::Text(state) | Control::Number(state) => {
                    let value = state.read(cx).value().to_string();
                    let number = matches!(field.control, Control::Number(_));
                    if value.trim().is_empty() {
                        if field.input.required {
                            field.error = Some("Required");
                            wrong = true;
                        } else if field.input.default.is_some() {
                            // A default the person cleared: sent empty, so GitHub does
                            // not put the default back.
                            inputs.push((id, String::new()));
                        }
                        continue;
                    }
                    if number && !value.trim().parse::<f64>().is_ok_and(f64::is_finite) {
                        field.error = Some("Not a number");
                        wrong = true;
                        continue;
                    }
                    inputs.push((id, value));
                }
                Control::Loading => {
                    if field.input.required {
                        field.error = Some("Required");
                        wrong = true;
                    }
                }
            }
        }
        (!wrong).then_some(inputs)
    }

    /// Run (or ↵ in a text field): checks the fields, then asks for the workflow to start.
    /// A wrong field sends nothing and takes the keyboard.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let inputs = self.inputs(cx);
        let git_ref = self.git_ref(cx).trim().to_string();
        match inputs {
            Some(inputs) => {
                self.sending = true;
                self.refusal = None;
                cx.emit(RunFormEvent::Run { git_ref, inputs });
            }
            None => self.focus_first_error = true,
        }
        cx.notify();
    }

    /// Cancel or esc. While GitHub is asked the form waits for its answer.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        cx.emit(RunFormEvent::Cancelled);
    }

    /// Puts the keyboard in Branch or tag.
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_ref.update(cx, |input, cx| input.focus(window, cx));
    }
}

impl RunWorkflowDialog {
    /// The first wrong text field (Branch or tag first), to take the keyboard.
    fn first_wrong_field(&self) -> Option<Entity<InputState>> {
        if self.ref_error.is_some() {
            return Some(self.git_ref.clone());
        }
        self.fields
            .iter()
            .filter(|f| f.error.is_some())
            .find_map(|f| match &f.control {
                Control::Text(state) | Control::Number(state) => Some(state.clone()),
                _ => None,
            })
    }

    fn render_field(
        &self,
        ix: usize,
        field: &Field,
        t: &glint_theme::Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let disabled = self.sending;
        let control: AnyElement = match &field.control {
            Control::Text(state) | Control::Number(state) => Input::new(state)
                .disabled(disabled)
                .invalid(field.error.is_some())
                .into_any_element(),
            Control::Check(checked) => {
                let id = field.input.id.clone();
                let mut text = field.input.label().to_string();
                if field.input.required {
                    text.push_str(" *");
                }
                Checkbox::new(("github-run-check", ix))
                    .label(text)
                    .checked(*checked)
                    .disabled(disabled)
                    .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_checked(&id, *checked, cx)
                    }))
                    .into_any_element()
            }
            Control::Choice { options, chosen } => {
                let id = field.input.id.clone();
                let choices = options.clone();
                Select::new(("github-run-choice", ix))
                    .w_full()
                    .disabled(disabled)
                    .invalid(field.error.is_some())
                    .accessibility_label(field.input.label().to_string())
                    .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Choose…"))
                    .options(options.iter().map(SelectOption::new))
                    .selected(
                        chosen
                            .as_ref()
                            .and_then(|chosen| options.iter().position(|option| option == chosen)),
                    )
                    .on_change(cx.listener(move |this, choice: &usize, _, cx| {
                        if let Some(option) = choices.get(*choice) {
                            this.choose(&id, option, cx);
                        }
                    }))
                    .into_any_element()
            }
            Control::Loading => {
                let words = glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Listing the repository's environments…"
                );
                let state = window.use_keyed_state("github-run-loading", cx, |window, cx| {
                    InputState::new(window, cx).placeholder(words)
                });
                Input::new(&state).disabled(true).into_any_element()
            }
        };
        let mut row = glint_kit::field::Field::new()
            .invalid(field.error.is_some())
            .disabled(disabled)
            .child(control)
            .error(FieldError::new().messages(field.error));
        // A box says its name itself.
        if !matches!(field.control, Control::Check(_)) {
            let mut label = FieldLabel::new().child(field.input.label().to_string());
            if let Control::Text(state) | Control::Number(state) = &field.control {
                label = label.names(&state.focus_handle(cx));
            }
            if field.input.required {
                label = label.child(div().text_color(t.status.error).child("*"));
            }
            row = row.label(label);
        }
        if let Some(note) = &field.note {
            row = row.description(FieldDescription::new().child(note.clone()));
        }
        row.into_any_element()
    }
}

impl Render for RunWorkflowDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        if std::mem::take(&mut self.focus_first_error)
            && let Some(field) = self.first_wrong_field()
        {
            window.defer(cx, move |window, cx| {
                field.update(cx, |input, cx| input.focus(window, cx));
            });
        }
        let fields: Vec<AnyElement> = self
            .fields
            .iter()
            .enumerate()
            .map(|(ix, field)| self.render_field(ix, field, &t, window, cx))
            .collect();
        let refusal = self.refusal.clone().map(|refusal| {
            div()
                .id("github-run-refusal")
                .debug_selector(|| "github-run-refusal".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(10.))
                .py(px(8.))
                .rounded(t.radius.md)
                .bg(t.surface.hover)
                .text_size(t.font.ui_size_sm)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .text_color(t.status.error)
                        .child(div().flex_none().pt(px(2.)).child(glint_ui::icon(
                            glint_ui::IconName::CircleAlert,
                            px(12.),
                            t.status.error,
                        )))
                        .child(div().flex_1().min_w_0().child(refusal.message)),
                )
                .when_some(refusal.hint, |this, hint| {
                    this.child(div().pl(px(18.)).text_color(t.text.muted).child(hint))
                })
        });
        let path = self.request.workflow.path.clone();
        DialogCard::new("github-run", px(WIDTH))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .title("Run workflow")
            .description(format!("{} · {path}", self.request.name))
            .child(
                glint_kit::field::Field::new()
                    .invalid(self.ref_error.is_some())
                    .disabled(self.sending)
                    .label(
                        FieldLabel::new()
                            .names(&self.git_ref.focus_handle(cx))
                            .child("Branch or tag"),
                    )
                    .child(
                        Input::new(&self.git_ref)
                            .disabled(self.sending)
                            .invalid(self.ref_error.is_some()),
                    )
                    .error(FieldError::new().messages(self.ref_error)),
            )
            .children(fields)
            .when_some(refusal, |this, refusal| this.notice(refusal))
            .button(
                Button::new("github-run-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(
                Button::new("github-run-submit")
                    .primary()
                    .label("Run workflow")
                    .loading(self.sending)
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            )
    }
}
