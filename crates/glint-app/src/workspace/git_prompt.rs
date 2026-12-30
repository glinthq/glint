//! Git's and ssh's questions (see [`glint_base::askpass`]) as a dialog over the
//! window, styled as the confirmation dialog: the question as git or ssh
//! asked it, a field for the answer (hidden as it is typed for a passphrase
//! or a password), Cancel and Continue — or No and Yes for a host seen for the
//! first time. Enter answers, Esc cancels. A question that comes while one
//! shows waits its turn.

use glint_kit::button::Button;
use glint_kit::input::Input;
use glint_ui::DialogCard;
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px,
};

use super::Workspace;
use glint_base::askpass::{Kind, Request};

/// Width of the card (the confirmation dialog's).
const WIDTH: f32 = 440.;

/// A question of git's or ssh's, until it is answered.
pub struct GitPrompt {
    request: Option<Request>,
    prompt: String,
    kind: Kind,
    input: Entity<InputState>,
    focus: FocusHandle,
    _enter: Subscription,
}

/// The question was answered (or cancelled).
pub struct Answered;

impl EventEmitter<Answered> for GitPrompt {}

impl GitPrompt {
    fn new(request: Request, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = request.kind;
        let prompt = request.prompt.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(kind == Kind::Secret)
                .placeholder(placeholder(kind, &prompt, glint_ui::locale(cx)))
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.submit(cx);
            }
        });
        Self {
            request: Some(request),
            prompt,
            kind,
            input,
            focus: cx.focus_handle(),
            _enter: enter,
        }
    }

    /// Takes the keyboard: the field, or the card for a yes-or-no question.
    fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind == Kind::Confirm {
            window.focus(&self.focus, cx);
        } else {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Answers with what the field holds (Yes, for a yes-or-no question).
    fn submit(&mut self, cx: &mut Context<Self>) {
        let answer = match self.kind {
            Kind::Confirm => "yes".to_string(),
            Kind::Secret | Kind::Text => self.input.read(cx).value().to_string(),
        };
        self.answer(Some(answer), cx);
    }

    /// Cancels (No, for a yes-or-no question).
    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        let answer = (self.kind == Kind::Confirm).then(|| "no".to_string());
        self.answer(answer, cx);
    }

    fn answer(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        if let Some(request) = self.request.take() {
            request.answer(answer);
            cx.emit(Answered);
        }
    }
}

/// The dialog's title for a question of `kind`.
fn title(kind: Kind, prompt: &str) -> &'static str {
    let lower = prompt.to_lowercase();
    match kind {
        Kind::Confirm if lower.contains("authenticity") => "Unknown Host",
        Kind::Confirm => "Git Asks",
        Kind::Text => "User Name",
        Kind::Secret if lower.contains("passphrase") => "SSH Key Passphrase",
        Kind::Secret => "Password",
    }
}

/// What the empty field says.
fn placeholder(kind: Kind, prompt: &str, locale: glint_l10n::Locale) -> &'static str {
    match kind {
        Kind::Text => glint_l10n::tr!(locale, "User name"),
        _ if prompt.to_lowercase().contains("passphrase") => glint_l10n::tr!(locale, "Passphrase"),
        _ => glint_l10n::tr!(locale, "Password"),
    }
}

/// The question as git or ssh wrote it, without the colon the terminal wants.
fn question(prompt: &str) -> String {
    prompt
        .trim_end()
        .trim_end_matches(':')
        .trim_end()
        .to_string()
}

impl Focusable for GitPrompt {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GitPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let confirm = self.kind == Kind::Confirm;
        let (no, yes) = if confirm {
            ("No", "Yes")
        } else {
            ("Cancel", "Continue")
        };
        let field = (!confirm).then(|| Input::new(&self.input));
        DialogCard::new("git-prompt", px(WIDTH))
            .track_focus(&self.focus)
            // Esc in the field; Enter and Esc on the card of a yes-or-no question.
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.kind != Kind::Confirm {
                    return;
                }
                match event.keystroke.key.as_str() {
                    // On a button it presses that button.
                    "enter" if this.focus.is_focused(window) => this.submit(cx),
                    "escape" => this.cancel(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .map(|card| {
                if confirm {
                    card.asks()
                } else {
                    card.on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
                }
            })
            .title(title(self.kind, &self.prompt))
            .description(question(&self.prompt))
            .children(field)
            .footer_start(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child("Git asks to reach the remote; Glint keeps nothing."),
            )
            .button(
                Button::new("git-prompt-cancel")
                    .outline()
                    .label(no)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(
                Button::new("git-prompt-ok")
                    .primary()
                    .label(yes)
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            )
    }
}

/// The question showing, the keyboard's place before it, and what waits.
#[derive(Default)]
pub(super) struct GitPrompts {
    showing: Option<(Entity<GitPrompt>, Option<FocusHandle>, Subscription)>,
    waiting: std::collections::VecDeque<Request>,
}

impl Workspace {
    /// Esc: cancels the question showing (No, for a yes-or-no one). Returns whether
    /// one was showing.
    pub(super) fn cancel_git_prompt(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((prompt, _, _)) = &self.git.prompts.showing else {
            return false;
        };
        prompt.clone().update(cx, |prompt, cx| prompt.cancel(cx));
        true
    }

    /// Asks git's or ssh's question in this window (after the one showing).
    pub fn ask_git(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.prompts.showing.is_some() {
            self.git.prompts.waiting.push_back(request);
            return;
        }
        let before = window.focused(cx);
        let prompt = cx.new(|cx| GitPrompt::new(request, window, cx));
        let answered = cx.subscribe_in(&prompt, window, |this, _, _: &Answered, window, cx| {
            if let Some((_, before, _)) = this.git.prompts.showing.take()
                && let Some(before) = before
            {
                window.focus(&before, cx);
            }
            if let Some(next) = this.git.prompts.waiting.pop_front() {
                this.ask_git(next, window, cx);
            }
            cx.notify();
        });
        prompt.update(cx, |prompt, cx| prompt.take_focus(window, cx));
        self.git.prompts.showing = Some((prompt, before, answered));
        cx.notify();
    }

    /// The question showing, as git or ssh asked it.
    pub fn git_question(&self, cx: &gpui_kit::App) -> Option<String> {
        let (prompt, _, _) = self.git.prompts.showing.as_ref()?;
        Some(prompt.read(cx).prompt.clone())
    }

    /// The dialog, while a question shows.
    pub(super) fn render_git_prompt(&self) -> Option<Entity<GitPrompt>> {
        self.git
            .prompts
            .showing
            .as_ref()
            .map(|(prompt, _, _)| prompt.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_reads_as_a_sentence_under_its_title() {
        let passphrase = "Enter passphrase for key '/Users/me/.ssh/id_ed25519': ";
        assert_eq!(title(Kind::Secret, passphrase), "SSH Key Passphrase");
        assert_eq!(
            question(passphrase),
            "Enter passphrase for key '/Users/me/.ssh/id_ed25519'"
        );
        assert_eq!(
            placeholder(Kind::Secret, passphrase, glint_l10n::Locale::En),
            "Passphrase"
        );
        let password = "Password for 'https://me@example.com': ";
        assert_eq!(title(Kind::Secret, password), "Password");
        assert_eq!(
            placeholder(Kind::Secret, password, glint_l10n::Locale::En),
            "Password"
        );
        assert_eq!(
            title(Kind::Text, "Username for 'https://example.com': "),
            "User Name"
        );
        let host = "The authenticity of host 'example.com' can't be established.\n\
                    Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(title(Kind::Confirm, host), "Unknown Host");
        assert!(question(host).ends_with("(yes/no/[fingerprint])?"));
    }
}
