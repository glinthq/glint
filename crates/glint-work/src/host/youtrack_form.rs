//! Work: Connect YouTrack…: the server's address and a permanent token, in the GitHub sign-in's
//! pattern (`github_sign_in.rs`).
//!
//! Connect asks the server whose token it is before anything is kept. The address is then
//! written to the person's own settings and the token to the system keychain. A failure keeps
//! the form with one line that says what to do.

use glint_kit::button::Button;
use glint_kit::field::{Field, FieldDescription, FieldError, FieldLabel};
use glint_kit::input::Input;
use glint_kit::link::Link;
use glint_l10n::tr;
use glint_ui::DialogCard;
use glint_youtrack::{Address, Client, Error, Token};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, div, px,
};

use crate::youtrack::{Failure, apart};

/// Width of the card (the GitHub sign-in's).
const WIDTH: f32 = 440.;

/// How a permanent token is made, in YouTrack's own documentation.
pub const TOKEN_HELP_URL: &str =
    "https://www.jetbrains.com/help/youtrack/server/manage-permanent-token.html";

/// The form is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YouTrackFormEvent {
    /// The server knows the token.
    Connected {
        /// The server.
        address: Address,
        /// Whose token it is.
        name: String,
        /// The token; nothing has kept it yet.
        token: Token,
    },
    /// Esc or Cancel.
    Cancelled,
}

/// The form. See the [module docs](self).
pub struct YouTrackForm {
    address: Entity<InputState>,
    token: Entity<InputState>,
    error: Option<String>,
    /// The field the error is about; none when the server or the disk refused.
    refused: Option<Refused>,
    checking: Option<Task<()>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<YouTrackFormEvent> for YouTrackForm {}

impl Focusable for YouTrackForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Which field holds what cannot be right.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    Address,
    Token,
}

impl YouTrackForm {
    /// The form, with `address` typed when a server is known.
    pub fn new(address: Option<&Address>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let known = address.map(ToString::to_string).unwrap_or_default();
        let address = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("https://youtrack.example.com");
            input.set_value(known, window, cx);
            input
        });
        let token = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("perm-…")
        });
        let listen = |input: &Entity<InputState>, cx: &mut Context<Self>| {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.connect(cx),
                InputEvent::Change => {
                    // The line was about what is not in the fields any more.
                    this.error = None;
                    this.refused = None;
                    cx.notify();
                }
                _ => {}
            })
        };
        let subscriptions = vec![listen(&address, cx), listen(&token, cx)];
        Self {
            address,
            token,
            error: None,
            refused: None,
            checking: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Puts the keyboard in the first field with nothing in it.
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = if self.address.read(cx).value().is_empty() {
            &self.address
        } else {
            &self.token
        };
        field.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Types into the fields (what a paste does).
    pub fn fill(
        &mut self,
        address: &str,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, text) in [(&self.address, address), (&self.token, token)] {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
    }

    /// Puts the keyboard in the token field (tests).
    pub fn focus_token(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.token.update(cx, |input, cx| input.focus(window, cx));
    }

    /// What went wrong, under the fields.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the typed address is reached without encryption.
    pub fn is_unencrypted(&self, cx: &App) -> bool {
        Address::parse(&self.address.read(cx).value()).is_some_and(|a| a.is_plain_http())
    }

    /// ↵ or Connect: asks the server whose token it is.
    pub fn connect(&mut self, cx: &mut Context<Self>) {
        if self.checking.is_some() {
            return;
        }
        let locale = glint_ui::locale(cx);
        let Some(address) = Address::parse(&self.address.read(cx).value()) else {
            return self.refuse(
                tr!(
                    locale,
                    "Type your YouTrack's address, or paste a link to an issue."
                )
                .into(),
                Some(Refused::Address),
                cx,
            );
        };
        let typed = self.token.read(cx).value();
        let Some(token) = Token::new(&typed) else {
            let why = if typed.trim().is_empty() {
                tr!(locale, "Paste a token first.")
            } else {
                tr!(locale, "A token has no spaces in it.")
            };
            return self.refuse(why.into(), Some(Refused::Token), cx);
        };
        self.error = None;
        self.refused = None;
        let server = address.clone();
        self.checking = Some(cx.spawn(async move |this, cx| {
            let answer = apart(move || {
                // Nothing is kept here: Esc drops the answer, and this thread runs on.
                let user = Client::new(server, token.clone()).me()?;
                Ok((user.shown_name().to_owned(), token))
            })
            .await;
            this.update(cx, |this, cx| {
                this.checking = None;
                match answer {
                    Ok((name, token)) => cx.emit(YouTrackFormEvent::Connected {
                        address,
                        name,
                        token,
                    }),
                    Err(failure) => {
                        let locale = glint_ui::locale(cx);
                        this.refused = matches!(failure, Failure::Server(Error::TokenRefused))
                            .then_some(Refused::Token);
                        this.error = Some(match failure {
                            Failure::Server(Error::NotAllowed) => {
                                tr!(locale, "The token's account may not read issues.").into()
                            }
                            failure => failure.text(locale),
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn refuse(&mut self, why: String, refused: Option<Refused>, cx: &mut Context<Self>) {
        self.error = Some(why);
        self.refused = refused;
        cx.notify();
    }

    /// Says `why` under the fields: the server answered, and the settings could not be written.
    pub fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.refuse(why, None, cx);
    }

    /// Esc or Cancel.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.checking = None;
        cx.emit(YouTrackFormEvent::Cancelled);
    }
}

impl Render for YouTrackForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let checking = self.checking.is_some();
        let label = |text: &'static str, field: &Entity<InputState>| {
            FieldLabel::new().names(&field.focus_handle(cx)).child(text)
        };
        // Under the field it is about; what the server says is about both, so it stands last.
        let error = |under: Refused| {
            let here = self.refused.unwrap_or(Refused::Token) == under;
            self.error.clone().filter(|_| here).map(|error| {
                FieldError::new().child(
                    div()
                        .debug_selector(|| "youtrack-form-error".into())
                        .child(SharedString::from(error)),
                )
            })
        };
        let address_refused = self.refused == Some(Refused::Address);
        let token_refused = self.refused == Some(Refused::Token);
        let mut address = Field::new()
            .invalid(address_refused)
            .label(label(tr!(locale, "Address"), &self.address))
            .child(Input::new(&self.address).invalid(address_refused));
        if self.is_unencrypted(cx) {
            address = address.child(
                div()
                    .whitespace_normal()
                    .text_size(t.font.ui_size)
                    .text_color(t.status.warning)
                    .child(tr!(locale, "The token goes over the network unencrypted.")),
            );
        }
        if let Some(error) = error(Refused::Address) {
            address = address.error(error);
        }
        let mut token = Field::new()
            .invalid(token_refused)
            .label(label(tr!(locale, "Token"), &self.token))
            .child(
                Input::new(&self.token)
                    .invalid(token_refused)
                    .prefix(glint_kit::Icon::new(glint_ui::IconName::KeyRound)),
            );
        if let Some(error) = error(Refused::Token) {
            token = token.error(error);
        }
        let token = token
            .child(
                div().flex().child(
                    Link::new("youtrack-form-token-help")
                        .inline(true)
                        .href(TOKEN_HELP_URL)
                        .child(tr!(locale, "Where to get a token")),
                ),
            )
            .description(FieldDescription::new().child(tr!(
                locale,
                "In YouTrack: your avatar, Profile, Account Security, New token, \
                 scope YouTrack."
            )));
        DialogCard::new("youtrack-form", px(WIDTH))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .title(tr!(locale, "Connect YouTrack"))
            .description(tr!(
                locale,
                "Glint reads your issues to make tasks of them. It never changes anything in \
                 YouTrack."
            ))
            .child(address)
            .child(token)
            .button(
                Button::new("youtrack-form-cancel")
                    .outline()
                    .label(tr!(locale, "Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(
                Button::new("youtrack-form-connect")
                    .primary()
                    .label(tr!(locale, "Connect"))
                    .loading(checking)
                    .disabled(checking)
                    .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
            )
    }
}
