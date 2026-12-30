//! The person's YouTrack server in the app: where the token is kept, asking the server off the UI
//! thread, and an issue turned into what a task keeps of it.
//!
//! Glint only reads YouTrack. The address is the user setting `glint.youtrack.url`; the token
//! is in the system keychain under that address, and in memory once it was read. It goes
//! nowhere else.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glint_agent::mcp::oauth::Store;
use glint_l10n::{Locale, tr};
use glint_settings::settings::GlintSettings;
use glint_tasks::issue::{Attached, Comment, Issue, NotCopied, Taken};
use glint_youtrack::{Address, Attachment, Client, Error, MAX_FILE, Token};
use gpui_kit::{App, Global};

/// The tokens read or given since Glint started, by address; `None`: disconnected from there.
type Held = Arc<Mutex<HashMap<String, Option<Token>>>>;

/// Where tokens are kept.
struct Keeper {
    store: Arc<dyn Store>,
    held: Held,
    writing: Arc<Mutex<()>>,
}

impl Global for Keeper {}

/// Keeps tokens in `store` instead of the system keychain (tests).
#[doc(hidden)]
pub fn use_store(store: Arc<dyn Store>, cx: &mut App) {
    cx.set_global(Keeper {
        store,
        held: Held::default(),
        writing: Arc::default(),
    });
}

/// The keychain item of the token for `address`.
pub fn token_item(address: &Address) -> String {
    format!("glint-youtrack://{address}")
}

/// The server the settings name, when they name one.
pub fn address_of(settings: &GlintSettings) -> Option<Address> {
    Address::parse(&settings.youtrack_url)
}

/// Why the server gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// There is no token for the server.
    NoToken,
    /// The keychain could not be read or written, and why.
    Keychain(glint_agent::mcp::oauth::StoreError),
    /// The server's answer, or that there was none.
    Server(Error),
    /// The task could not be written on this computer.
    Task(String),
}

/// What a failure's line offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remedy {
    /// The Connect form.
    Connect,
    /// The setting `glint.youtrack.query`.
    Query,
    /// Asking again.
    Retry,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Failure::Server(error)
    }
}

impl Failure {
    /// What happened, for the person.
    pub fn text(&self, locale: Locale) -> String {
        match self {
            Failure::NoToken => tr!(locale, "Glint has no token for this YouTrack.").into(),
            Failure::Keychain(why) => {
                tr!(locale, "The keychain could not be read: {why}", why = why)
            }
            Failure::Task(why) => why.clone(),
            Failure::Server(error) => match error {
                Error::TokenRefused => tr!(locale, "YouTrack did not accept the token.").into(),
                Error::NotAllowed => tr!(locale, "The token's account may not read issues.").into(),
                Error::NoYouTrack { address } => {
                    tr!(locale, "No YouTrack at {address}.", address = address)
                }
                Error::Moved { address, to } => tr!(
                    locale,
                    "{address} leads to {to}. Connect with that address.",
                    address = address,
                    to = to
                ),
                Error::NoIssue { .. } => tr!(
                    locale,
                    "The issue was deleted, or the token's account does not see it."
                )
                .into(),
                Error::Query(words) => words.clone(),
                Error::Unreachable { address, reason } => tr!(
                    locale,
                    "Could not reach {address}: {reason}",
                    address = address,
                    reason = reason
                ),
                Error::Busy { status } => tr!(
                    locale,
                    "YouTrack is busy or down ({status}).",
                    status = status
                ),
                Error::TooLarge => tr!(locale, "The file is larger than Glint copies.").into(),
                Error::Write(reason) => {
                    tr!(
                        locale,
                        "Could not write the file: {reason}",
                        reason = reason
                    )
                }
                Error::Refused { status, message } => tr!(
                    locale,
                    "YouTrack answered {status}: {message}",
                    status = status,
                    message = message
                ),
            },
        }
    }

    /// What helps.
    pub fn remedy(&self) -> Option<Remedy> {
        match self {
            Failure::NoToken
            | Failure::Server(
                Error::TokenRefused | Error::NoYouTrack { .. } | Error::Moved { .. },
            ) => Some(Remedy::Connect),
            Failure::Server(Error::Query(_)) => Some(Remedy::Query),
            Failure::Keychain(_)
            | Failure::Server(
                Error::Unreachable { .. } | Error::Busy { .. } | Error::Refused { .. },
            ) => Some(Remedy::Retry),
            Failure::Task(_)
            | Failure::Server(
                Error::NotAllowed | Error::NoIssue { .. } | Error::TooLarge | Error::Write(_),
            ) => None,
        }
    }

    /// Whether it is about one issue, so another can still be read.
    pub fn is_of_one_issue(&self) -> bool {
        matches!(
            self,
            Failure::Task(_) | Failure::Server(Error::NoIssue { .. } | Error::NotAllowed)
        )
    }
}

/// The server and where its token is; the token is read when something is asked.
#[derive(Clone)]
pub struct Connection {
    address: Address,
    store: Arc<dyn Store>,
    held: Held,
    /// The keychain is changed by one thread at a time.
    writing: Arc<Mutex<()>>,
}

impl Connection {
    /// The connection to `address`.
    pub fn to(address: Address, cx: &mut App) -> Self {
        if !cx.has_global::<Keeper>() {
            use_store(Arc::new(glint_base::mcp_oauth::SystemStore), cx);
        }
        let keeper = cx.global::<Keeper>();
        Self {
            address,
            store: keeper.store.clone(),
            held: keeper.held.clone(),
            writing: keeper.writing.clone(),
        }
    }

    /// The server's address.
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// The client, with the token from the keychain. Blocks.
    pub fn client(&self) -> Result<Client, Failure> {
        let known = self.held().get(&self.address.to_string()).cloned();
        let token = match known {
            Some(token) => token.ok_or(Failure::NoToken)?,
            None => {
                let kept = self
                    .store
                    .read(&token_item(&self.address))
                    .map_err(Failure::Keychain)?;
                let token = kept
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| Token::new(&text))
                    .ok_or(Failure::NoToken)?;
                // One given meanwhile is newer than the keychain's.
                self.held()
                    .entry(self.address.to_string())
                    .or_insert(Some(token))
                    .clone()
                    .ok_or(Failure::NoToken)?
            }
        };
        Ok(Client::new(self.address.clone(), token))
    }

    /// Holds `token` for this server, or that there is none any more, until Glint quits.
    /// [`Connection::settle`] makes the keychain agree.
    pub fn hold(&self, token: Option<Token>) {
        self.held().insert(self.address.to_string(), token);
    }

    /// Writes the token held for this server to the keychain, or deletes it there when none
    /// is any more. Whichever of two calls comes last, the keychain gets what is held then.
    /// Blocks.
    pub fn settle(&self) -> Result<(), Failure> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let held = self.held().get(&self.address.to_string()).cloned();
        let item = token_item(&self.address);
        match held {
            Some(Some(token)) => self.store.write(&item, token.secret().as_bytes()),
            Some(None) => self.store.delete(&item),
            None => Ok(()),
        }
        .map_err(Failure::Keychain)
    }

    fn held(&self) -> MutexGuard<'_, HashMap<String, Option<Token>>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `work`, which asks the server or the keychain, on a thread of its own. Dropping what
/// this gives drops the answer.
///
/// Not the background executor: a server that answers slowly holds its thread for up to 20
/// seconds a request, and the executor's few threads read files and run git for the window.
pub async fn apart<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    let (give, answer) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("glint-youtrack".into())
        .spawn(move || {
            // Nobody waits any more: the picker closed, or something else was typed.
            give.send(work()).ok();
        })
        .map_err(|error| Failure::Task(error.to_string()))?;
    answer
        .await
        .unwrap_or_else(|_| Err(Failure::Task("the request ended without an answer".into())))
}

/// `issue` of the server at `address` as a task keeps it.
pub fn issue_of(address: &Address, issue: &glint_youtrack::Issue) -> Issue {
    Issue {
        server: address.to_string(),
        id: issue.row.id.clone(),
        entity: issue.row.entity.clone(),
        url: issue.url.clone(),
        title: issue.row.title.clone(),
        description: issue.description.clone(),
        state: issue.row.state.clone(),
        resolved: issue.row.resolved,
        reporter: issue.reporter.shown_name().to_owned(),
        created: issue.created,
        updated: issue.row.updated,
        resolved_at: issue.resolved_at,
        fields: issue
            .fields
            .iter()
            .map(|field| (field.name.clone(), field.value.clone()))
            .collect(),
        comments: issue
            .comments
            .iter()
            .map(|comment| Comment {
                author: comment.author.shown_name().to_owned(),
                created: comment.created,
                text: comment.text.clone(),
                limited: comment.limited,
            })
            .collect(),
        files: issue
            .attachments
            .iter()
            .map(|file| Attached {
                name: file.name.clone(),
                size: file.size,
                url: file.url.clone(),
                limited: file.limited,
            })
            .collect(),
    }
}

/// Downloads the files of an issue as [`glint_tasks::issue`] asks for them.
pub fn fetch<'a>(
    client: &'a Client,
    files: &'a [Attachment],
) -> impl FnMut(usize, &mut dyn Write) -> Result<(), NotCopied> + 'a {
    move |index, out| {
        let file = files
            .get(index)
            .ok_or_else(|| NotCopied::Failed("no such file".into()))?;
        match client.download(file, out) {
            Ok(_) => Ok(()),
            Err(Error::TooLarge) => Err(NotCopied::TooLarge(MAX_FILE)),
            Err(error) => Err(NotCopied::Failed(error.to_string())),
        }
    }
}

/// Makes an Inbox task of the issue `entity` in the project at `root`. Blocks.
pub fn take(
    connection: &Connection,
    root: &Path,
    config: &glint_tasks::Config,
    entity: &str,
) -> Result<Taken, Failure> {
    let client = connection.client()?;
    let issue = client.issue(entity)?;
    let kept = issue_of(connection.address(), &issue);
    glint_tasks::issue::take(root, config, &kept, &mut fetch(&client, &issue.attachments))
        .map_err(|error| Failure::Task(error.to_string()))
}
