//! Signing in to an added agent: a request it refuses for want of a sign-in (`-32000`) shows a card
//! with a button for each method it lists, its name on it and its description under it. Nothing is
//! sent until a button is pressed. An `agent` method asks the agent (`authenticate`); a `terminal`
//! method runs the agent's sign-in in a terminal tab of the host's (the command shown under its
//! button first), and the message goes again once it ends well. A terminal method through a Windows
//! batch file is shown with Copy instead of run.

use std::time::Instant;

use glint_agent::acp::AuthMethod;
use glint_agent::acp::launch;
use glint_kit::button::Button;
use glint_ui::{Card, IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
    px,
};

use super::{AgentEvent, AgentView};

/// Where signing in to the chat's added agent stands.
#[derive(Default)]
pub(super) struct AcpSignIn {
    /// The `agent` method asked for: waiting for the agent.
    waiting: bool,
    /// A terminal sign-in runs: the command, as shown.
    terminal: Option<String>,
    /// A terminal method Glint does not run (a Windows batch file): the
    /// command to copy.
    by_hand: Option<String>,
    /// The variables the terminal method sets (`NAME`, value), shown before
    /// it runs (the protocol asks a client to), and those Glint leaves out.
    sets: Vec<(String, String)>,
    dropped: Vec<String>,
    /// Why the last sign-in did not finish.
    failed: Option<String>,
    /// What the card said when it was last drawn, line by line.
    said: Vec<String>,
}

/// Where signing in to the chat's added agent stands, as its card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpSignInState {
    /// The card shows the methods (or no sign-in is asked for).
    Methods,
    /// An `agent` method was chosen: waiting for the agent, with Cancel.
    Waiting,
    /// A terminal sign-in runs: the command, as shown.
    InTerminal(String),
    /// A terminal method to run by hand (a Windows batch file): the command
    /// to copy.
    ByHand(String),
    /// The last sign-in did not finish: why, with the methods again.
    Failed(String),
}

impl AcpSignIn {
    fn is_active(&self) -> bool {
        self.waiting || self.terminal.is_some() || self.by_hand.is_some() || self.failed.is_some()
    }
}

impl AgentView {
    /// Whether signing in to the added agent is under way or just failed.
    pub(super) fn acp_signing_in(&self) -> bool {
        self.acp_sign_in.is_active()
    }

    /// Starts over for a newly picked agent.
    pub(super) fn forget_acp_sign_in(&mut self) {
        self.acp_sign_in = AcpSignIn::default();
    }

    /// Where signing in to the added agent stands (tests).
    pub fn acp_sign_in_state(&self) -> AcpSignInState {
        let state = &self.acp_sign_in;
        if state.waiting {
            AcpSignInState::Waiting
        } else if let Some(shown) = &state.terminal {
            AcpSignInState::InTerminal(shown.clone())
        } else if let Some(shown) = &state.by_hand {
            AcpSignInState::ByHand(shown.clone())
        } else if let Some(why) = &state.failed {
            AcpSignInState::Failed(why.clone())
        } else {
            AcpSignInState::Methods
        }
    }

    /// What the sign-in card says, line by line, as last drawn (tests).
    pub fn sign_in_card(&self) -> &[String] {
        &self.acp_sign_in.said
    }

    /// The methods the chat's agent lists to sign in by (tests).
    pub fn sign_in_methods(&self) -> Vec<AuthMethod> {
        self.session.sign_in_methods().to_vec()
    }

    /// Signs in by `method` (a button of the sign-in card).
    pub fn sign_in_with(&mut self, method: &AuthMethod, cx: &mut Context<Self>) {
        self.acp_sign_in.failed = None;
        self.acp_sign_in.by_hand = None;
        let Some(terminal) = &method.terminal else {
            // The agent does the rest (it opens the browser itself).
            self.acp_sign_in.waiting = self.session.authenticate(&method.id);
            cx.notify();
            return;
        };
        let Some(launch) = self.session.launch() else {
            return;
        };
        let sign_in = launch::terminal_sign_in(launch, &terminal.args, &terminal.env);
        let (sets, dropped) = launch::split_env(&terminal.env);
        self.acp_sign_in.sets = sets;
        self.acp_sign_in.dropped = dropped;
        if !sign_in.runnable {
            self.acp_sign_in.by_hand = Some(sign_in.shown);
            cx.notify();
            return;
        }
        self.acp_sign_in.terminal = Some(sign_in.shown);
        cx.emit(AgentEvent::SignInInTerminal {
            title: format!("Sign in · {}", self.session.agent().label()),
            program: sign_in.program,
            args: sign_in.args,
            env: sign_in.env,
            cwd: self.session.cwd().to_path_buf(),
        });
        cx.notify();
    }

    /// The terminal sign-in ended with `code` (the host reports it): the
    /// agent starts again, reading the new sign-in, and the message goes
    /// again; another end says so, with the buttons again.
    pub fn terminal_sign_in_ended(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        if self.acp_sign_in.terminal.take().is_none() {
            return;
        }
        if code == Some(0) {
            self.acp_sign_in = AcpSignIn::default();
            self.session.retry_after_sign_in(Instant::now());
            self.sync(cx);
        } else {
            self.acp_sign_in.failed = Some(match code {
                Some(code) => format!("The sign-in did not finish (exit code {code})."),
                None => "The sign-in did not finish.".into(),
            });
        }
        cx.notify();
    }

    /// Gives up on the sign-in under way (the card's Cancel).
    pub fn cancel_acp_sign_in(&mut self, cx: &mut Context<Self>) {
        self.acp_sign_in = AcpSignIn::default();
        cx.notify();
    }

    /// After a sign-in run by hand (Check Again): the agent starts again and
    /// the message goes again.
    fn signed_in_by_hand(&mut self, cx: &mut Context<Self>) {
        self.acp_sign_in = AcpSignIn::default();
        self.session.retry_after_sign_in(Instant::now());
        self.sync(cx);
        cx.notify();
    }

    /// Notices the agent's own sign-in is done.
    pub(super) fn pump_acp_sign_in(&mut self) {
        if !self.acp_sign_in.waiting {
            return;
        }
        if self.session.signed_in() == Some(true) {
            self.acp_sign_in.waiting = false;
        } else if let Some(why) = self.session.sign_in_failure() {
            // Turned down: why, and the methods again.
            self.acp_sign_in.waiting = false;
            self.acp_sign_in.failed = Some(format!(
                "{} did not sign you in: {why}",
                self.session.agent().label()
            ));
        }
    }

    /// The sign-in card of an added agent.
    pub(super) fn render_acp_sign_in(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let name = self.session.agent().label();
        let methods = self.session.sign_in_methods().to_vec();
        let mut said = vec![format!(
            "{name} needs you to sign in. {name} keeps its own sign-in; Glint stores no password or key."
        )];
        let mut body: Vec<AnyElement> = vec![
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(format!(
                    "{name} needs you to sign in. {name} keeps its own sign-in; Glint stores no password or key."
                ))
                .into_any_element(),
        ];
        let state = &self.acp_sign_in;
        if state.waiting || state.terminal.is_some() {
            let what = if state.waiting {
                format!("Waiting for {name}…")
            } else {
                "Finish signing in in the terminal".to_string()
            };
            said.push(what.clone());
            if state.terminal.is_some() {
                for line in variables_lines(&state.sets, &state.dropped) {
                    said.push(line.clone());
                    body.push(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(line)
                            .into_any_element(),
                    );
                }
            }
            // What it waits for, and Cancel at the row's end.
            body.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.secondary)
                    .child(glint_ui::spinner(px(14.), t.accent.primary, cx))
                    .child(div().flex_1().min_w_0().child(what))
                    .child(
                        Button::new("agent-sign-in-cancel")
                            .outline()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_acp_sign_in(cx))),
                    )
                    .into_any_element(),
            );
        } else if let Some(command) = state.by_hand.clone() {
            // What to set there first: the method's variables, with values.
            let set_first = (!state.sets.is_empty()).then(|| {
                let pairs: Vec<String> = state
                    .sets
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                format!("Set {} in that terminal first.", and_list(&pairs))
            });
            said.push("Run this in a terminal, then Check Again.".into());
            said.extend(set_first.clone());
            said.push(command.clone());
            if let Some(line) = set_first {
                body.push(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(line)
                        .into_any_element(),
                );
            }
            body.push(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child("Run this in a terminal, then Check Again.")
                    .into_any_element(),
            );
            body.push(
                glint_tools::ui::command_box("agent-sign-in-copy", ">", command, cx)
                    .into_any_element(),
            );
            body.push(
                div()
                    .flex()
                    .child(
                        Button::new("agent-sign-in-check")
                            .debug_selector(|| "agent-sign-in-check".into())
                            .primary()
                            .small()
                            .label("Check Again")
                            .on_click(cx.listener(|this, _, _, cx| this.signed_in_by_hand(cx))),
                    )
                    .into_any_element(),
            );
        } else {
            if let Some(failed) = state.failed.clone() {
                said.push(failed.clone());
                body.push(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(failed)
                        .into_any_element(),
                );
            }
            let only = methods.len() == 1;
            let launch = self.session.launch().cloned();
            for (index, method) in methods.into_iter().enumerate() {
                let shown = method.terminal.as_ref().and_then(|terminal| {
                    let launch = launch.as_ref()?;
                    Some(launch::terminal_sign_in(launch, &terminal.args, &terminal.env).shown)
                });
                let button = Button::new(SharedString::from(format!("agent-sign-in-{index}")))
                    .outline()
                    .small()
                    .label(method.name.clone())
                    .map(|button| {
                        if only {
                            button.primary()
                        } else {
                            button.outline()
                        }
                    })
                    .on_click({
                        let method = method.clone();
                        cx.listener(move |this, _, _, cx| this.sign_in_with(&method, cx))
                    });
                said.push(method.name.clone());
                said.extend(method.description.clone());
                said.extend(
                    shown
                        .as_ref()
                        .map(|shown| format!("In the terminal: {shown}")),
                );
                // The variables it sets, named before it runs.
                let variables = method
                    .terminal
                    .as_ref()
                    .map(|terminal| {
                        let (sets, dropped) = launch::split_env(&terminal.env);
                        variables_lines(&sets, &dropped)
                    })
                    .unwrap_or_default();
                said.extend(variables.iter().cloned());
                // The one method is the primary button (found as such).
                let button = div()
                    .when(only, |wrap| {
                        wrap.debug_selector(|| "agent-sign-in-primary".into())
                    })
                    .child(button);
                let mut row = div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(button);
                if let Some(description) = method.description {
                    row = row.child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(description),
                    );
                }
                if let Some(shown) = shown {
                    row = row.child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.secondary)
                            .child(format!("In the terminal: {shown}")),
                    );
                }
                for line in variables {
                    row = row.child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(line),
                    );
                }
                body.push(row.into_any_element());
            }
        }
        self.acp_sign_in.said = said;
        Card::new("agent-sign-in")
            .asks(t.accent.primary)
            .title(
                icon(IconName::ShieldCheck, px(14.), t.accent.primary),
                format!("Sign in to {name}"),
            )
            .children(body)
            .into_any_element()
    }
}

/// What a terminal method's variables say on the card: the names it sets,
/// and those Glint leaves out.
fn variables_lines(sets: &[(String, String)], dropped: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if !sets.is_empty() {
        let names: Vec<String> = sets.iter().map(|(name, _)| name.clone()).collect();
        lines.push(format!("It sets {}.", and_list(&names)));
    }
    if !dropped.is_empty() {
        lines.push(format!(
            "Glint leaves out {}: an agent may not set {}.",
            and_list(dropped),
            if dropped.len() == 1 { "it" } else { "them" }
        ));
    }
    lines
}

/// "A", "A and B", "A, B and C".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
