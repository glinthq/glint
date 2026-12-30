//! Signing in to the extension store, and writing, reporting and deleting a review: the commands
//! and their dialogs, one [`StoreDialog`] at a time.
//!
//! The sign-in is GitHub's device flow with the store's own app. Its token goes to the store
//! once, for a session of the store's; nothing keeps it. What was read of the reviews and
//! the session are in `glint_extensions_ui::store_reviews`.

use glint_kit::button::Button;
use std::time::Duration;

use glint_extensions::store::Store;
use glint_extensions::store::reviews::{
    self, DeviceCode, Error, MAX_TEXT, Poll, Reason, Review, Session, You,
};
use glint_kit::radio_group::RadioGroupItem;
use glint_kit::textarea::Textarea;
use glint_l10n::{Locale, en, tr, trn};
use glint_platform::num::signed_diff;
use glint_ui::{DialogCard, Rating};
use gpui_kit::base::input::{self as kit_input, InputEvent, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window, div, px,
};

use super::Workspace;
use glint_base::notifications::Notification;
use glint_extensions_ui::extensions_picker::ExtensionRef;
use glint_extensions_ui::extensions_store as shop;
use glint_extensions_ui::store_reviews as shared;
pub use glint_extensions_ui::store_reviews::{
    DELETE_REVIEW_COMMAND, MORE_REVIEWS_COMMAND, REPORT_REVIEW_COMMAND, RETRY_REVIEW_COMMAND,
    SIGN_IN_COMMAND, WRITE_REVIEW_COMMAND,
};
use glint_tabs::items::extension_page::{ExtensionPage, PageTab};

/// "Extensions: Sign Out of Extension Store".
pub const SIGN_OUT_COMMAND: &str = "glint.extensions.signOut";
/// "Extensions: Show Reviews".
pub const SHOW_REVIEWS_COMMAND: &str = "glint.extensions.showReviews";
/// What the sign-in says before anything is approved (the spec's words).
pub const SIGN_IN_WORDS: &str = en!(
    "This sign-in is for the extension store only, apart from GitHub Actions. GitHub gives \
     Glint a token that can only read your public profile. Glint sends it once to \
     extensions.tryglint.dev, which reads your login and discards it."
);

/// Width of the cards (the GitHub sign-in's).
const WIDTH: f32 = 440.;

/// What a sign-in was asked for, done once signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// The sign-in alone.
    Nothing,
    /// The editor of the extension's review, with the stars and text typed so far.
    Write(String, Option<(u8, String)>),
    /// The report of this review.
    Report(String),
}

/// What a dialog ended with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreDialogEvent {
    /// Esc, Cancel, or done with nothing to say.
    Closed,
    /// Signed in, with the store's session.
    SignedIn(Session),
    /// Its sign-in was over: sign in again, then go on.
    SignIn(After),
    /// Done, and this says so.
    Done(String),
}

/// How far a sign-in is.
enum Stage {
    /// GitHub is asked for a code.
    Asking,
    /// The person types it on GitHub's page.
    Waiting(DeviceCode),
    /// Approved: the store is given GitHub's token.
    Opening(String),
    /// It needs another code; why.
    Over(String),
}

/// The review an editor starts from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    /// None: it is the account's first.
    Not,
    /// One that everyone sees.
    Shown,
    /// One that the store's team hid.
    Hidden,
}

impl Written {
    fn of(review: Option<&Review>) -> Self {
        match review {
            None => Written::Not,
            Some(review) if review.hidden => Written::Hidden,
            Some(_) => Written::Shown,
        }
    }
}

/// What the dialog is for.
enum Body {
    SignIn {
        stage: Stage,
    },
    Write {
        extension: String,
        name: String,
        stars: u8,
        text: Entity<TextareaState>,
        written: Written,
        _typed: Subscription,
    },
    Report {
        review: String,
        /// Who wrote it, when it is among the reviews read.
        login: Option<String>,
        reason: Option<Reason>,
    },
    Delete {
        extension: String,
        name: String,
        /// The store's team hid it: no other can be posted in its place.
        hidden: bool,
    },
}

/// A dialog of the store's. See the [module docs](self).
pub struct StoreDialog {
    store: Store,
    body: Body,
    error: Option<Error>,
    asking: Option<Task<()>>,
    focus: FocusHandle,
}

impl EventEmitter<StoreDialogEvent> for StoreDialog {}

impl Focusable for StoreDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl StoreDialog {
    fn new(store: Store, body: Body, cx: &mut Context<Self>) -> Self {
        Self {
            store,
            body,
            error: None,
            asking: None,
            focus: cx.focus_handle(),
        }
    }

    /// The sign-in, which asks GitHub for a code at once.
    fn sign_in(store: Store, cx: &mut Context<Self>) -> Self {
        let stage = Stage::Asking;
        let mut this = Self::new(store, Body::SignIn { stage }, cx);
        this.ask_code(cx);
        this
    }

    /// The editor of the account's review of `extension`, called `name`.
    fn write(
        store: Store,
        extension: String,
        name: String,
        (stars, text): (u8, String),
        written: Written,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = glint_ui::locale(cx);
        let state = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder(tr!(locale, "What is it like to use? (optional)"));
            state.set_value(text, window, cx);
            state
        });
        let typed = cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                // What was refused for good stays said; the rest was about the old text.
                if !this.refused() {
                    this.error = None;
                }
                cx.notify();
            }
        });
        let body = Body::Write {
            extension,
            name,
            stars,
            text: state,
            written,
            _typed: typed,
        };
        Self::new(store, body, cx)
    }

    /// Which dialog it is, for tests.
    pub fn kind(&self) -> &'static str {
        match self.body {
            Body::SignIn { .. } => "sign-in",
            Body::Write { .. } => "write",
            Body::Report { .. } => "report",
            Body::Delete { .. } => "delete",
        }
    }

    /// The code to type on GitHub, once GitHub gave one.
    pub fn code(&self) -> Option<&str> {
        match &self.body {
            Body::SignIn {
                stage: Stage::Waiting(code),
            } => Some(&code.user_code),
            _ => None,
        }
    }

    /// The stars chosen in the editor.
    pub fn stars(&self) -> u8 {
        match self.body {
            Body::Write { stars, .. } => stars,
            _ => 0,
        }
    }

    /// Chooses `count` stars.
    pub fn set_stars(&mut self, count: u8, cx: &mut Context<Self>) {
        if let Body::Write { stars, .. } = &mut self.body {
            *stars = count.min(5);
            cx.notify();
        }
    }

    /// Types `written` over the text (what a paste does).
    pub fn set_text(&mut self, written: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Write { text, .. } = &self.body {
            text.update(cx, |text, cx| {
                text.set_value(written.to_owned(), window, cx)
            });
        }
    }

    /// Chooses why the review is reported.
    pub fn set_reason(&mut self, why: Reason, cx: &mut Context<Self>) {
        if let Body::Report { reason, .. } = &mut self.body {
            *reason = Some(why);
            cx.notify();
        }
    }

    /// What the dialog says under its title.
    pub fn description(&self, locale: Locale) -> &'static str {
        match &self.body {
            Body::SignIn { .. } => glint_l10n::translate(locale, SIGN_IN_WORDS),
            Body::Write {
                written: Written::Hidden,
                ..
            } => tr!(locale, "The store's team hid this review. Only you see it."),
            Body::Write { .. } => tr!(locale, "Everyone sees it with your GitHub login."),
            Body::Report { .. } => tr!(
                locale,
                "The store's team looks at it. Your login goes with the report, and only the \
                 team sees it."
            ),
            Body::Delete { hidden: true, .. } => tr!(
                locale,
                "Its stars and text go from the store. The store's team hid it, so you cannot \
                 post another in its place."
            ),
            Body::Delete { .. } => tr!(locale, "Its stars and text go from the store."),
        }
    }

    /// What went wrong, as the dialog says it.
    pub fn problem(&self, locale: Locale) -> Option<String> {
        if let Body::SignIn {
            stage: Stage::Over(why),
        } = &self.body
        {
            return Some(why.clone());
        }
        self.error
            .as_ref()
            .map(|error| shared::error_text(error, locale))
    }

    /// Whether asking again may help: Try Again is there.
    pub fn may_try_again(&self) -> bool {
        match &self.body {
            Body::SignIn {
                stage: Stage::Over(_),
            } => true,
            // It goes on asking by itself while the code holds.
            Body::SignIn {
                stage: Stage::Waiting(_),
            } => false,
            _ => self.error.as_ref().is_some_and(Error::may_pass),
        }
    }

    /// Whether the store refused for good: the same again is refused again.
    fn refused(&self) -> bool {
        matches!(
            self.error,
            Some(Error::Refused(_) | Error::Gone { .. } | Error::Reported { .. })
        )
    }

    /// How many characters the text may still have.
    fn left(&self, cx: &App) -> isize {
        let used = match &self.body {
            Body::Write { text, .. } => text.read(cx).value().trim().chars().count(),
            _ => 0,
        };
        signed_diff(MAX_TEXT, used)
    }

    /// Whether the dialog's own action can be pressed.
    pub fn can_submit(&self, cx: &App) -> bool {
        let ready = match &self.body {
            Body::SignIn { stage } => matches!(stage, Stage::Waiting(_)),
            Body::Write { stars, .. } => *stars > 0 && self.left(cx) >= 0,
            Body::Report { reason, .. } => reason.is_some(),
            Body::Delete { .. } => true,
        };
        ready && self.asking_allows() && !self.refused()
    }

    /// A sign-in asks all the time; the others ask once they are submitted.
    fn asking_allows(&self) -> bool {
        self.asking.is_none() || matches!(self.body, Body::SignIn { .. })
    }

    /// Esc or Cancel. A request already sent goes on, and what it changed still shows.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.emit(StoreDialogEvent::Closed);
    }

    /// Try Again.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        if !self.may_try_again() {
            return;
        }
        match &self.body {
            Body::SignIn {
                stage: Stage::Opening(token),
            } => self.open_session(token.clone(), cx),
            Body::SignIn { .. } => self.ask_code(cx),
            _ => self.submit(cx),
        }
    }

    /// The dialog's own action: Copy and Open GitHub, Post, Report, Delete.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if !self.can_submit(cx) {
            return;
        }
        if let Body::SignIn {
            stage: Stage::Waiting(code),
        } = &self.body
        {
            cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone()));
            if let Some(app) = &self.store.sign_in {
                cx.open_url(&app.page());
            }
            return;
        }
        let Some(session) = shared::session(cx).cloned() else {
            self.error = Some(Error::SignedOut);
            cx.notify();
            return;
        };
        self.error = None;
        let store = self.store.clone();
        match &self.body {
            Body::SignIn { .. } => {}
            Body::Write {
                extension,
                stars,
                text,
                ..
            } => {
                let (extension, stars) = (extension.clone(), *stars);
                let text = text.read(cx).value().trim().to_string();
                let about = extension.clone();
                self.ask(
                    move || reviews::write(&store, &extension, stars, &text, &session),
                    move |review, cx| shared::wrote(&about, review, cx),
                    |cx| cx.emit(StoreDialogEvent::Closed),
                    cx,
                );
            }
            Body::Report { review, reason, .. } => {
                let Some(reason) = *reason else { return };
                let review = review.clone();
                self.ask(
                    move || reviews::report(&store, &review, reason, &session),
                    |(), _| {},
                    |cx| {
                        let locale = glint_ui::locale(cx);
                        cx.emit(StoreDialogEvent::Done(
                            tr!(
                                locale,
                                "Reported. The store's team looks at reports by hand."
                            )
                            .into(),
                        ));
                    },
                    cx,
                );
            }
            Body::Delete { extension, .. } => {
                let extension = extension.clone();
                let about = extension.clone();
                self.ask(
                    move || reviews::delete(&store, &extension, &session),
                    move |(), cx| shared::deleted(&about, cx),
                    |cx| cx.emit(StoreDialogEvent::Closed),
                    cx,
                );
            }
        }
    }

    /// Asks the store off the UI thread. What it did is `landed`, whether or not the dialog
    /// is still open; then the open dialog is `done`. An error stays in the dialog.
    fn ask<T: Send + 'static>(
        &mut self,
        ask: impl FnOnce() -> Result<T, Error> + Send + 'static,
        landed: impl FnOnce(T, &mut App) + 'static,
        done: impl FnOnce(&mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let answer = cx.background_spawn(async move { ask() });
        let (told, hears) = futures_channel::oneshot::channel();
        // Apart from the dialog: a request that was sent cannot be taken back, so what it
        // did is kept even when the dialog was closed meanwhile.
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            let result = cx.update(|cx| match answer {
                Ok(answer) => {
                    landed(answer, cx);
                    Ok(())
                }
                Err(error) => {
                    if matches!(error, Error::SignedOut) {
                        shared::session_over(cx);
                    }
                    Err(error)
                }
            });
            // Nobody hears it once the dialog is closed.
            told.send(result).ok();
        })
        .detach();
        self.asking = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let Ok(result) = hears.await else { return };
            this.update(cx, |this, cx| {
                this.asking = None;
                match result {
                    Ok(()) => done(cx),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    // ----- the sign-in -----

    fn set_stage(&mut self, now: Stage, cx: &mut Context<Self>) {
        if let Body::SignIn { stage } = &mut self.body {
            *stage = now;
        }
        cx.notify();
    }

    fn ask_code(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.store.sign_in.clone() else {
            return;
        };
        self.error = None;
        self.set_stage(Stage::Asking, cx);
        let answer = cx.background_spawn(async move { reviews::start_sign_in(&app) });
        self.asking = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(code) => this.wait_for_approval(code, cx),
                Err(why) => {
                    let why = shared::error_text(&why, glint_ui::locale(cx));
                    this.set_stage(Stage::Over(why), cx);
                }
            })
            .ok();
        }));
    }

    /// Asks GitHub every so often whether the person approved `code`, as long as it holds.
    fn wait_for_approval(&mut self, code: DeviceCode, cx: &mut Context<Self>) {
        let Some(app) = self.store.sign_in.clone() else {
            return;
        };
        self.set_stage(Stage::Waiting(code.clone()), cx);
        self.asking = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let mut interval = code.interval;
            let mut waited = Duration::ZERO;
            loop {
                cx.background_executor().timer(interval).await;
                waited += interval;
                let (asked, typed) = (app.clone(), code.clone());
                let answer = cx
                    .background_spawn(async move { reviews::poll_sign_in(&asked, &typed) })
                    .await;
                let goes_on = this.update(cx, |this, cx| {
                    let locale = glint_ui::locale(cx);
                    let over = |why: &str| Stage::Over(why.to_owned());
                    let expired = over(tr!(locale, "The code is too old. Get a new one."));
                    this.error = None;
                    match answer {
                        Ok(Poll::Approved(token)) => {
                            this.open_session(token, cx);
                            return false;
                        }
                        Ok(Poll::Slower(wait)) => interval = wait,
                        Ok(Poll::Pending) => {}
                        Ok(Poll::Denied) => {
                            this.set_stage(over(tr!(locale, "GitHub was told no.")), cx);
                            return false;
                        }
                        Ok(Poll::Expired) => {
                            this.set_stage(expired, cx);
                            return false;
                        }
                        // The network may come back while the code holds.
                        Err(why) if why.may_pass() => this.error = Some(why),
                        Err(why) => {
                            this.set_stage(Stage::Over(shared::error_text(&why, locale)), cx);
                            return false;
                        }
                    }
                    cx.notify();
                    if waited >= code.expires {
                        this.error = None;
                        this.set_stage(expired, cx);
                        return false;
                    }
                    true
                });
                if !goes_on.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    /// Exchanges GitHub's token for the store's session.
    fn open_session(&mut self, token: String, cx: &mut Context<Self>) {
        self.error = None;
        self.set_stage(Stage::Opening(token.clone()), cx);
        let store = self.store.clone();
        let answer = cx.background_spawn(async move { reviews::open_session(&store, &token) });
        self.asking = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(session) => cx.emit(StoreDialogEvent::SignedIn(session)),
                    // The token is still good: Try Again sends it once more.
                    Err(why) if why.may_pass() => this.error = Some(why),
                    Err(why) => {
                        let why = shared::error_text(&why, glint_ui::locale(cx));
                        this.set_stage(Stage::Over(why), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    // ----- drawing -----

    fn render_sign_in(&self, stage: &Stage, cx: &App) -> AnyElement {
        let t = glint_theme::theme(cx);
        let locale = glint_ui::locale(cx);
        let said = |text: &'static str| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(text)
        };
        match stage {
            Stage::Asking => said(tr!(locale, "Asking GitHub for a code…")).into_any_element(),
            Stage::Waiting(code) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .debug_selector(|| "store-sign-in-code".into())
                        .font_family(t.font.code_family.clone())
                        .text_size(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text.primary)
                        .child(code.user_code.clone()),
                )
                .child(said(tr!(
                    locale,
                    "Type this code on GitHub's page. Glint waits here for your approval."
                )))
                .into_any_element(),
            // It failed, and the dialog says why.
            Stage::Opening(_) if self.error.is_some() => div().into_any_element(),
            Stage::Opening(_) => {
                said(tr!(locale, "Signing in to the extension store…")).into_any_element()
            }
            Stage::Over(_) => div().into_any_element(),
        }
    }

    fn render_editor(
        &self,
        stars: u8,
        text: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let left = self.left(cx);
        let count = if left < 0 {
            trn!(
                locale,
                left.unsigned_abs(),
                "{n} character too many",
                "{n} characters too many"
            )
        } else {
            trn!(
                locale,
                left.unsigned_abs(),
                "{n} character left",
                "{n} characters left"
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().debug_selector(|| "store-review-stars".into()).child(
                        Rating::new("store-review-stars", stars).on_click(cx.listener(
                            |this, clicked: &u8, window, cx| {
                                this.set_stars(*clicked, cx);
                                window.focus(&this.focus, cx);
                            },
                        )),
                    ))
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(tr!(locale, "Click a star, or press 1 to 5")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(Textarea::new(text).disabled(self.asking.is_some()))
                    .child(
                        div()
                            .debug_selector(|| "store-review-left".into())
                            .text_size(t.font.ui_size_sm)
                            .text_color(if left < 0 {
                                t.status.error
                            } else {
                                t.text.muted
                            })
                            .child(count),
                    ),
            )
            .into_any_element()
    }

    fn render_reasons(&self, chosen: Option<Reason>, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(Reason::ALL.map(|reason| {
                let (id, label) = match reason {
                    Reason::Spam => ("store-report-spam", tr!(locale, "Spam or advertising")),
                    Reason::Abuse => (
                        "store-report-abuse",
                        tr!(locale, "Abuse: insults, threats or private data"),
                    ),
                    Reason::OffTopic => (
                        "store-report-off-topic",
                        tr!(locale, "Not about the extension"),
                    ),
                };
                RadioGroupItem::new(id)
                    .label(label)
                    .checked(chosen == Some(reason))
                    .on_change(
                        cx.listener(move |this, _: &bool, _, cx| this.set_reason(reason, cx)),
                    )
            }))
            .into_any_element()
    }
}

impl Render for StoreDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let (title, description, body, action): (String, String, Option<AnyElement>, _) =
            match &self.body {
                Body::SignIn { stage } => (
                    tr!(locale, "Sign In to Extension Store").into(),
                    self.description(locale).into(),
                    Some(self.render_sign_in(stage, cx)),
                    tr!(locale, "Copy and Open GitHub"),
                ),
                Body::Write {
                    name,
                    stars,
                    text,
                    written,
                    ..
                } => (
                    if *written == Written::Not {
                        tr!(locale, "Review {name}", name = name)
                    } else {
                        tr!(locale, "Edit Your Review of {name}", name = name)
                    },
                    self.description(locale).into(),
                    Some(self.render_editor(*stars, text, cx)),
                    tr!(locale, "Post"),
                ),
                Body::Report { login, reason, .. } => (
                    match login {
                        Some(login) => {
                            tr!(locale, "Report the Review by {login}", login = login)
                        }
                        None => tr!(locale, "Report the Review").into(),
                    },
                    self.description(locale).into(),
                    Some(self.render_reasons(*reason, cx)),
                    tr!(locale, "Report"),
                ),
                Body::Delete { name, .. } => (
                    tr!(locale, "Delete your review of {name}?", name = name),
                    self.description(locale).into(),
                    None,
                    tr!(locale, "Delete"),
                ),
            };
        let problem = self.problem(locale).map(|problem| {
            div()
                .debug_selector(|| "store-dialog-problem".into())
                .flex()
                .gap(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.status.error)
                .child(div().flex_none().pt(px(2.)).child(glint_ui::icon(
                    glint_ui::IconName::CircleAlert,
                    px(12.),
                    t.status.error,
                )))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .child(SharedString::from(problem)),
                )
        });
        let busy = !self.asking_allows();
        let deletes = matches!(self.body, Body::Delete { .. });
        let (name, button) = if matches!(self.error, Some(Error::SignedOut)) {
            // What was typed goes with it, and comes back once signed in.
            (
                "store-dialog-sign-in",
                Button::new("store-dialog-sign-in")
                    .primary()
                    .label(tr!(locale, "Sign In"))
                    .on_click(cx.listener(|this, _, _, cx| this.sign_in_again(cx))),
            )
        } else if self.may_try_again() {
            (
                "store-dialog-retry",
                Button::new("store-dialog-retry")
                    .primary()
                    .label(tr!(locale, "Try Again"))
                    .on_click(cx.listener(|this, _, _, cx| this.try_again(cx))),
            )
        } else {
            (
                "store-dialog-submit",
                Button::new("store-dialog-submit")
                    .outline()
                    .map(|this| {
                        if deletes {
                            this.danger()
                        } else {
                            this.primary()
                        }
                    })
                    .label(action)
                    .loading(busy)
                    .disabled(!self.can_submit(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            )
        };
        DialogCard::new("store-dialog", px(WIDTH))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            // ⌘↵ posts, and adds no line to the text.
            .capture_action(cx.listener(|this, action: &kit_input::Enter, _, cx| {
                if action.secondary {
                    this.submit(cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // In the text box they are what is typed.
                if !this.focus.is_focused(window) || event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    key @ ("1" | "2" | "3" | "4" | "5") => {
                        this.set_stars(key.parse().unwrap_or_default(), cx)
                    }
                    "enter" => {
                        if this.may_try_again() {
                            this.try_again(cx)
                        } else {
                            this.submit(cx)
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .map(|card| {
                if deletes {
                    card.asks()
                } else {
                    card.on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
                }
            })
            .title(title)
            .description(description)
            .children(body)
            .when_some(problem, |this, problem| this.notice(problem))
            .button(
                Button::new("store-dialog-cancel")
                    .outline()
                    .label(tr!(locale, "Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(div().debug_selector(move || name.into()).child(button))
    }
}

impl StoreDialog {
    /// Sign In, once the session was found over: what was being done goes on after it.
    pub fn sign_in_again(&mut self, cx: &mut Context<Self>) {
        let after = match &self.body {
            Body::Write {
                extension,
                stars,
                text,
                ..
            } => After::Write(
                extension.clone(),
                Some((*stars, text.read(cx).value().to_string())),
            ),
            Body::Report { review, .. } => After::Report(review.clone()),
            Body::SignIn { .. } | Body::Delete { .. } => After::Nothing,
        };
        cx.emit(StoreDialogEvent::SignIn(after));
    }
}

/// The open dialog.
pub(super) struct StoreDialogState {
    dialog: Entity<StoreDialog>,
    /// What a sign-in goes on with.
    after: After,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

impl Workspace {
    /// The open dialog of the store's sign-in and reviews.
    pub fn store_dialog(&self) -> Option<&Entity<StoreDialog>> {
        self.popups.store_dialog.as_ref().map(|state| &state.dialog)
    }

    /// Runs the review command `command` with the extension or, for Report, the review
    /// `id`. Returns whether it is one.
    pub(super) fn run_review_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            SIGN_IN_COMMAND => self.sign_in_to_store(window, cx),
            SIGN_OUT_COMMAND => self.sign_out_of_store(window, cx),
            REPORT_REVIEW_COMMAND => {
                if let Some(review) = id {
                    self.report_review(review.to_owned(), window, cx);
                }
            }
            RETRY_REVIEW_COMMAND => {
                if let Some(dialog) = self.store_dialog().cloned() {
                    dialog.update(cx, |dialog, cx| dialog.try_again(cx));
                } else if let Some(id) = id
                    .map(str::to_owned)
                    .or_else(|| self.extension_in_front(cx))
                {
                    shared::load(&id, |_, _| {}, cx);
                }
            }
            MORE_REVIEWS_COMMAND => {
                if let Some(id) = id
                    .map(str::to_owned)
                    .or_else(|| self.extension_in_front(cx))
                {
                    shared::load_more(&id, cx);
                }
            }
            WRITE_REVIEW_COMMAND | SHOW_REVIEWS_COMMAND | DELETE_REVIEW_COMMAND => {
                let Some(id) = id
                    .map(str::to_owned)
                    .or_else(|| self.extension_in_front(cx))
                else {
                    self.show_store(None, window, cx);
                    return true;
                };
                if !Self::in_store(&id, cx) {
                    let locale = glint_ui::locale(cx);
                    let name = Self::store_name(&id, cx);
                    let said = tr!(
                        locale,
                        "{name} is not in the extension store, so it has no reviews",
                        name = name
                    );
                    self.notify(Notification::info(said), cx);
                    return true;
                }
                match command {
                    WRITE_REVIEW_COMMAND => self.write_review(id, None, window, cx),
                    SHOW_REVIEWS_COMMAND => self.show_reviews(&id, window, cx),
                    _ => self.delete_review(id, window, cx),
                }
            }
            _ => return false,
        }
        true
    }

    /// The Glint extension whose page is in front, else the one selected in the Extensions
    /// view.
    fn extension_in_front(&self, cx: &App) -> Option<String> {
        let front = self.active_item(cx).map(|item| item.item_id());
        let page = self
            .extension_pages(cx)
            .into_iter()
            .find(|page| Some(page.entity_id()) == front);
        if let Some(page) = page {
            return match page.read(cx).extension() {
                ExtensionRef::Glint(id) => Some(id.clone()),
                _ => None,
            };
        }
        let view = self.extensions_view(cx)?;
        let row = view.read(cx).content().selected_store()?;
        Some(row.id.clone())
    }

    /// Calls `then` with the store's session, in this window.
    fn with_store_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<Session>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let here = self.here(window, cx);
        shared::with_session(
            move |session, cx| {
                here(
                    Box::new(move |ws, window, cx| then(ws, session, window, cx)),
                    cx,
                )
            },
            cx,
        );
    }

    /// What does something in this window later, from the app: never inside an update under
    /// way, and not at all once the window is closed.
    fn here(&self, window: &Window, cx: &Context<Self>) -> impl FnOnce(InWindow, &mut App) + use<> {
        let handle = window.window_handle();
        let this = cx.entity().downgrade();
        move |then, cx| {
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| then(this, window, cx)).ok();
                    })
                    .ok();
            });
        }
    }

    /// "Sign In to Extension Store".
    fn sign_in_to_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_store_session(window, cx, |this, session, window, cx| match session {
            Some(session) => {
                let locale = glint_ui::locale(cx);
                this.notify(
                    Notification::info(tr!(
                        locale,
                        "You are signed in to the extension store as {login}",
                        login = session.login
                    ))
                    .action(tr!(locale, "Sign Out"), SIGN_OUT_COMMAND),
                    cx,
                );
            }
            None => this.open_store_sign_in(After::Nothing, window, cx),
        });
    }

    fn sign_out_of_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_store_session(window, cx, |this, session, _, cx| {
            let locale = glint_ui::locale(cx);
            let said = if session.is_some() {
                shared::sign_out(cx);
                tr!(locale, "Signed out of the extension store")
            } else {
                tr!(locale, "You are not signed in to the extension store")
            };
            this.notify(Notification::info(said), cx);
        });
    }

    /// The sign-in dialog; `after`: what goes on once signed in.
    fn open_store_sign_in(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let store = shop::state(cx).store.clone();
        if store.sign_in.is_none() {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::info(tr!(
                    locale,
                    "This build of Glint cannot sign in to the extension store."
                )),
                cx,
            );
            return;
        }
        let dialog = cx.new(|cx| StoreDialog::sign_in(store, cx));
        self.open_store_dialog(dialog, after, window, cx);
    }

    fn open_store_dialog(
        &mut self,
        dialog: Entity<StoreDialog>,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_store_dialog(window, cx);
        self.close_popup(window, cx);
        let return_focus = window.focused(cx);
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |this, _, event: &StoreDialogEvent, window, cx| {
                this.store_dialog_ended(event.clone(), window, cx)
            },
        );
        window.focus(&dialog.focus_handle(cx), cx);
        self.popups.store_dialog = Some(StoreDialogState {
            dialog,
            after,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the store's dialog, giving the keyboard back. Returns whether one was open.
    pub(super) fn close_store_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.popups.store_dialog.take() else {
            return false;
        };
        if let Some(handle) = state.return_focus {
            window.focus(&handle, cx);
        }
        cx.notify();
        true
    }

    fn store_dialog_ended(
        &mut self,
        event: StoreDialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let after = self
            .popups
            .store_dialog
            .as_ref()
            .map(|state| state.after.clone());
        self.close_store_dialog(window, cx);
        let locale = glint_ui::locale(cx);
        match event {
            StoreDialogEvent::Closed => {}
            StoreDialogEvent::Done(said) => self.notify(Notification::success(said), cx),
            StoreDialogEvent::SignIn(after) => self.open_store_sign_in(after, window, cx),
            StoreDialogEvent::SignedIn(session) => {
                let login = session.login.clone();
                shared::signed_in(session, cx);
                match after.unwrap_or(After::Nothing) {
                    After::Nothing => self.notify(
                        Notification::success(tr!(
                            locale,
                            "Signed in to the extension store as {login}",
                            login = login
                        )),
                        cx,
                    ),
                    After::Write(id, draft) => self.write_review(id, draft, window, cx),
                    After::Report(review) => self.report_review(review, window, cx),
                }
            }
        }
    }

    /// Whether the store has the extension `id`; also while its list was not read yet.
    fn in_store(id: &str, cx: &App) -> bool {
        shop::peek(cx)
            .and_then(|state| state.lookup.as_ref()?.index.as_ref())
            .is_none_or(|index| index.entry(id).is_some())
    }

    /// The name of the extension `id`, as the store lists it.
    fn store_name(id: &str, cx: &App) -> String {
        shop::peek(cx)
            .and_then(|state| state.lookup.as_ref()?.index.as_ref()?.entry(id))
            .map_or_else(
                || super::extension_commands::extension_name(id, cx),
                |entry| entry.name().to_owned(),
            )
    }

    /// The extension's page, on its reviews.
    fn show_reviews(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_extension_page(ExtensionRef::Glint(id.to_owned()), false, window, cx);
        self.store_tab_opened(false, cx);
        for page in self.extension_pages(cx) {
            page.update(cx, |page: &mut ExtensionPage, cx| {
                if *page.extension() == ExtensionRef::Glint(id.to_owned()) {
                    page.set_tab(PageTab::Reviews, cx);
                }
            });
        }
        let state = shop::state(cx);
        if state.store.sign_in.is_some() || state.stats.is_some() {
            return;
        }
        // No sign of reviews, so no tab for them: the store itself says whether it has any.
        let here = self.here(window, cx);
        shared::load(
            id,
            move |answer, cx| {
                let Err(why) = answer else { return };
                here(
                    Box::new(move |this, _, cx| {
                        let locale = glint_ui::locale(cx);
                        let said = match why {
                            Error::Unreachable { .. } => shared::error_text(&why, locale),
                            _ => tr!(locale, "The extension store has no reviews yet").into(),
                        };
                        this.notify(Notification::info(said), cx);
                    }),
                    cx,
                )
            },
            cx,
        );
    }

    /// Asks the store about the account's review of `extension`, then goes on with it (`None`:
    /// it wrote none). Signed out: the sign-in first, then `after`.
    fn with_your_review(
        &mut self,
        extension: String,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, You, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.with_store_session(window, cx, move |this, session, window, cx| {
            if session.is_none() {
                return this.open_store_sign_in(after, window, cx);
            }
            let here = this.here(window, cx);
            let about = extension.clone();
            shared::load(
                &extension,
                move |answer, cx| {
                    here(
                        Box::new(move |this, window, cx| {
                            if let Err(why) = answer {
                                // What was typed before the sign-in stays, with the reason.
                                if let After::Write(id, Some(typed)) = after {
                                    let not = Written::Not;
                                    return this.open_editor(id, typed, not, Some(why), window, cx);
                                }
                                let locale = glint_ui::locale(cx);
                                let why = shared::error_text(&why, locale);
                                return this.notify(Notification::warning(why), cx);
                            }
                            let you = shared::read_of(&about, cx)
                                .and_then(|reviews| reviews.page.as_ref()?.you.clone());
                            match you {
                                Some(you) => then(this, you, window, cx),
                                // The store does not take the session any more.
                                None => this.open_store_sign_in(after, window, cx),
                            }
                        }),
                        cx,
                    )
                },
                cx,
            );
        });
    }

    /// Write a Review, or Edit Your Review: the editor, after the sign-in it needs, or why
    /// the account may not rate. `draft`: what was typed before a sign-in.
    fn write_review(
        &mut self,
        id: String,
        draft: Option<(u8, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let after = After::Write(id.clone(), draft.clone());
        self.with_your_review(
            id.clone(),
            after,
            window,
            cx,
            move |this, you, window, cx| {
                if let Some(refusal) = you.refused {
                    let why = shared::refusal_text(refusal, glint_ui::locale(cx));
                    return this.notify(Notification::info(why), cx);
                }
                let written = Written::of(you.review.as_ref());
                let typed = draft
                    .or_else(|| you.review.map(|review| (review.stars, review.text)))
                    .unwrap_or_default();
                this.open_editor(id, typed, written, None, window, cx);
            },
        );
    }

    /// The editor of the review of `id`, with the stars and text `typed`; `error`: what
    /// already went wrong with it.
    fn open_editor(
        &mut self,
        id: String,
        typed: (u8, String),
        written: Written,
        error: Option<Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = shop::state(cx).store.clone();
        let name = Self::store_name(&id, cx);
        let dialog = cx.new(|cx| {
            let mut dialog = StoreDialog::write(store, id, name, typed, written, window, cx);
            dialog.error = error;
            dialog
        });
        self.open_store_dialog(dialog, After::Nothing, window, cx);
    }

    /// Delete Your Review: asks first.
    fn delete_review(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_your_review(
            id.clone(),
            After::Nothing,
            window,
            cx,
            move |this, you, window, cx| {
                let name = Self::store_name(&id, cx);
                let Some(review) = you.review else {
                    let locale = glint_ui::locale(cx);
                    let said = tr!(locale, "You have no review of {name}", name = name);
                    return this.notify(Notification::info(said), cx);
                };
                let store = shop::state(cx).store.clone();
                let body = Body::Delete {
                    extension: id,
                    name,
                    hidden: review.hidden,
                };
                let dialog = cx.new(|cx| StoreDialog::new(store, body, cx));
                this.open_store_dialog(dialog, After::Nothing, window, cx);
            },
        );
    }

    /// Report, on the review `id`: asks why.
    fn report_review(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_store_session(window, cx, move |this, session, window, cx| {
            if session.is_none() {
                return this.open_store_sign_in(After::Report(id), window, cx);
            }
            let store = shop::state(cx).store.clone();
            let body = Body::Report {
                login: shared::review_of(&id, cx).map(|review| review.login.clone()),
                review: id,
                reason: None,
            };
            let dialog = cx.new(|cx| StoreDialog::new(store, body, cx));
            this.open_store_dialog(dialog, After::Nothing, window, cx);
        });
    }
}

/// Something to do in a workspace's window.
type InWindow = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
