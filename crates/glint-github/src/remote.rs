//! Which repository on github.com a git remote names.
//!
//! git writes a GitHub remote in three forms: `https://github.com/<owner>/<repo>(.git)`,
//! `git@github.com:<owner>/<repo>(.git)` and `ssh://git@github.com/<owner>/<repo>(.git)`.
//! User info in a URL (`https://user:secret@github.com/…`) is dropped and never kept, shown or
//! logged. Any other host is not GitHub (GitHub Enterprise is out of scope).

use std::fmt;

/// A repository on github.com: `glinthq/glint`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Repo {
    /// The account or organisation that owns it.
    pub owner: String,
    /// The repository's name, without `.git`.
    pub name: String,
}

impl fmt::Display for Repo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

impl Repo {
    /// The repository's page on github.com.
    pub fn html_url(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.name)
    }

    /// Its Actions page on github.com.
    pub fn actions_url(&self) -> String {
        format!("{}/actions", self.html_url())
    }
}

const HOST: &str = "github.com";

/// The repository a remote URL names, when it is on github.com. User info is dropped.
pub fn repo_from_url(url: &str) -> Option<Repo> {
    let url = url.trim();
    let path = if let Some(rest) = strip_scheme(url, "https://") {
        on_github(rest, '/')?
    } else if let Some(rest) = strip_scheme(url, "ssh://") {
        on_github(rest, '/')?
    } else if !url.contains("://") {
        // The scp-like form git also reads: `[user@]github.com:owner/repo`.
        on_github(url, ':')?
    } else {
        return None;
    };
    repo_from_path(path)
}

fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let head = url.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme)
        .then(|| &url[scheme.len()..])
}

/// The path after `github.com` and `separator`, when `rest` (`[user@]host<sep>path`) is on
/// github.com.
fn on_github(rest: &str, separator: char) -> Option<&str> {
    let (authority, path) = rest.split_once(separator)?;
    // User info ends at the last `@` of the authority; a password may hold other characters.
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    host.eq_ignore_ascii_case(HOST).then_some(path)
}

fn repo_from_path(path: &str) -> Option<Repo> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let owner_ok = !owner.is_empty()
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let name_ok = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (owner_ok && name_ok).then(|| Repo {
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

/// The remote to use: the one named `preferred` (`github-actions.remote-name`) when it is on
/// GitHub, else the first of `remotes` (name and URL, in git's order) that is.
pub fn choose_remote(remotes: &[(String, String)], preferred: &str) -> Option<(String, Repo)> {
    let named = remotes
        .iter()
        .filter(|(name, _)| name == preferred)
        .find_map(|(name, url)| repo_from_url(url).map(|repo| (name.clone(), repo)));
    named.or_else(|| {
        remotes
            .iter()
            .find_map(|(name, url)| repo_from_url(url).map(|repo| (name.clone(), repo)))
    })
}
