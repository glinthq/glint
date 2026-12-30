//! What a sign-in may write: whether re-run, cancel and Run Workflow are offered, and when they are
//! not, why, in the words the Actions tool shows.
//!
//! Writing needs the `repo` scope on a classic token or the GitHub CLI's, Actions: Read and
//! write on a fine-grained token, and write access to the repository. GitHub has no request
//! that lists a fine-grained token's permissions, so Glint knows three things, and the first
//! that says no wins:
//!
//! 1. the person's role, from `GET /repos/{owner}/{repo}` (`permissions`);
//! 2. the token's scopes, from the `X-OAuth-Scopes` header (a classic or OAuth token only);
//! 3. a write GitHub refused in this session with its words for a missing permission.
//!
//! ```
//! use glint_github::{Permissions, ReadOnly, Repo, read_only};
//! let reader = Permissions { pull: true, ..Permissions::default() };
//! assert_eq!(read_only(Some(&reader), None, false), Some(ReadOnly::Role));
//! let repo = Repo { owner: "glinthq".into(), name: "glint".into() };
//! assert!(ReadOnly::Role.sentence(&repo, false).starts_with("Your account can read glinthq/glint"));
//! ```

use crate::model::Permissions;
use crate::remote::Repo;

/// Where a fine-grained token's permissions are changed.
pub const TOKEN_SETTINGS_URL: &str = "https://github.com/settings/personal-access-tokens";

/// Why a sign-in cannot re-run, cancel or start runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadOnly {
    /// The person's role in the repository is below write.
    Role,
    /// The token's scopes are known and name neither `repo` nor `public_repo`.
    Scope,
    /// A write was refused for a missing permission: a fine-grained token that may only
    /// read Actions.
    Token,
}

/// What the line that says why offers to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Remedy {
    /// Nothing Glint can do: the repository's owner gives write access.
    None,
    /// Sign In…, after a new token or `gh auth refresh`.
    SignIn,
    /// Token Settings: the page where a fine-grained token's permissions are changed
    /// ([`TOKEN_SETTINGS_URL`]).
    TokenSettings,
}

/// Why the sign-in cannot write, if it cannot: the person's `role`, the token's `scopes`
/// (`None` when GitHub did not say) and whether a write was `refused` for a missing
/// permission, in that order. `None` means the actions are offered.
pub fn read_only(
    role: Option<&Permissions>,
    scopes: Option<&[String]>,
    refused: bool,
) -> Option<ReadOnly> {
    if role.is_some_and(|role| !role.writes()) {
        return Some(ReadOnly::Role);
    }
    if scopes.is_some_and(|scopes| {
        !scopes
            .iter()
            .any(|scope| scope == "repo" || scope == "public_repo")
    }) {
        return Some(ReadOnly::Scope);
    }
    refused.then_some(ReadOnly::Token)
}

impl ReadOnly {
    /// The line under the tool's header, about `repo`; `cli` when the sign-in is the GitHub
    /// CLI's.
    pub fn sentence(self, repo: &Repo, cli: bool) -> String {
        match self {
            ReadOnly::Role => format!(
                "Your account can read {repo} but not write to it, so runs cannot be re-run, \
                 cancelled or started from here."
            ),
            ReadOnly::Scope if cli => "The GitHub CLI's sign-in lacks the repo scope. Run gh \
                                       auth refresh -s repo, then sign in again."
                .to_string(),
            ReadOnly::Scope => {
                "This token lacks the repo scope, so it can only read runs.".to_string()
            }
            ReadOnly::Token => format!(
                "This token can only read Actions. Give it Read and write access to Actions \
                 for {repo} to re-run, cancel and start workflows, then Refresh."
            ),
        }
    }

    /// Why the sign-in cannot open a pull request in `repo`; `cli` when the sign-in is the GitHub
    /// CLI's. The sentences about runs ([`ReadOnly::sentence`]) stay as they are.
    pub fn pull_request_sentence(self, repo: &Repo, cli: bool) -> String {
        match self {
            ReadOnly::Role => format!(
                "Your account can read {repo} but not write to it, so it cannot open pull \
                 requests."
            ),
            ReadOnly::Scope if cli => self.sentence(repo, cli),
            ReadOnly::Scope => {
                "This token lacks the repo scope, so it cannot open pull requests.".to_string()
            }
            ReadOnly::Token => format!(
                "This token cannot open pull requests in {repo}. Give it Read and write access \
                 to Pull requests in its settings, then try again."
            ),
        }
    }

    /// Why the sign-in cannot merge a pull request in `repo`; `cli` when the sign-in is the GitHub
    /// CLI's. GitHub asks a fine-grained token for write access to the repository's contents to
    /// merge.
    pub fn merge_sentence(self, repo: &Repo, cli: bool) -> String {
        match self {
            ReadOnly::Role => format!(
                "Your account can read {repo} but not write to it, so it cannot merge pull \
                 requests."
            ),
            ReadOnly::Scope if cli => self.sentence(repo, cli),
            ReadOnly::Scope => {
                "This token lacks the repo scope, so it cannot merge pull requests.".to_string()
            }
            ReadOnly::Token => format!(
                "This token cannot merge pull requests in {repo}. Give it Read and write access \
                 to Contents in its settings, then try again."
            ),
        }
    }

    /// What the line offers.
    pub fn remedy(self) -> Remedy {
        match self {
            ReadOnly::Role => Remedy::None,
            ReadOnly::Scope => Remedy::SignIn,
            ReadOnly::Token => Remedy::TokenSettings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The role, then the scopes, then a refused write. The first that says no wins.
    #[test]
    fn what_a_sign_in_may_write() {
        /// The scopes GitHub named.
        type Scopes = Option<&'static [&'static str]>;
        #[rustfmt::skip]
        let rows: [(&str, Scopes, bool, Option<ReadOnly>); 11] = [
            // The person's role, the scopes, whether a write was refused.
            ("push", None, false, None),
            ("maintain", None, false, None),
            ("admin", None, false, None),
            ("not said", None, false, None),
            ("push", Some(&["gist", "read:org", "repo"]), false, None),
            ("push", Some(&["public_repo"]), false, None),
            ("read", Some(&["gist", "read:org"]), true, Some(ReadOnly::Role)),
            ("push", Some(&["gist", "read:org"]), true, Some(ReadOnly::Scope)),
            ("push", Some(&[]), false, Some(ReadOnly::Scope)),
            ("push", None, true, Some(ReadOnly::Token)),
            ("not said", Some(&["repo"]), true, Some(ReadOnly::Token)),
        ];
        for (role, scopes, refused, expected) in rows {
            let permissions = Permissions {
                admin: role == "admin",
                maintain: role == "maintain",
                push: role == "push",
                triage: true,
                pull: true,
            };
            let said = (role != "not said").then_some(&permissions);
            let scopes = scopes.map(|list| list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            assert_eq!(
                read_only(said, scopes.as_deref(), refused),
                expected,
                "{role}, {scopes:?}, refused: {refused}"
            );
        }
    }

    /// Why the sign-in cannot re-run a run, open a pull request or merge one, and what is offered
    /// about it.
    #[test]
    fn why_it_may_not_is_said_for_what_was_asked() {
        let repo = Repo {
            owner: "glinthq".into(),
            name: "glint".into(),
        };
        let cli = "The GitHub CLI's sign-in lacks the repo scope. Run gh auth refresh -s repo, \
                   then sign in again.";
        let rows = [
            (
                (ReadOnly::Role, false, Remedy::None),
                [
                    "Your account can read glinthq/glint but not write to it, so runs cannot be \
                     re-run, cancelled or started from here.",
                    "Your account can read glinthq/glint but not write to it, so it cannot open \
                     pull requests.",
                    "Your account can read glinthq/glint but not write to it, so it cannot merge \
                     pull requests.",
                ],
            ),
            ((ReadOnly::Scope, true, Remedy::SignIn), [cli; 3]),
            (
                (ReadOnly::Scope, false, Remedy::SignIn),
                [
                    "This token lacks the repo scope, so it can only read runs.",
                    "This token lacks the repo scope, so it cannot open pull requests.",
                    "This token lacks the repo scope, so it cannot merge pull requests.",
                ],
            ),
            (
                (ReadOnly::Token, false, Remedy::TokenSettings),
                [
                    "This token can only read Actions. Give it Read and write access to Actions \
                     for glinthq/glint to re-run, cancel and start workflows, then Refresh.",
                    "This token cannot open pull requests in glinthq/glint. Give it Read and \
                     write access to Pull requests in its settings, then try again.",
                    "This token cannot merge pull requests in glinthq/glint. Give it Read and \
                     write access to Contents in its settings, then try again.",
                ],
            ),
        ];
        for ((why, cli, remedy), said) in rows {
            assert_eq!(why.sentence(&repo, cli), said[0]);
            assert_eq!(why.pull_request_sentence(&repo, cli), said[1]);
            assert_eq!(why.merge_sentence(&repo, cli), said[2]);
            assert_eq!(why.remedy(), remedy, "{why:?}");
        }
    }
}
