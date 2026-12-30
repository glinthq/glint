//! Install counts, ratings and reviews of the store's extensions, as the store's worker serves them
//! (`infra/extensions-worker/src/reviews/`).
//!
//! - [`stats`] reads every extension's installs and rating, for the lists.
//! - [`reviews`] reads one extension's reviews, and with a [`Session`] what the store says
//!   to its account: its own review, or why it may not rate.
//! - [`start_sign_in`] and [`poll_sign_in`] are GitHub's device flow with the store's own
//!   OAuth app ([`SignIn`]), which asks for no scopes; [`open_session`] exchanges the token
//!   it gives for a session of the store's, once.
//! - [`write`](fn@write), [`delete`] and [`report`] act for a signed-in account.
//!
//! None of this is signed: it is display data, and nothing is installed by it. The GitHub
//! CLI's token and GitHub Actions' never come here. Everything blocks: call it off the UI
//! thread.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::Store;
use crate::tools::{self, host_of};

/// The longest text of a review, in characters.
pub const MAX_TEXT: usize = 1000;
/// From how many ratings on a list shows their average: one rating is not an average.
pub const MIN_RATINGS: u64 = 3;
/// The largest answer read: far more than a page of the longest reviews.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;
/// How long the counts may take: the lists wait for them.
const STATS_TIMEOUT: Duration = Duration::from_secs(5);
/// How long any other request may take in all.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where the store's sign-in happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignIn {
    /// GitHub: `https://github.com`.
    pub github: String,
    /// The client id of the store's OAuth app.
    pub client_id: String,
}

impl SignIn {
    /// The page the person types the code on.
    pub fn page(&self) -> String {
        format!("{}/login/device", self.github)
    }
}

/// An extension's rating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rating {
    /// The average of its stars, 1 to 5.
    pub average: f64,
    /// How many rated it.
    pub count: u64,
}

/// What the store counted of an extension.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Its installs: a hint, not a measurement.
    pub installs: u64,
    /// Its rating, if anyone rated it.
    pub rating: Option<Rating>,
}

/// The store's session of a GitHub account. Its token is the store's own, not GitHub's.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    /// The account's login.
    pub login: String,
    /// What the store knows the account by.
    pub token: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

/// A review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    /// The store's number of it.
    pub id: String,
    /// Who wrote it.
    pub login: String,
    /// 1 to 5.
    pub stars: u8,
    /// Its text; may be empty.
    pub text: String,
    /// The day it was written: `2026-12-25`.
    pub written: String,
    /// Whether its author changed it since.
    pub edited: bool,
    /// The store's team hid it (only its author is told).
    pub hidden: bool,
}

/// Why an account may not rate an extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It publishes the extension.
    Publisher,
    /// The GitHub account is younger than 30 days.
    Young {
        /// How many days old it is.
        days: u64,
    },
    /// The team hid its review of this extension, and it was deleted.
    Hidden,
}

/// What the store says to a signed-in account about an extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct You {
    /// The account's login.
    pub login: String,
    /// Its own review.
    pub review: Option<Review>,
    /// Why it may not rate, if it may not.
    pub refused: Option<Refusal>,
}

/// An extension's reviews, newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// Its rating, if anyone rated it.
    pub rating: Option<Rating>,
    /// The reviews.
    pub reviews: Vec<Review>,
    /// Where the next page starts, if there is one.
    pub next: Option<String>,
    /// What the store says to the session's account. `None` with a session sent: the
    /// store does not take the session any more.
    pub you: Option<You>,
}

/// What a review is reported for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Advertising.
    Spam,
    /// Insults, threats, private data.
    Abuse,
    /// Not about the extension.
    OffTopic,
}

impl Reason {
    /// Every reason, in the order the dialog lists them.
    pub const ALL: [Reason; 3] = [Reason::Spam, Reason::Abuse, Reason::OffTopic];

    fn code(self) -> &'static str {
        match self {
            Reason::Spam => "spam",
            Reason::Abuse => "abuse",
            Reason::OffTopic => "off-topic",
        }
    }
}

/// Why the store or GitHub did not do what was asked.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// `url` could not be reached.
    #[error("{}", tools::http_error_text(url, source))]
    Unreachable {
        /// What was asked.
        url: String,
        /// Why there was no answer.
        #[source]
        source: Arc<ureq::Error>,
    },
    /// `url` failed.
    #[error("{} answered {status}", host_of(url))]
    Failed {
        /// What was asked.
        url: String,
        /// The HTTP status it answered with.
        status: u16,
    },
    /// `url` answered something else than what was asked.
    #[error("{} answered what Glint cannot read", host_of(url))]
    Unreadable {
        /// What was asked.
        url: String,
    },
    /// The session is over, or the store does not know it.
    #[error("the store does not take this sign-in any more")]
    SignedOut,
    /// The account may not rate this extension.
    #[error("this account may not rate the extension")]
    Refused(Refusal),
    /// The account reported this review before.
    #[error("this account reported the review already ({url})")]
    Reported {
        /// The report's address, which names the review.
        url: String,
    },
    /// The review, or the extension, is not in the store any more.
    #[error("it is not in the store any more ({url})")]
    Gone {
        /// The address asked, which names it.
        url: String,
    },
    /// The store did not take the GitHub token.
    #[error("the store did not accept GitHub's sign-in")]
    Token,
    /// What was sent was not taken, for the code given.
    #[error("{} answered \"{code}\"", host_of(url))]
    Rejected {
        /// What was asked.
        url: String,
        /// The code of the reason.
        code: String,
    },
}

impl Error {
    /// Whether asking the same again may help: nothing was refused.
    pub fn may_pass(&self) -> bool {
        matches!(
            self,
            Error::Unreachable { .. } | Error::Failed { .. } | Error::Unreadable { .. }
        )
    }
}

/// GitHub's code for the person to type.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// What the person types: `WDJB-MJHT`.
    pub user_code: String,
    /// What Glint asks with.
    device_code: String,
    /// How long to wait between two questions.
    pub interval: Duration,
    /// How long the code holds.
    pub expires: Duration,
}

/// What GitHub says of a code.
#[derive(Clone, PartialEq, Eq)]
pub enum Poll {
    /// Not typed yet: ask again after the interval.
    Pending,
    /// Asked too often: wait this long from now on.
    Slower(Duration),
    /// The person approved: GitHub's token, for [`open_session`] and nothing else.
    Approved(String),
    /// The person refused.
    Denied,
    /// The code is too old.
    Expired,
}

/// Every extension's installs and rating.
pub fn stats(store: &Store) -> Result<BTreeMap<String, Stats>, Error> {
    let url = format!("{}/stats.json", store.url);
    let (status, answer) = send("GET", &url, None, None, STATS_TIMEOUT)?;
    if status != 200 {
        return Err(refused(&url, status, &answer));
    }
    let extensions = answer.get("extensions").and_then(Value::as_object);
    Ok(extensions
        .into_iter()
        .flatten()
        .map(|(id, said)| {
            let stats = Stats {
                installs: said.get("installs").and_then(Value::as_u64).unwrap_or(0),
                rating: said.get("rating").and_then(read_rating),
            };
            (id.clone(), stats)
        })
        .collect())
}

/// The reviews of `extension`, from the one after `before` on (a page's
/// [`next`](Page::next)); with `session`, what the store says to its account.
pub fn reviews(
    store: &Store,
    extension: &str,
    before: Option<&str>,
    session: Option<&Session>,
) -> Result<Page, Error> {
    let mut url = address(store, "reviews", extension);
    if let Some(before) = before {
        url.push_str(&format!("?before={before}"));
    }
    let answer = expect(&url, send("GET", &url, session, None, TIMEOUT)?)?;
    Ok(Page {
        rating: answer.get("rating").and_then(read_rating),
        reviews: answer
            .get("reviews")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(read_review)
            .collect(),
        next: text(&answer, "next"),
        you: answer.get("you").and_then(|you| {
            Some(You {
                login: text(you, "login")?,
                review: you.get("review").and_then(read_review),
                refused: you.get("refused").and_then(read_refusal),
            })
        }),
    })
}

/// Writes the account's review of `extension`, or changes the one it has.
pub fn write(
    store: &Store,
    extension: &str,
    stars: u8,
    text: &str,
    session: &Session,
) -> Result<Review, Error> {
    let url = address(store, "reviews", extension);
    let sent = json!({ "stars": stars, "text": text });
    let answer = expect(
        &url,
        send("PUT", &url, Some(session), Some(Body::Json(sent)), TIMEOUT)?,
    )?;
    answer
        .get("review")
        .and_then(read_review)
        .ok_or_else(|| unreadable(&url))
}

/// Deletes the account's review of `extension`.
pub fn delete(store: &Store, extension: &str, session: &Session) -> Result<(), Error> {
    let url = address(store, "reviews", extension);
    expect(&url, send("DELETE", &url, Some(session), None, TIMEOUT)?).map(drop)
}

/// Reports `review` (its [`id`](Review::id)) to the store's team.
pub fn report(store: &Store, review: &str, reason: Reason, session: &Session) -> Result<(), Error> {
    let url = address(store, "reports", review);
    let sent = Body::Json(json!({ "reason": reason.code() }));
    expect(
        &url,
        send("POST", &url, Some(session), Some(sent), TIMEOUT)?,
    )
    .map(drop)
}

/// Asks GitHub for a code for the person to type on [`SignIn::page`].
pub fn start_sign_in(sign_in: &SignIn) -> Result<DeviceCode, Error> {
    let url = format!("{}/login/device/code", sign_in.github);
    let form = Body::Form(vec![("client_id", sign_in.client_id.clone())]);
    let (status, answer) = send("POST", &url, None, Some(form), TIMEOUT)?;
    if status != 200 {
        return Err(refused(&url, status, &answer));
    }
    let seconds = |key: &str, otherwise: u64| {
        Duration::from_secs(answer.get(key).and_then(Value::as_u64).unwrap_or(otherwise))
    };
    match (text(&answer, "user_code"), text(&answer, "device_code")) {
        (Some(user_code), Some(device_code)) => Ok(DeviceCode {
            user_code,
            device_code,
            // Never without a pause, whatever the answer says.
            interval: seconds("interval", 5).max(Duration::from_secs(1)),
            expires: seconds("expires_in", 900),
        }),
        _ => match text(&answer, "error") {
            Some(code) => Err(Error::Rejected { url, code }),
            None => Err(unreadable(&url)),
        },
    }
}

/// Asks GitHub whether the person approved `code`.
pub fn poll_sign_in(sign_in: &SignIn, code: &DeviceCode) -> Result<Poll, Error> {
    let url = format!("{}/login/oauth/access_token", sign_in.github);
    let form = Body::Form(vec![
        ("client_id", sign_in.client_id.clone()),
        ("device_code", code.device_code.clone()),
        (
            "grant_type",
            "urn:ietf:params:oauth:grant-type:device_code".into(),
        ),
    ]);
    let (status, answer) = send("POST", &url, None, Some(form), TIMEOUT)?;
    if let Some(token) = text(&answer, "access_token") {
        return Ok(Poll::Approved(token));
    }
    match text(&answer, "error").as_deref() {
        Some("authorization_pending") => Ok(Poll::Pending),
        Some("slow_down") => Ok(Poll::Slower(
            answer
                .get("interval")
                .and_then(Value::as_u64)
                .map_or(code.interval + Duration::from_secs(5), Duration::from_secs),
        )),
        Some("access_denied") => Ok(Poll::Denied),
        Some("expired_token") => Ok(Poll::Expired),
        Some(code) => Err(Error::Rejected {
            url,
            code: code.to_string(),
        }),
        None => Err(refused(&url, status, &answer)),
    }
}

/// Exchanges GitHub's `token` for a session of the store's. The store asks GitHub whose it
/// is and keeps it nowhere; Glint forgets it here too.
pub fn open_session(store: &Store, token: &str) -> Result<Session, Error> {
    let url = format!("{}/session", store.url);
    let sent = Body::Json(json!({ "token": token }));
    let answer = match expect(&url, send("POST", &url, None, Some(sent), TIMEOUT)?) {
        Err(Error::SignedOut) => return Err(Error::Token),
        answer => answer?,
    };
    match (text(&answer, "login"), text(&answer, "session")) {
        (Some(login), Some(token)) => Ok(Session { login, token }),
        _ => Err(unreadable(&url)),
    }
}

/// What a request sends.
enum Body {
    Json(Value),
    Form(Vec<(&'static str, String)>),
}

/// `<store>/<root>/<name>`. A name comes from the index or the store, but also from a key
/// binding's arguments: what is not a plain name never becomes another address.
fn address(store: &Store, root: &str, name: &str) -> String {
    let name: String = name
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("{}/{root}/{name}", store.url)
}

/// Sends a request and reads its status and JSON (null when it is not JSON).
fn send(
    method: &str,
    url: &str,
    session: Option<&Session>,
    body: Option<Body>,
    timeout: Duration,
) -> Result<(u16, Value), Error> {
    let failed = |error| Error::Unreachable {
        url: url.to_string(),
        source: Arc::new(error),
    };
    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(url)
        .header("Accept", "application/json");
    if let Some(session) = session {
        request = request.header("Authorization", format!("Bearer {}", session.token));
    }
    let sent = match body {
        None => String::new(),
        Some(Body::Json(value)) => {
            request = request.header("Content-Type", "application/json");
            value.to_string()
        }
        Some(Body::Form(fields)) => {
            request = request.header("Content-Type", "application/x-www-form-urlencoded");
            // The values are GitHub's own codes and a client id: `:` is all there is to
            // escape in them, and it needs none in a form's body.
            fields
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&")
        }
    };
    let agent = tools::agent(url);
    let with_body = !sent.is_empty();
    let answer = if with_body {
        request
            .body(sent)
            .map_err(ureq::Error::from)
            .and_then(|request| run(&agent, request, timeout))
    } else {
        request
            .body(())
            .map_err(ureq::Error::from)
            .and_then(|request| run(&agent, request, timeout))
    };
    let mut answer = answer.map_err(failed)?;
    let status = answer.status().as_u16();
    let text = answer
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(failed)?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// Runs `request`. A redirect is not followed: it could take a session, a token or a
/// review's text somewhere else. A refusal's status is an answer to read, not an error.
fn run(
    agent: &ureq::Agent,
    request: ureq::http::Request<impl ureq::AsSendBody>,
    timeout: Duration,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let request = agent
        .configure_request(request)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(timeout))
        .build();
    agent.run(request)
}

/// The answer, or why the store refused.
fn expect(url: &str, (status, answer): (u16, Value)) -> Result<Value, Error> {
    if status == 200 && answer.is_object() {
        Ok(answer)
    } else {
        Err(refused(url, status, &answer))
    }
}

fn refused(url: &str, status: u16, answer: &Value) -> Error {
    let code = text(answer, "error");
    match (status, code.as_deref()) {
        (401, _) => Error::SignedOut,
        (403, Some(_)) if read_refusal(answer).is_some() => {
            read_refusal(answer).map_or(Error::SignedOut, Error::Refused)
        }
        (404, Some(_)) => Error::Gone { url: url.into() },
        (409, Some("reported")) => Error::Reported { url: url.into() },
        (400, Some(code)) => Error::Rejected {
            url: url.into(),
            code: code.to_string(),
        },
        _ => Error::Failed {
            url: url.into(),
            status,
        },
    }
}

fn unreadable(url: &str) -> Error {
    Error::Unreadable { url: url.into() }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_string)
}

fn read_rating(value: &Value) -> Option<Rating> {
    let average = value.get("average")?.as_f64()?;
    let count = value.get("count")?.as_u64()?;
    (count > 0 && (1.0..=5.0).contains(&average)).then_some(Rating { average, count })
}

fn read_review(value: &Value) -> Option<Review> {
    Some(Review {
        id: text(value, "id")?,
        login: text(value, "login")?,
        stars: u8::try_from(value.get("stars")?.as_u64()?)
            .ok()
            .filter(|stars| (1..=5).contains(stars))?,
        text: text(value, "text")?,
        written: text(value, "written")?.chars().take(10).collect(),
        edited: value.get("edited").is_some_and(Value::is_string),
        hidden: value.get("hidden").and_then(Value::as_bool) == Some(true),
    })
}

fn read_refusal(value: &Value) -> Option<Refusal> {
    match value.get("error")?.as_str()? {
        "publisher" => Some(Refusal::Publisher),
        "young" => Some(Refusal::Young {
            days: value.get("days")?.as_u64()?,
        }),
        "hidden" => Some(Refusal::Hidden),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::stand_in::StoreStandIn;
    use super::*;

    const NOTES: &str = r#"{ "id": "notes", "name": "Notes", "version": "1.0.0", "publisher": "maker",
        "description": "Notes.", "license": "MIT", "repository": "https://github.com/maker/notes", "glint": ">=0.5.0" }"#;

    fn stand_in() -> StoreStandIn {
        let store = StoreStandIn::start().expect("store");
        store
            .publish(&[("glint-extension.json", NOTES.as_bytes())])
            .expect("published");
        store
    }

    /// Signs `login` in, whose GitHub account is `days` old.
    fn sign_in(stand_in: &StoreStandIn, login: &str, days: u64) -> Session {
        let store = stand_in.store();
        let app = store.sign_in.clone().expect("a sign-in");
        let code = start_sign_in(&app).expect("a code");
        assert!(matches!(poll_sign_in(&app, &code), Ok(Poll::Pending)));
        stand_in.approve(login, days);
        let Ok(Poll::Approved(token)) = poll_sign_in(&app, &code) else {
            panic!("approved");
        };
        open_session(&store, &token).expect("a session")
    }

    #[test]
    fn reads_counts_and_ratings() {
        let stand_in = stand_in();
        stand_in.set_installs("notes", 12_345);
        stand_in.add_review("notes", "someone", 5, "Good.");
        stand_in.add_review("notes", "another", 4, "");
        let read = stats(&stand_in.store()).expect("stats");
        assert_eq!(
            read.get("notes"),
            Some(&Stats {
                installs: 12_345,
                rating: Some(Rating {
                    average: 4.5,
                    count: 2
                }),
            })
        );
        stand_in.set_offline(true);
        assert!(matches!(
            stats(&stand_in.store()),
            Err(why @ Error::Failed { status: 503, .. }) if why.may_pass()
        ));
    }

    /// The sign-in sends the app's id to GitHub and GitHub's token to the store, once.
    #[test]
    fn signs_in_with_the_stores_own_app() {
        let stand_in = stand_in();
        let app = stand_in.store().sign_in.expect("a sign-in");
        let code = start_sign_in(&app).expect("a code");
        assert_eq!(code.user_code, "WDJB-MJHT");
        let session = sign_in(&stand_in, "someone", 400);
        assert_eq!(session.login, "someone");
        assert!(!format!("{session:?}").contains(&session.token));
        let with_token: Vec<_> = stand_in
            .asked()
            .into_iter()
            .filter(|asked| asked.body.contains("gho_someone"))
            .map(|asked| asked.line)
            .collect();
        assert_eq!(with_token, ["POST /session"]);
        assert!(matches!(
            open_session(&stand_in.store(), "gho_unknown"),
            Err(Error::Token)
        ));
        stand_in.deny_sign_in();
        assert!(matches!(poll_sign_in(&app, &code), Ok(Poll::Denied)));
    }

    #[test]
    fn writes_edits_deletes_and_reports() {
        let stand_in = stand_in();
        let store = stand_in.store();
        let someone = sign_in(&stand_in, "someone", 400);
        let review = write(&store, "notes", 3, "Fine & \"good\".", &someone).expect("written");
        assert_eq!((review.stars, review.edited), (3, false));
        assert_eq!(review.text, "Fine & \"good\".");
        let edited = write(&store, "notes", 4, "Better.", &someone).expect("edited");
        assert_eq!((edited.id.as_str(), edited.edited), (&*review.id, true));

        let page = reviews(&store, "notes", None, None).expect("reviews");
        assert_eq!(page.reviews.len(), 1);
        assert_eq!(page.you, None);
        let mine = reviews(&store, "notes", None, Some(&someone)).expect("reviews");
        assert_eq!(mine.you.and_then(|you| you.review), Some(edited.clone()));

        let reader = sign_in(&stand_in, "reader", 400);
        report(&store, &edited.id, Reason::Spam, &reader).unwrap();
        assert!(matches!(
            report(&store, &edited.id, Reason::Abuse, &reader),
            Err(Error::Reported { .. })
        ));
        assert!(matches!(
            report(&store, "99", Reason::Spam, &reader),
            Err(Error::Gone { url }) if url.contains("99")
        ));
        delete(&store, "notes", &someone).unwrap();
        let page = reviews(&store, "notes", None, None).expect("reviews");
        assert_eq!((page.reviews.len(), page.rating), (0, None));
    }

    #[test]
    fn refusals_say_why() {
        let stand_in = stand_in();
        let store = stand_in.store();
        for (login, days, why) in [
            ("maker", 400, Refusal::Publisher),
            ("young", 12, Refusal::Young { days: 12 }),
        ] {
            let session = sign_in(&stand_in, login, days);
            let page = reviews(&store, "notes", None, Some(&session)).expect("reviews");
            assert_eq!(page.you.and_then(|you| you.refused), Some(why));
            assert!(matches!(
                write(&store, "notes", 5, "", &session),
                Err(Error::Refused(said)) if said == why
            ));
        }
        let over = Session {
            login: "someone".into(),
            token: "over".into(),
        };
        assert!(matches!(
            write(&store, "notes", 5, "", &over),
            Err(Error::SignedOut)
        ));
        let page = reviews(&store, "notes", None, Some(&over)).expect("reviews");
        assert_eq!(page.you, None);
    }

    #[test]
    fn pages_go_on_where_the_last_ended() {
        let stand_in = stand_in();
        for number in 1..=23 {
            stand_in.add_review("notes", &format!("person-{number}"), 4, "");
        }
        let store = stand_in.store();
        let first = reviews(&store, "notes", None, None).expect("reviews");
        assert_eq!(first.reviews.len(), 20);
        assert_eq!(first.reviews[0].login, "person-23");
        let rest = reviews(&store, "notes", first.next.as_deref(), None).expect("reviews");
        assert_eq!(rest.reviews.len(), 3);
        assert_eq!(rest.next, None);
    }

    /// An id from a key binding is a name in the address, never another address.
    #[test]
    fn a_name_stays_a_name() {
        let stand_in = stand_in();
        let asked = address(&stand_in.store(), "reviews", "../admin?x=1#");
        assert!(asked.ends_with("/reviews/%2E%2E%2Fadmin%3Fx%3D1%23"));
    }
}
