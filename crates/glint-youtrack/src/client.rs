//! A small client of YouTrack's REST API (`<address>/api`) over `ureq`.
//!
//! It only reads: every request is a `GET`. Each one carries `Authorization: Bearer <token>` and
//! goes to the connected address's origin only. A redirect is followed by hand, on that origin
//! alone. A file's link is signed by the server, so it is downloaded without the token, wherever it
//! leads.
//!
//! The calls block: the app runs them on a background thread.

use std::fmt;
use std::io::{Read as _, Write};
use std::time::Duration;

use serde_json::Value;

use crate::address::Address;
use crate::error::Error;
use crate::model::{Attachment, Comment, Issue, IssueRow, User, fields_of, text};

/// Issues a page of a query holds, and issues asked about in one request.
pub const PAGE: usize = 50;

/// The largest file that is downloaded, in bytes.
pub const MAX_FILE: u64 = 25 * 1024 * 1024;

/// Comments or files read at a time.
const SUB_PAGE: usize = 100;

/// The most pages of comments or files that are read (10 000 entries).
const MAX_SUB_PAGES: usize = 100;

/// How long an answer may take, whole.
const TIMEOUT: Duration = Duration::from_secs(20);

/// How long a file may take, whole: 25 MB over a slow connection.
const FILE_TIMEOUT: Duration = Duration::from_secs(300);

/// The most a JSON answer may be.
const MAX_JSON: u64 = 32 * 1024 * 1024;

/// Redirects followed for one request.
const MAX_REDIRECTS: usize = 4;

const FIELDS: &str = "customFields($type,name,projectCustomField(field(name,fieldType(id))),\
                      value(id,name,localizedName,fullName,login,presentation,text))";

/// A permanent token. Its `Debug` hides it, and it has no `Display`, so it cannot end up in a
/// message or a log line by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// A token as pasted: trimmed, and refused when it is empty or holds anything a header
    /// cannot carry.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic()))
            .then(|| Self(text.to_owned()))
    }

    /// The token itself, for the `Authorization` header and the keychain only.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// An issue Glint asks about again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// The database id.
    pub entity: String,
    /// The id people use, as last seen.
    pub id: String,
}

/// What became of an issue asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    /// The database id it was asked by.
    pub entity: String,
    /// The issue now; `None` when it was deleted or the account does not see it any more.
    pub now: Option<IssueRow>,
}

/// What a request asks for, which says how a refusal is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum About<'a> {
    Server,
    Query,
    /// One issue, by the id asked for.
    Issue(&'a str),
}

/// A client of one server, signed in with a token.
#[derive(Clone)]
pub struct Client {
    address: Address,
    token: Token,
    agent: ureq::Agent,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client of the server at `address`.
    pub fn new(address: Address, token: Token) -> Self {
        use ureq::tls::{RootCerts, TlsConfig};
        let mut config = ureq::Agent::config_builder()
            // What the system trusts, so a company's own certificate installed there works.
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            // An encrypted server never leads to a connection that is not.
            .https_only(!address.is_plain_http())
            .user_agent(format!("Glint/{}", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(TIMEOUT))
            // A status is an answer to read, and a redirect is followed by hand, so that the
            // token never leaves the server's origin.
            .http_status_as_error(false)
            .max_redirects(0);
        if address.is_this_computer() {
            config = config.proxy(None);
        }
        Self {
            address,
            token,
            agent: config.build().new_agent(),
        }
    }

    /// The server's address.
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// Whose token it is: how a connection is checked.
    pub fn me(&self) -> Result<User, Error> {
        let value = self.json("/users/me?fields=id,login,fullName,guest", About::Server)?;
        let user = User::read(&value);
        if user.login.is_empty() {
            return Err(self.no_youtrack());
        }
        // A server open to guests may answer for a guest where it should refuse the token.
        if value["guest"] == true {
            return Err(Error::TokenRefused);
        }
        Ok(user)
    }

    /// A page of the issues of `query` that `typed` finds, newest change first, from the one
    /// at `skip`. Fewer than [`PAGE`] of them is the last page.
    pub fn issues(&self, query: &str, typed: &str, skip: usize) -> Result<Vec<IssueRow>, Error> {
        self.list(&search(query, typed), skip, PAGE)
    }

    /// One issue as a list shows it, by either id.
    pub fn issue_row(&self, id: &str) -> Result<IssueRow, Error> {
        let path = format!("/issues/{}?fields={}", encode(id), encode(&row_fields()));
        let value = self.json(&path, About::Issue(id))?;
        IssueRow::read(&value).ok_or_else(|| self.no_youtrack())
    }

    /// One issue whole, by either id: its fields, every comment and the list of its files.
    pub fn issue(&self, id: &str) -> Result<Issue, Error> {
        let fields = format!(
            "{},description,created,reporter(login,fullName)",
            row_fields()
        );
        let path = format!("/issues/{}?fields={}", encode(id), encode(&fields));
        let value = self.json(&path, About::Issue(id))?;
        let row = IssueRow::read(&value).ok_or_else(|| self.no_youtrack())?;
        let comments = self.pages(
            &row.entity,
            "comments",
            "id,text,created,deleted,author(login,fullName),visibility($type)",
        )?;
        let files = self.pages(
            &row.entity,
            "attachments",
            "id,name,size,url,removed,draft,visibility($type),\
             comment(id,deleted,visibility($type))",
        )?;
        let mut comments: Vec<Comment> = comments.iter().filter_map(Comment::read).collect();
        comments.sort_by_key(|comment| comment.created);
        Ok(Issue {
            url: self.address.issue_url(&row.id),
            description: text(&value, "description"),
            reporter: User::read(&value["reporter"]),
            created: value["created"].as_i64().unwrap_or_default(),
            resolved_at: value["resolved"].as_i64(),
            fields: fields_of(&value),
            comments,
            attachments: files
                .iter()
                .filter_map(|file| Attachment::read(file, self.address.origin()))
                .collect(),
            row,
        })
    }

    /// What became of `asked`, in one request for each [`PAGE`] of them. An issue missing from
    /// that answer (moved to another project, deleted, hidden) is asked for by its database
    /// id.
    pub fn linked(&self, asked: &[Asked]) -> Result<Vec<Linked>, Error> {
        let mut found = Vec::new();
        for some in asked.chunks(PAGE) {
            let rows = self.by_ids(some)?;
            for issue in some {
                let now = match rows.iter().find(|row| row.entity == issue.entity) {
                    Some(row) => Some(row.clone()),
                    None => match self.issue_row(&issue.entity) {
                        Ok(row) => Some(row),
                        Err(Error::NoIssue { .. } | Error::NotAllowed) => None,
                        Err(error) => return Err(error),
                    },
                };
                found.push(Linked {
                    entity: issue.entity.clone(),
                    now,
                });
            }
        }
        Ok(found)
    }

    /// Writes the file `attachment` to `out`, at most [`MAX_FILE`] bytes of it, and gives its
    /// size. Its link is signed, so the token is not sent.
    pub fn download(&self, attachment: &Attachment, out: &mut dyn Write) -> Result<u64, Error> {
        if attachment.size > MAX_FILE {
            return Err(Error::TooLarge);
        }
        let mut url = attachment.url.clone();
        for _ in 0..=MAX_REDIRECTS {
            let mut response = self
                .agent
                .get(&url)
                .config()
                .timeout_global(Some(FILE_TIMEOUT))
                .timeout_connect(Some(TIMEOUT))
                .timeout_recv_response(Some(TIMEOUT))
                .build()
                .call()
                .map_err(|error| self.unreachable(&error))?;
            let status = response.status().as_u16();
            if is_redirect(status) {
                url = location(&response, &url).ok_or_else(|| self.no_youtrack())?;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(self.refusal(&mut response, About::Server));
            }
            let mut reader = response.body_mut().as_reader();
            let mut buffer = vec![0u8; 64 * 1024];
            let mut size = 0u64;
            loop {
                let read = reader
                    .read(&mut buffer)
                    .map_err(|error| Error::Unreachable {
                        address: self.address.to_string(),
                        reason: self.reason(&error),
                    })?;
                if read == 0 {
                    return Ok(size);
                }
                size += read as u64;
                // The size in the list is the server's word; this is what came.
                if size > MAX_FILE {
                    return Err(Error::TooLarge);
                }
                out.write_all(&buffer[..read])
                    .map_err(|error| Error::Write(error.into()))?;
            }
        }
        Err(self.no_youtrack())
    }

    fn list(&self, query: &str, skip: usize, top: usize) -> Result<Vec<IssueRow>, Error> {
        let path = format!(
            "/issues?query={}&fields={}&$skip={skip}&$top={top}",
            encode(query),
            encode(&row_fields())
        );
        let value = self.json(&path, About::Query)?;
        let list = value.as_array().ok_or_else(|| self.no_youtrack())?;
        Ok(list.iter().filter_map(IssueRow::read).collect())
    }

    /// The issues with these ids. YouTrack may refuse a query that names an issue it does not
    /// have: then the half without it is still read in one request.
    fn by_ids(&self, asked: &[Asked]) -> Result<Vec<IssueRow>, Error> {
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> = asked.iter().map(|issue| issue.id.as_str()).collect();
        // An id is also searched for in the issues' texts, so more than were asked may come.
        match self.list(&format!("issue ID: {}", ids.join(", ")), 0, asked.len() * 4) {
            Err(Error::Query(_)) if asked.len() > 1 => {
                let (left, right) = asked.split_at(asked.len() / 2);
                let mut rows = self.by_ids(left)?;
                rows.extend(self.by_ids(right)?);
                Ok(rows)
            }
            Err(Error::Query(_)) => Ok(Vec::new()),
            other => other,
        }
    }

    /// Every entry of an issue's `list`. It is read until a page is empty: a server may give
    /// fewer than asked for on a page that is not the last.
    fn pages(&self, entity: &str, list: &str, fields: &str) -> Result<Vec<Value>, Error> {
        let mut all = Vec::new();
        for _ in 0..MAX_SUB_PAGES {
            let path = format!(
                "/issues/{}/{list}?fields={}&$skip={}&$top={SUB_PAGE}",
                encode(entity),
                encode(fields),
                all.len()
            );
            match self.json(&path, About::Issue(entity))? {
                Value::Array(page) if page.is_empty() => break,
                Value::Array(page) => all.extend(page),
                _ => return Err(self.no_youtrack()),
            }
        }
        Ok(all)
    }

    /// A `GET` of `path` under `/api`, read as JSON.
    fn json(&self, path: &str, about: About<'_>) -> Result<Value, Error> {
        let mut url = format!("{}/api{path}", self.address);
        for _ in 0..=MAX_REDIRECTS {
            let mut response = self
                .agent
                .get(&url)
                .header("Accept", "application/json")
                .header("Authorization", format!("Bearer {}", self.token.secret()))
                .call()
                .map_err(|error| self.unreachable(&error))?;
            let status = response.status().as_u16();
            if is_redirect(status) {
                let next = location(&response, &url).ok_or_else(|| self.no_youtrack())?;
                let to = origin_of(&next).ok_or_else(|| self.no_youtrack())?;
                if to != self.address.origin() {
                    return Err(Error::Moved {
                        address: self.address.to_string(),
                        to,
                    });
                }
                url = next;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(self.refusal(&mut response, about));
            }
            let body = response
                .body_mut()
                .with_config()
                .limit(MAX_JSON)
                .read_to_vec()
                .map_err(|error| self.unreachable(&error))?;
            return serde_json::from_slice(&body).map_err(|_| self.no_youtrack());
        }
        Err(self.no_youtrack())
    }

    fn refusal(&self, response: &mut ureq::http::Response<ureq::Body>, about: About<'_>) -> Error {
        let status = response.status().as_u16();
        match status {
            401 => return Error::TokenRefused,
            403 => return Error::NotAllowed,
            429 | 500..=599 => return Error::Busy { status },
            _ => {}
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_vec()
            .unwrap_or_default();
        let value: Option<Value> = serde_json::from_slice(&body).ok();
        let words = value
            .as_ref()
            .and_then(|value| {
                ["error_description", "error"]
                    .iter()
                    .map(|key| text(value, key))
                    .find(|words| !words.trim().is_empty())
            })
            .map(|words| self.clean(words.trim()));
        match (status, about, words) {
            // The API says 404 in JSON; anything else at the address does not.
            (404, About::Issue(id), Some(_)) => Error::NoIssue { id: id.to_owned() },
            (404, ..) => self.no_youtrack(),
            (400, About::Query, Some(words)) => Error::Query(words),
            (_, _, words) => Error::Refused {
                status,
                message: words.unwrap_or_else(|| {
                    response
                        .status()
                        .canonical_reason()
                        .unwrap_or("an error")
                        .to_owned()
                }),
            },
        }
    }

    fn no_youtrack(&self) -> Error {
        Error::NoYouTrack {
            address: self.address.to_string(),
        }
    }

    fn unreachable(&self, error: &ureq::Error) -> Error {
        Error::Unreachable {
            address: self.address.to_string(),
            reason: match error {
                ureq::Error::Io(error) => self.reason(error),
                error => self.clean(&error.to_string()),
            },
        }
    }

    /// The system's words for `error`, without its number.
    fn reason(&self, error: &std::io::Error) -> String {
        let words = error.to_string();
        let end = words.find(" (os error ").unwrap_or(words.len());
        self.clean(&words[..end])
    }

    /// Words from outside, without the token should they repeat it.
    fn clean(&self, words: &str) -> String {
        words.replace(self.token.secret(), "…")
    }
}

fn row_fields() -> String {
    format!("id,idReadable,summary,updated,resolved,{FIELDS}")
}

/// The search for `typed` within `query`, newest change first. An order the query has itself
/// stays.
fn search(query: &str, typed: &str) -> String {
    let query = query.trim();
    let typed = typed.trim();
    // Lowercasing ASCII only keeps every byte where it was.
    let lower = query.to_ascii_lowercase();
    let at = ["sort by:", "order by:"]
        .iter()
        .filter_map(|words| lower.find(words))
        .min();
    let (filter, sort) = match at {
        Some(at) => (query[..at].trim(), query[at..].trim()),
        None => (query, "sort by: updated desc"),
    };
    let alternatives = |text: &str| {
        text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
            .any(|word| word.eq_ignore_ascii_case("or"))
    };
    let mut parts = Vec::new();
    match (filter.is_empty(), typed.is_empty()) {
        (true, true) => {}
        (true, false) => parts.push(typed.to_owned()),
        (false, true) => parts.push(filter.to_owned()),
        // Without the brackets the text would narrow only the last of the query's alternatives,
        // and an `or` in the text would leave the query.
        (false, false) if alternatives(filter) || alternatives(typed) => {
            parts.push(format!("({filter}) and ({typed})"))
        }
        (false, false) => parts.push(format!("{filter} {typed}")),
    }
    parts.push(sort.to_owned());
    parts.join(" ")
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Where a redirect from `url` leads: a full address, or a path on the same origin.
fn location(response: &ureq::http::Response<ureq::Body>, url: &str) -> Option<String> {
    let to = response.headers().get("location")?.to_str().ok()?.trim();
    if to.starts_with("http://") || to.starts_with("https://") {
        return Some(to.to_owned());
    }
    // `//host/path` keeps the scheme and changes the host.
    if to.starts_with("//") {
        return Some(format!("{}:{to}", url.split("://").next()?));
    }
    to.starts_with('/')
        .then(|| Some(format!("{}{to}", origin_of(url)?)))?
}

fn origin_of(url: &str) -> Option<String> {
    Address::parse(url).map(|address| address.origin().to_owned())
}

/// Percent-encodes a path segment or a query value.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_narrows_the_query() {
        assert_eq!(
            search("for: me #Unresolved", ""),
            "for: me #Unresolved sort by: updated desc"
        );
        assert_eq!(
            search("for: me #Unresolved", " caret "),
            "for: me #Unresolved caret sort by: updated desc"
        );
        assert_eq!(
            search("for: me or tag: Star", "caret"),
            "(for: me or tag: Star) and (caret) sort by: updated desc"
        );
        assert_eq!(
            search("for: me #Unresolved", "login or signup"),
            "(for: me #Unresolved) and (login or signup) sort by: updated desc"
        );
        assert_eq!(
            search("project: ADM Sort by: votes", "caret"),
            "project: ADM caret Sort by: votes"
        );
        assert_eq!(search("", ""), "sort by: updated desc");
    }

    #[test]
    fn a_redirect_that_only_looks_like_the_origin_is_another() {
        assert_eq!(
            origin_of("https://yt.example.com@evil.test/api").as_deref(),
            Some("https://evil.test")
        );
        assert_eq!(origin_of("https://yt.example.com\\@evil.test/"), None);
    }
}
