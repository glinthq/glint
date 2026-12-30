//! A YouTrack server's address, read from what people have at hand: the address itself, with
//! or without a trailing slash or a path (`https://host/youtrack`), or a link to an issue, a
//! board or another page of it.

use std::fmt;

/// The first path segment of YouTrack's own pages: an address is cut before it.
const PAGES: &[&str] = &[
    "admin",
    "agiles",
    "api",
    "articles",
    "dashboard",
    "gantt-charts",
    "hub",
    "issue",
    "issues",
    "newissue",
    "projects",
    "reports",
    "rest",
    "search",
    "tickets",
    "timesheets",
    "users",
    "whiteboards",
];

/// A server's base address: its origin and the path YouTrack is under.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Address {
    /// `https://yt.example.com:8443`, without a slash at the end.
    origin: String,
    /// `/youtrack`, or empty.
    path: String,
}

impl Address {
    /// The address `text` names, `None` when it names none. Without a scheme it is `https`.
    /// A user name in it, a query and a fragment are dropped.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty()
            || text
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        {
            return None;
        }
        let (scheme, rest) = match text.split_once("://") {
            Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
            None => ("https".to_owned(), text),
        };
        let default_port = match scheme.as_str() {
            "https" => ":443",
            "http" => ":80",
            _ => return None,
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let host = authority.rsplit('@').next()?.to_lowercase();
        let host = host.strip_suffix(default_port).unwrap_or(&host);
        if !is_host(host) {
            return None;
        }
        let path = tail.split(['?', '#']).next().unwrap_or_default();
        let kept: Vec<&str> = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .take_while(|segment| !PAGES.contains(&segment.to_ascii_lowercase().as_str()))
            .collect();
        // A path that climbs would name another place than the one it shows.
        if kept.iter().any(|s| matches!(*s, "." | "..")) {
            return None;
        }
        Some(Self {
            origin: format!("{scheme}://{host}"),
            path: kept.iter().map(|s| format!("/{s}")).collect(),
        })
    }

    /// Scheme, host and port, without a slash at the end.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Whether the connection is not encrypted, so the token goes in the open.
    pub fn is_plain_http(&self) -> bool {
        self.origin.starts_with("http://")
    }

    /// Whether the server is this computer, which no proxy leads to.
    pub fn is_this_computer(&self) -> bool {
        let host = self.origin.split("://").nth(1).unwrap_or_default();
        ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|local| host == *local || host.starts_with(&format!("{local}:")))
    }

    /// The page of the issue `id`.
    pub fn issue_url(&self, id: &str) -> String {
        format!("{self}/issue/{id}")
    }

    /// The id of the issue `link` leads to, when it is on this server: an issue's page
    /// (`/issue/ADM-12`, `/issue/ADM-12/its-title`) or an issue opened over a board or a
    /// list (`?issue=ADM-12`).
    pub fn issue_of_link(&self, link: &str) -> Option<String> {
        let link = link.trim();
        if !link.contains("://") || Address::parse(link)? != *self {
            return None;
        }
        let (before, query) = match link.split('#').next()?.split_once('?') {
            Some((before, query)) => (before, query),
            None => (link.split('#').next()?, ""),
        };
        let mut segments = before.split('/');
        let page = segments
            .by_ref()
            .find(|s| matches!(s.to_ascii_lowercase().as_str(), "issue" | "issues"))
            .and_then(|_| segments.next())
            .filter(|id| is_issue_id(id));
        page.or_else(|| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("issue="))
                .filter(|id| is_issue_id(id))
        })
        .map(str::to_owned)
    }

    /// The links in `text` to issues on this server: each link as written, and its issue.
    pub fn issues_in(&self, text: &str) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find("http") {
            let from = &rest[at..];
            let end = from
                .find(|c: char| c.is_whitespace() || "<>\"'`()[]{}|".contains(c))
                .unwrap_or(from.len());
            let link = from[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
            if let Some(id) = self.issue_of_link(link)
                && !found.iter().any(|(_, known)| *known == id)
            {
                found.push((link.to_owned(), id));
            }
            rest = &from[end.max("http".len())..];
        }
        found
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.origin, self.path)
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Address({self})")
    }
}

/// Whether `text` has the form of an issue's id: a project's short name, `-` and a number.
pub fn is_issue_id(text: &str) -> bool {
    let Some((project, number)) = text.rsplit_once('-') else {
        return false;
    };
    project.chars().any(char::is_alphabetic)
        && project.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

fn is_host(host: &str) -> bool {
    let (name, port) = match host.strip_prefix('[') {
        // An IPv6 address keeps its brackets.
        Some(rest) => match rest.split_once(']') {
            Some((name, port)) => {
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
                    return false;
                }
                ("v6", port.strip_prefix(':'))
            }
            None => return false,
        },
        None => match host.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        },
    };
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_'))
        && name.chars().any(char::is_alphanumeric)
        && port.is_none_or(|port| port.parse::<u16>().is_ok())
}
