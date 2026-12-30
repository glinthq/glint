//! "Sign in to GitHub": a dialog in the git prompt's pattern (`git_prompt.rs`).
//!
//! Two ways in: the GitHub CLI's account, offered when `gh` on the login shell's `PATH`
//! prints a token (a local call: nothing goes to GitHub before the click), and a pasted
//! fine-grained token, in a masked field. Without `gh` a line links to its install page;
//! with a `gh` that has no account, it says to run `gh auth login`. Either choice is
//! checked with `GET /user`; a refused token keeps the dialog with "GitHub did not accept
//! this token". Enter in the field checks the token, Esc cancels.

use glint_github::{CliError, Client, Error as ApiError, Token};
use glint_kit::button::Button;
use glint_kit::field::{Field, FieldDescription, FieldError, FieldLabel};
use glint_kit::input::Input;
use glint_ui::DialogCard;
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};

use glint_base::github::Account;

/// Width of the card (the git prompt's).
const WIDTH: f32 = 440.;

/// Where a fine-grained token is made.
pub const NEW_TOKEN_URL: &str = "https://github.com/settings/personal-access-tokens/new";

/// Where the GitHub CLI is installed from.
pub const CLI_URL: &str = "https://cli.github.com";

/// What the GitHub CLI offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliChoice {
    /// `gh` is being asked.
    Checking,
    /// `gh` printed a token: "Use the GitHub CLI's account".
    Ready,
    /// No `gh` on the `PATH`: a link to install it.
    NotInstalled,
    /// `gh` has no account for github.com: run `gh auth login`.
    NotSignedIn,
    /// `gh` is there but could not run, or did not answer in time; why.
    Failed(String),
}

/// Which choice is being checked with GitHub (its button spins).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Checking {
    Cli,
    Token,
}

/// The dialog is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInEvent {
    /// Signed in as `login`.
    SignedIn {
        /// The account's login.
        login: String,
        /// Why a pasted token could not be kept in the keychain, if it could not.
        not_kept: Option<String>,
    },
    /// Cancelled.
    Cancelled,
}

/// The sign-in dialog. See the [module docs](self).
pub struct SignInDialog {
    account: Entity<Account>,
    cli: CliChoice,
    cli_token: Option<Token>,
    input: Entity<InputState>,
    error: Option<String>,
    /// The error is about the token in the field.
    refused: bool,
    checking: Option<Checking>,
    /// Signed in, the pasted token being written to the keychain: Esc waits for it, so
    /// the result (and a keychain failure) is said.
    keeping: bool,
    focus: FocusHandle,
    cli_task: Option<Task<()>>,
    check: Option<Task<()>>,
    _enter: Subscription,
}

impl EventEmitter<SignInEvent> for SignInDialog {}

impl Focusable for SignInDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SignInDialog {
    /// A dialog for `account`; it asks `gh` for its token at once (locally).
    pub fn new(account: Entity<Account>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("github_pat_…")
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.submit_token(cx),
                // What was said is about the token before.
                InputEvent::Change if this.error.take().is_some() => {
                    this.refused = false;
                    cx.notify();
                }
                _ => {}
            }
        });
        let env = account.read(cx).env().clone();
        let asked = cx.background_spawn(async move {
            glint_github::cli_token(&env.gh_path(), glint_platform::Platform::native())
        });
        let cli_task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answer = asked.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(token) => {
                        this.cli = CliChoice::Ready;
                        this.cli_token = Some(token);
                    }
                    Err(CliError::NotAvailable) => this.cli = CliChoice::NotInstalled,
                    Err(CliError::NotSignedIn) => this.cli = CliChoice::NotSignedIn,
                    Err(CliError::Failed(why)) => this.cli = CliChoice::Failed(why),
                }
                cx.notify();
            })
            .ok();
        });
        Self {
            account,
            cli: CliChoice::Checking,
            cli_token: None,
            input,
            error: None,
            refused: false,
            checking: None,
            keeping: false,
            focus: cx.focus_handle(),
            cli_task: Some(cli_task),
            check: None,
            _enter: enter,
        }
    }

    /// What the GitHub CLI offers.
    pub fn cli(&self) -> CliChoice {
        self.cli.clone()
    }

    /// The error under the field: "GitHub did not accept this token", GitHub's own words.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Puts the keyboard in the token field.
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// "Use the GitHub CLI's account": checks the CLI's token with GitHub.
    fn use_cli(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.cli_token.clone() else {
            return;
        };
        self.check(token, true, cx);
    }

    /// ↵ in the field: checks the pasted token with GitHub.
    fn submit_token(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let Some(token) = Token::new(&text) else {
            self.refused = true;
            self.error = Some(if text.trim().is_empty() {
                "Paste a token first".into()
            } else {
                "A token has no spaces in it".into()
            });
            cx.notify();
            return;
        };
        self.check(token, false, cx);
    }

    fn check(&mut self, token: Token, cli: bool, cx: &mut Context<Self>) {
        if self.checking.is_some() {
            return;
        }
        self.checking = Some(if cli { Checking::Cli } else { Checking::Token });
        self.error = None;
        self.refused = false;
        cx.notify();
        let api = self.account.read(cx).env().api.clone();
        let for_check = token.clone();
        let user = cx.background_spawn(async move { Client::with_api(&api, for_check).user() });
        self.check = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let user = user.await;
            this.update(cx, |this, cx| {
                this.checking = None;
                match user {
                    Ok(user) => this.accepted(token, user.login, cli, cx),
                    Err(ApiError::SignedOut) => {
                        this.refused = !cli;
                        this.error = Some(if cli {
                            "GitHub did not accept the GitHub CLI's token".into()
                        } else {
                            "GitHub did not accept this token".into()
                        });
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn accepted(&mut self, token: Token, login: String, cli: bool, cx: &mut Context<Self>) {
        if cli {
            self.account.update(cx, |account, cx| {
                account.sign_in_with_cli(token, login.clone(), cx)
            });
            cx.emit(SignInEvent::SignedIn {
                login,
                not_kept: None,
            });
            return;
        }
        let kept = self.account.update(cx, |account, cx| {
            account.sign_in_with_token(token, login.clone(), cx)
        });
        self.checking = Some(Checking::Token);
        self.keeping = true;
        self.check = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let kept = kept.await;
            this.update(cx, |this, cx| {
                this.checking = None;
                this.keeping = false;
                // Signed in for this run either way; without the keychain the next start
                // asks again, and the person is told so.
                let not_kept = kept.err().map(|error| format!("{error:#}"));
                cx.emit(SignInEvent::SignedIn { login, not_kept });
            })
            .ok();
        }));
    }

    /// Esc or Cancel.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.keeping {
            return;
        }
        self.check = None;
        self.cli_task = None;
        cx.emit(SignInEvent::Cancelled);
    }

    fn render_cli(&self, t: &glint_theme::Theme, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let muted_line = |text: &'static str, link: Option<(&'static str, &'static str)>| {
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(4.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(text)
                .when_some(link, |this, (label, url)| {
                    this.child(
                        glint_kit::link::Link::new("github-sign-in-cli-link")
                            .inline(true)
                            .href(url)
                            .child(label),
                    )
                })
                .into_any_element()
        };
        match &self.cli {
            CliChoice::Ready => Button::new("github-sign-in-cli")
                .primary()
                .w_full()
                .label("Use the GitHub CLI's account")
                .loading(self.checking == Some(Checking::Cli))
                .on_click(cx.listener(|this, _, _, cx| this.use_cli(cx)))
                .into_any_element(),
            CliChoice::Checking => muted_line("Looking for the GitHub CLI…", None),
            CliChoice::NotInstalled => muted_line(
                "Install the GitHub CLI to sign in with its account:",
                Some(("cli.github.com", CLI_URL)),
            ),
            CliChoice::NotSignedIn => muted_line(
                "Run gh auth login to sign in with the GitHub CLI's account.",
                None,
            ),
            CliChoice::Failed(why) => div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(SharedString::from(format!(
                    "The GitHub CLI did not answer: {why}"
                )))
                .into_any_element(),
        }
    }
}

impl Render for SignInDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let cli = self.render_cli(&t, cx);
        let mut token = Field::new()
            .invalid(self.refused)
            .label(
                FieldLabel::new()
                    .names(&self.input.focus_handle(cx))
                    .child("Paste a token"),
            )
            .child(
                Input::new(&self.input)
                    .invalid(self.refused)
                    .prefix(glint_kit::Icon::new(glint_ui::IconName::KeyRound)),
            );
        if let Some(error) = &self.error {
            token = token.error(FieldError::new().messages([error.clone()]));
        }
        let token = token
            .child(
                div().flex().child(
                    glint_kit::link::Link::new("github-sign-in-new-token")
                        .inline(true)
                        .href(NEW_TOKEN_URL)
                        .child("github.com/settings/personal-access-tokens/new"),
                ),
            )
            .description(FieldDescription::new().child(
                "A fine-grained token with access to Actions for this repository: \
                 Read-only shows runs, Read and write also re-runs, cancels and \
                 starts them",
            ));
        let divider = || glint_ui::separator().flex_1();
        DialogCard::new("github-sign-in", px(WIDTH))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .title("Sign in to GitHub")
            .description(
                "Glint reads this repository's workflow runs and logs with your account. Nothing \
                 is sent to GitHub before you choose.",
            )
            .child(cli)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(divider())
                    .child("or")
                    .child(divider()),
            )
            .child(token)
            .button(
                Button::new("github-sign-in-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(
                Button::new("github-sign-in-token")
                    .outline()
                    .label("Sign In")
                    .loading(self.checking == Some(Checking::Token))
                    .on_click(cx.listener(|this, _, _, cx| this.submit_token(cx))),
            )
    }
}
