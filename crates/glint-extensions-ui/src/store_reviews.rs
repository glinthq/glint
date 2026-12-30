//! Reviews of the store's extensions in the app: the store's sign-in, and the reviews read so far,
//! shared by every window ([`ReviewsState`]). An extension's page draws them
//! (`items/extension_page.rs`); the dialogs that sign in, write, report and delete are
//! `workspace/store_reviews.rs`.
//!
//! The session is the store's own, kept in the system keychain under [`KEYCHAIN_ITEM`]. The
//! keychain is read when reviews are first shown or a command needs the sign-in, never
//! before. The GitHub CLI's token and GitHub Actions' live elsewhere and never come here.

use std::collections::BTreeMap;

use glint_extensions::store::reviews::{self, Error, Page, Refusal, Review, Session};
use glint_l10n::{Locale, tr};
use gpui_kit::{App, AppContext as _, Global};

use crate::extensions_store as shop;

/// "Extensions: Sign In to Extension Store".
pub const SIGN_IN_COMMAND: &str = "glint.extensions.signIn";

/// "Extensions: Write a Review".
pub const WRITE_REVIEW_COMMAND: &str = "glint.extensions.writeReview";

/// "Extensions: Delete Your Review".
pub const DELETE_REVIEW_COMMAND: &str = "glint.extensions.deleteReview";

/// Report, on a review (hidden from ⇧⌘P).
pub const REPORT_REVIEW_COMMAND: &str = "glint.extensions.reportReview";

/// Try Again, in the review's editor (hidden from ⇧⌘P).
pub const RETRY_REVIEW_COMMAND: &str = "glint.extensions.retryReview";

/// Show More, under an extension's reviews.
pub const MORE_REVIEWS_COMMAND: &str = "glint.extensions.moreReviews";
use glint_base::github::keychain;
use glint_base::notifications::Notification;

/// The keychain item the store's session is kept under.
pub const KEYCHAIN_ITEM: &str = "glint-extension-store://session";

/// What waits for something to be read.
type Then<T> = Box<dyn FnOnce(T, &mut App)>;

/// The store's sign-in on this computer.
#[derive(Default)]
enum Kept {
    /// The keychain was not asked yet.
    #[default]
    Unread,
    /// It is being asked; who waits for the answer.
    Reading(Vec<Then<Option<Session>>>),
    /// Nobody is signed in.
    Out,
    /// Signed in.
    In(Session),
}

/// The reviews of one extension, as read so far.
#[derive(Default)]
pub struct Reviews {
    /// The reviews, every page read so far in one; `None`: none was read yet.
    pub page: Option<Page>,
    /// The store is being asked.
    pub loading: bool,
    /// Why the last question had no answer.
    pub error: Option<Error>,
    /// Which question the answer awaited is of: an earlier one's is dropped.
    serial: u64,
    /// Who waits for the first page.
    waiting: Vec<Then<Result<(), Error>>>,
}

/// The store's sign-in and reviews (a GPUI global).
#[derive(Default)]
pub struct ReviewsState {
    kept: Kept,
    read: BTreeMap<String, Reviews>,
    next_serial: u64,
}

impl Global for ReviewsState {}

fn state(cx: &mut App) -> &mut ReviewsState {
    cx.default_global::<ReviewsState>()
}

/// What was read of `extension`'s reviews.
pub fn read_of<'a>(extension: &str, cx: &'a App) -> Option<&'a Reviews> {
    cx.try_global::<ReviewsState>()?.read.get(extension)
}

/// The review `id` among those read.
pub fn review_of<'a>(id: &str, cx: &'a App) -> Option<&'a Review> {
    cx.try_global::<ReviewsState>()?
        .read
        .values()
        .filter_map(|reviews| reviews.page.as_ref())
        .flat_map(|page| &page.reviews)
        .find(|review| review.id == id)
}

/// Who is signed in to the store, once the keychain was read.
pub fn session(cx: &App) -> Option<&Session> {
    match &cx.try_global::<ReviewsState>()?.kept {
        Kept::In(session) => Some(session),
        _ => None,
    }
}

/// Calls `then` with the store's session, read from the keychain the first time.
pub fn with_session(then: impl FnOnce(Option<Session>, &mut App) + 'static, cx: &mut App) {
    match &mut state(cx).kept {
        Kept::In(session) => {
            let session = session.clone();
            return then(Some(session), cx);
        }
        Kept::Out => return then(None, cx),
        Kept::Reading(waiting) => return waiting.push(Box::new(then)),
        kept @ Kept::Unread => *kept = Kept::Reading(vec![Box::new(then)]),
    }
    let read = keychain(cx).read(KEYCHAIN_ITEM, cx);
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| {
            let session = match read {
                Ok(found) => found.and_then(|(login, token)| {
                    let token = String::from_utf8(token).ok()?;
                    Some(Session { login, token })
                }),
                Err(why) => {
                    log::warn!("could not read the extension store's sign-in: {why:#}");
                    None
                }
            };
            // Signed in or out meanwhile: that is what holds.
            let waiting = match std::mem::take(&mut state(cx).kept) {
                Kept::Reading(waiting) => {
                    state(cx).kept = session.map_or(Kept::Out, Kept::In);
                    waiting
                }
                kept => {
                    state(cx).kept = kept;
                    Vec::new()
                }
            };
            for then in waiting {
                let session = self::session(cx).cloned();
                then(session, cx);
            }
        });
    })
    .detach();
}

/// Takes the place of the session known, and gives those who waited for the keychain this
/// one instead.
fn replace(kept: Kept, cx: &mut App) {
    let before = std::mem::replace(&mut state(cx).kept, kept);
    if let Kept::Reading(waiting) = before {
        for then in waiting {
            let session = session(cx).cloned();
            then(session, cx);
        }
    }
}

/// Signed in: the session is kept in the keychain, and the reviews read are asked again, for
/// what the store says to the account.
pub fn signed_in(session: Session, cx: &mut App) {
    let written = keychain(cx).write(KEYCHAIN_ITEM, &session.login, session.token.as_bytes(), cx);
    replace(Kept::In(session), cx);
    cx.spawn(async move |cx| {
        if let Err(why) = written.await {
            cx.update(|cx| {
                let locale = glint_ui::locale(cx);
                say(
                    Notification::warning(tr!(
                        locale,
                        "The keychain did not keep the extension store's sign-in"
                    ))
                    .message(tr!(
                        locale,
                        "You are signed in until Glint quits: {why}",
                        why = format!("{why:#}")
                    )),
                    cx,
                );
            });
        }
    })
    .detach();
    read_again(cx);
}

/// Forgets the session, here and in the keychain, and what the store said to its account.
pub fn sign_out(cx: &mut App) {
    replace(Kept::Out, cx);
    let deleted = keychain(cx).delete(KEYCHAIN_ITEM, cx);
    cx.spawn(async move |cx| {
        if let Err(why) = deleted.await {
            cx.update(|cx| {
                let locale = glint_ui::locale(cx);
                say(
                    Notification::warning(tr!(
                        locale,
                        "The extension store's sign-in is still in the keychain"
                    ))
                    .message(format!("{why:#}")),
                    cx,
                );
            });
        }
    })
    .detach();
    for reviews in state(cx).read.values_mut() {
        if let Some(page) = &mut reviews.page {
            page.you = None;
        }
    }
    read_again(cx);
}

/// Has a window say `notification`: this state belongs to none.
fn say(notification: Notification, cx: &mut App) {
    shop::state(cx).notices.push(notification);
    shop::changed(cx);
}

fn read_again(cx: &mut App) {
    let read: Vec<String> = state(cx).read.keys().cloned().collect();
    for extension in read {
        load(&extension, |_, _| {}, cx);
    }
}

/// Reads the first page of `extension`'s reviews, then calls `then`. What was read before
/// stays until the answer is here.
pub fn load(
    extension: &str,
    then: impl FnOnce(Result<(), Error>, &mut App) + 'static,
    cx: &mut App,
) {
    let state = state(cx);
    state.next_serial += 1;
    let serial = state.next_serial;
    let reviews = state.read.entry(extension.to_string()).or_default();
    reviews.serial = serial;
    reviews.loading = true;
    reviews.waiting.push(Box::new(then));
    let extension = extension.to_string();
    with_session(
        move |session, cx| {
            let store = shop::state(cx).store.clone();
            let (asked, by) = (extension.clone(), session.clone());
            let read =
                cx.background_spawn(
                    async move { reviews::reviews(&store, &asked, None, by.as_ref()) },
                );
            cx.spawn(async move |cx| {
                let answer = read.await;
                cx.update(|cx| first_page(&extension, serial, session.is_some(), answer, cx));
            })
            .detach();
        },
        cx,
    );
}

/// The first page of `extension`'s reviews is here; `signed`: a session was sent.
fn first_page(
    extension: &str,
    serial: u64,
    signed: bool,
    answer: Result<Page, Error>,
    cx: &mut App,
) {
    let Some(reviews) = state(cx)
        .read
        .get_mut(extension)
        .filter(|reviews| reviews.serial == serial)
    else {
        return;
    };
    reviews.loading = false;
    let waiting = std::mem::take(&mut reviews.waiting);
    let result = match answer {
        Ok(page) => {
            let (rating, over) = (page.rating, signed && page.you.is_none());
            reviews.page = Some(page);
            reviews.error = None;
            shop::rated(extension, rating, cx);
            if over {
                sign_out(cx);
            }
            Ok(())
        }
        Err(why) => {
            reviews.error = Some(why.clone());
            Err(why)
        }
    };
    for then in waiting {
        then(result.clone(), cx);
    }
}

/// Show More: the next page of `extension`'s reviews, after the ones read.
pub fn load_more(extension: &str, cx: &mut App) {
    let state = state(cx);
    let serial = state.next_serial + 1;
    let Some(reviews) = state
        .read
        .get_mut(extension)
        .filter(|reviews| !reviews.loading)
    else {
        return;
    };
    let Some(before) = reviews.page.as_ref().and_then(|page| page.next.clone()) else {
        return;
    };
    state.next_serial = serial;
    reviews.serial = serial;
    reviews.loading = true;
    let store = shop::state(cx).store.clone();
    let extension = extension.to_string();
    let asked = extension.clone();
    let read =
        cx.background_spawn(async move { reviews::reviews(&store, &asked, Some(&before), None) });
    cx.spawn(async move |cx| {
        let answer = read.await;
        cx.update(|cx| {
            let Some(reviews) = self::state(cx)
                .read
                .get_mut(&extension)
                .filter(|reviews| reviews.serial == serial)
            else {
                return;
            };
            reviews.loading = false;
            match (answer, &mut reviews.page) {
                (Ok(more), Some(page)) => {
                    // One written meanwhile moves the pages: none is listed twice.
                    let known: Vec<String> = page.reviews.iter().map(|r| r.id.clone()).collect();
                    page.reviews.extend(
                        more.reviews
                            .into_iter()
                            .filter(|review| !known.contains(&review.id)),
                    );
                    page.next = more.next;
                    reviews.error = None;
                }
                (Ok(_), None) => {}
                (Err(why), _) => reviews.error = Some(why),
            }
        });
    })
    .detach();
}

/// The account's review of `extension` was written: it shows at once, and the store is
/// asked for the new average.
pub fn wrote(extension: &str, review: Review, cx: &mut App) {
    if let Some(page) = state(cx)
        .read
        .get_mut(extension)
        .and_then(|reviews| reviews.page.as_mut())
    {
        // The list has no hidden review, its author's own either.
        if !review.hidden {
            match page.reviews.iter_mut().find(|known| known.id == review.id) {
                Some(known) => *known = review.clone(),
                None => page.reviews.insert(0, review.clone()),
            }
        }
        if let Some(you) = &mut page.you {
            you.review = Some(review);
        }
    }
    load(extension, |_, _| {}, cx);
}

/// The account's review of `extension` was deleted.
pub fn deleted(extension: &str, cx: &mut App) {
    if let Some(page) = state(cx)
        .read
        .get_mut(extension)
        .and_then(|reviews| reviews.page.as_mut())
        && let Some(you) = &mut page.you
        && let Some(review) = you.review.take()
    {
        page.reviews.retain(|known| known.id != review.id);
    }
    load(extension, |_, _| {}, cx);
}

/// A request found the session over: it is forgotten.
pub fn session_over(cx: &mut App) {
    if session(cx).is_some() {
        sign_out(cx);
    }
}

/// Why the account may not rate, in the spec's words.
pub fn refusal_text(refusal: Refusal, locale: Locale) -> String {
    match refusal {
        Refusal::Publisher => {
            tr!(locale, "You publish this extension, so you cannot rate it.").into()
        }
        Refusal::Young { days } => glint_l10n::trn!(
            locale,
            days,
            "GitHub accounts can rate once they are 30 days old (yours: {n} day).",
            "GitHub accounts can rate once they are 30 days old (yours: {n} days)."
        ),
        Refusal::Hidden => tr!(
            locale,
            "The store's team hid your review of this extension, so you cannot post another."
        )
        .into(),
    }
}

/// An error in the interface's words.
pub fn error_text(error: &Error, locale: Locale) -> String {
    match error {
        Error::Unreachable { .. } | Error::Failed { .. } | Error::Unreadable { .. } => tr!(
            locale,
            "Glint could not reach the extension store: {why}.",
            why = error.to_string().trim_end_matches('.')
        ),
        Error::SignedOut => tr!(locale, "Your sign-in to the extension store is over.").into(),
        Error::Refused(refusal) => refusal_text(*refusal, locale),
        Error::Reported { .. } => tr!(locale, "You reported this review already.").into(),
        Error::Gone { .. } => tr!(locale, "The extension store does not have it any more.").into(),
        Error::Token => tr!(locale, "The extension store did not accept the sign-in.").into(),
        Error::Rejected { code, .. } => {
            tr!(locale, "The extension store refused: {why}.", why = code)
        }
    }
}

/// The stand-in's sign-in, for tests and screenshots: as if `session` were in the keychain.
#[doc(hidden)]
pub fn use_session(session: Option<Session>, cx: &mut App) {
    cx.set_global(ReviewsState {
        kept: session.map_or(Kept::Out, Kept::In),
        ..ReviewsState::default()
    });
}
