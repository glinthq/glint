//! Branches and tags for a checkout picker, and the commands it runs: switch to a
//! branch (a remote one through a tracking branch), create a branch (from HEAD or any
//! ref), check out a ref detached.

use super::{GitError, Repository};

/// What a ref is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    /// `refs/heads/*`.
    Local,
    /// `refs/remotes/*` (the remotes' `HEAD` pointers left out).
    Remote,
    /// `refs/tags/*`.
    Tag,
}

impl RefKind {
    /// The full name of the ref whose short name is `name`.
    fn full_name(self, name: &str) -> String {
        let prefix = match self {
            RefKind::Local => "refs/heads/",
            RefKind::Remote => "refs/remotes/",
            RefKind::Tag => "refs/tags/",
        };
        format!("{prefix}{name}")
    }
}

/// One ref with its latest commit (or tag), as [`Repository::refs`] lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRef {
    /// Short name: `main`, `origin/main`, `v1.2`.
    pub name: String,
    /// What it is.
    pub kind: RefKind,
    /// Abbreviated id it points at.
    pub short_oid: String,
    /// Author of the commit (the tagger of an annotated tag).
    pub author: String,
    /// Commit (or tag) time, seconds since the Unix epoch.
    pub time: i64,
    /// First line of the commit (or tag) message.
    pub subject: String,
    /// The checked-out branch.
    pub is_head: bool,
}

impl GitRef {
    /// The full name: `refs/heads/main`, `refs/remotes/origin/main`, `refs/tags/v1.2`.
    pub fn full_name(&self) -> String {
        self.kind.full_name(&self.name)
    }

    /// For a remote branch, the local branch name it tracks as (`origin/feat/x` → `feat/x`).
    pub fn local_name(&self) -> &str {
        match self.kind {
            RefKind::Remote => self
                .name
                .split_once('/')
                .map_or(&self.name, |(_, rest)| rest),
            _ => &self.name,
        }
    }
}

/// A branch or a tag on a commit of the log ([`super::CommitInfo::refs`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommitRef {
    /// Short name: `main`, `origin/main`, `v1.2`.
    pub name: String,
    /// What it is.
    pub kind: RefKind,
    /// The checked-out branch.
    pub is_head: bool,
}

impl CommitRef {
    /// The full name: `refs/heads/main`, `refs/remotes/origin/main`, `refs/tags/v1.2`.
    pub fn full_name(&self) -> String {
        self.kind.full_name(&self.name)
    }
}

/// Parses `git log --decorate=full`'s `%D`: `HEAD -> refs/heads/main,
/// refs/remotes/origin/main, tag: refs/tags/v1`. A detached `HEAD`, the remotes'
/// `HEAD` pointers and refs that are neither branches nor tags (the stash) are
/// left out.
pub(super) fn parse_decorations(text: &str) -> Vec<CommitRef> {
    text.split(", ")
        .filter_map(|entry| {
            let entry = entry.trim();
            let (entry, is_head) = match entry.strip_prefix("HEAD -> ") {
                Some(rest) => (rest, true),
                None => (entry, false),
            };
            let full = entry.strip_prefix("tag: ").unwrap_or(entry);
            let (kind, name) = if let Some(name) = full.strip_prefix("refs/heads/") {
                (RefKind::Local, name)
            } else if let Some(name) = full.strip_prefix("refs/remotes/") {
                if name.ends_with("/HEAD") {
                    return None;
                }
                (RefKind::Remote, name)
            } else {
                (RefKind::Tag, full.strip_prefix("refs/tags/")?)
            };
            Some(CommitRef {
                name: name.to_owned(),
                kind,
                is_head,
            })
        })
        .collect()
}

/// Parses `for-each-ref` records written with [`REF_FORMAT`].
pub(super) fn parse_refs(output: &[u8]) -> Vec<GitRef> {
    let text = String::from_utf8_lossy(output);
    text.split('\x1e')
        .map(|record| record.trim_matches(['\n', '\r']))
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let fields: Vec<&str> = record.split('\x1f').collect();
            let [full, short, oid, author, time, subject, head] = fields.as_slice() else {
                return None;
            };
            let kind = if full.starts_with("refs/heads/") {
                RefKind::Local
            } else if full.starts_with("refs/remotes/") {
                // `origin/HEAD` points at a branch that is listed anyway.
                if full.ends_with("/HEAD") {
                    return None;
                }
                RefKind::Remote
            } else if full.starts_with("refs/tags/") {
                RefKind::Tag
            } else {
                return None;
            };
            Some(GitRef {
                name: (*short).to_owned(),
                kind,
                short_oid: (*oid).to_owned(),
                author: (*author).to_owned(),
                time: time.parse().unwrap_or_default(),
                subject: (*subject).to_owned(),
                is_head: *head == "*",
            })
        })
        .collect()
}

/// `for-each-ref` format: full name, short name, id, author (or tagger), date, subject,
/// HEAD marker. `creatordate` is the committer date of a commit and the tagger date of
/// an annotated tag.
const REF_FORMAT: &str = "--format=%(refname)%1f%(refname:short)%1f%(objectname:short)%1f%(if)%(authorname)%(then)%(authorname)%(else)%(taggername)%(end)%1f%(creatordate:unix)%1f%(subject)%1f%(HEAD)%1e";

/// Rejects names git could read as an option, or that no ref can have.
fn check_arg(value: &str, what: &'static str) -> Result<(), GitError> {
    if value.is_empty()
        || value.starts_with('-')
        || value.contains(|c: char| c.is_whitespace() || c.is_control())
    {
        return Err(GitError::InvalidArgument(what));
    }
    Ok(())
}

impl Repository {
    /// Local branches, remote branches and tags, newest commit first (the order VS Code
    /// uses with `git.branchSortOrder: committerdate`).
    pub fn refs(&self) -> Result<Vec<GitRef>, GitError> {
        let out = self.run([
            "for-each-ref",
            "--sort=-creatordate",
            REF_FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        Ok(parse_refs(&out))
    }

    /// Whether `name` is a valid new branch name (`git check-ref-format --branch`).
    pub fn is_valid_branch_name(&self, name: &str) -> bool {
        check_arg(name, "not a branch name").is_ok()
            && self
                .run(["check-ref-format", "--branch", name])
                .is_ok_and(|out| !out.is_empty())
    }

    /// Switches to local branch `name` (`git switch`). Local changes that do not
    /// conflict travel along; conflicting ones make git refuse (the error says so).
    pub fn switch_branch(&self, name: &str) -> Result<(), GitError> {
        check_arg(name, "not a branch name")?;
        self.run(["switch", "--no-guess", name, "--"]).map(drop)
    }

    /// Switches to remote branch `remote` (`origin/feat`): to the local branch of the
    /// same name when there is one, otherwise to a new branch tracking it. Returns the
    /// local branch name.
    pub fn switch_to_remote_branch(&self, remote: &GitRef) -> Result<String, GitError> {
        check_arg(&remote.name, "not a branch name")?;
        let local = remote.local_name().to_owned();
        let exists = self
            .run([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{local}"),
            ])
            .is_ok();
        if exists {
            self.switch_branch(&local)?;
        } else {
            self.run(["switch", "--track", &remote.name, "--"])?;
        }
        Ok(local)
    }

    /// Creates branch `name` at `start` (HEAD when `None`) and switches to it
    /// (`git switch -c`).
    pub fn create_branch(&self, name: &str, start: Option<&str>) -> Result<(), GitError> {
        check_arg(name, "not a branch name")?;
        if !self.is_valid_branch_name(name) {
            return Err(GitError::InvalidArgument("not a valid branch name"));
        }
        let mut args = vec!["switch", "--no-track", "-c", name];
        if let Some(start) = start {
            check_arg(start, "not a revision")?;
            args.push(start);
        }
        args.push("--");
        self.run(&args).map(drop)
    }

    /// Checks out `rev` without a branch (`git switch --detach`).
    pub fn checkout_detached(&self, rev: &str) -> Result<(), GitError> {
        check_arg(rev, "not a revision")?;
        self.run(["switch", "--detach", rev, "--"]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decorations_parse_branches_and_tags() {
        let refs = parse_decorations(
            "HEAD -> refs/heads/feat/x, refs/remotes/origin/feat/x, tag: refs/tags/v1, \
             refs/remotes/origin/HEAD, refs/stash",
        );
        let names: Vec<(&str, RefKind, bool)> = refs
            .iter()
            .map(|r| (r.name.as_str(), r.kind, r.is_head))
            .collect();
        assert_eq!(
            names,
            [
                ("feat/x", RefKind::Local, true),
                ("origin/feat/x", RefKind::Remote, false),
                ("v1", RefKind::Tag, false),
            ]
        );
        assert_eq!(refs[0].full_name(), "refs/heads/feat/x");
        assert_eq!(refs[1].full_name(), "refs/remotes/origin/feat/x");
        assert_eq!(refs[2].full_name(), "refs/tags/v1");
        // A detached HEAD is no ref; nothing is nothing.
        assert!(parse_decorations("HEAD").is_empty());
        assert!(parse_decorations("").is_empty());
        assert_eq!(parse_decorations("HEAD, refs/heads/main").len(), 1);
    }

    #[test]
    fn names_git_would_read_as_options_are_refused() {
        let refused = |name: &str| {
            let revision = super::super::commit::check_rev(name).is_err();
            (check_arg(name, "not a name").is_err(), revision)
        };
        for (name, as_name, as_revision) in [
            ("", true, true),
            ("-b", true, true),
            ("--output=x", true, true),
            ("a b", true, true),
            ("x\ny", true, true),
            // What a file's place in a revision is written with.
            ("HEAD:x", false, true),
            ("feat/NT-42", false, false),
            ("HEAD~1", false, false),
        ] {
            assert_eq!(refused(name), (as_name, as_revision), "{name:?}");
        }
    }
}
