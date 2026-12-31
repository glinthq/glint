//! What a pull request of a worktree's branch needs to know from git: the remote the base branch
//! comes from and the base's name there, whether that remote has the base and the branch, and how
//! many of the branch's commits it does not have yet.
//!
//! Everything is read from the repository's own configuration and remote-tracking branches:
//! nothing goes over the network. A remote-tracking branch is what git knew at the last fetch
//! or push, which is what the Git tool shows too.

use super::commit::check_rev;
use super::worktree::commits_between;
use super::{GitError, Repository};

/// Where a worktree's branch would be proposed, and what of it the remote has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Publish {
    /// The remote: the base branch's upstream's, else `origin`. `None` when the
    /// repository has no such remote.
    pub remote: Option<String>,
    /// That remote's URL, as git reads it (its `insteadOf` rules applied).
    pub url: Option<String>,
    /// The base branch as the remote names it: its upstream's branch, else its own name.
    /// `None` for a chat that started from a detached commit.
    pub base: Option<String>,
    /// The remote has the base, as far as git knows (its remote-tracking branch is there).
    pub base_on_remote: bool,
    /// The remote has the worktree's branch (it was pushed, or fetched).
    pub pushed: bool,
    /// The branch's commits the remote does not have: since its remote-tracking branch when
    /// it was pushed, else since `since` (where the chat started).
    pub unpushed: u32,
}

/// The value of the configuration key `key`, `None` when it is not set.
fn config(repo: &Repository, key: &str) -> Result<Option<String>, GitError> {
    let output = repo.run_raw(["config", "--get", key])?;
    if !output.status.success() {
        return Ok(None);
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((!value.is_empty()).then_some(value))
}

/// Whether the ref `name` (`refs/remotes/origin/main`) is there.
fn has_ref(repo: &Repository, name: &str) -> bool {
    repo.run(["show-ref", "--verify", "--quiet", name]).is_ok()
}

/// The remote and the branch there that `branch`'s upstream is (`branch.<name>.remote` and
/// `branch.<name>.merge`); `None` when it has none, or tracks a branch of this repository.
pub fn upstream_of(repo: &Repository, branch: &str) -> Result<Option<(String, String)>, GitError> {
    check_rev(branch)?;
    let Some(remote) = config(repo, &format!("branch.{branch}.remote"))? else {
        return Ok(None);
    };
    if remote == "." || remote.starts_with('-') {
        return Ok(None);
    }
    let merge = config(repo, &format!("branch.{branch}.merge"))?;
    let name = merge
        .as_deref()
        .map(|merge| {
            merge
                .strip_prefix("refs/heads/")
                .unwrap_or(merge)
                .to_owned()
        })
        .unwrap_or_else(|| branch.to_owned());
    Ok(Some((remote, name)))
}

/// What a pull request of `branch` (checked out in `worktree`) into `base` needs to know:
/// the remote, its URL, the base's name there, and what the remote has. `since` is where the
/// chat started, for the count of a branch never pushed.
pub fn publish_state(
    worktree: &Repository,
    branch: &str,
    base: Option<&str>,
    since: &str,
) -> Result<Publish, GitError> {
    publish_state_at(worktree, branch, "HEAD", base, since)
}

/// [`publish_state`] for a branch whose last commit is `tip`, checked out nowhere here.
pub fn publish_state_at(
    worktree: &Repository,
    branch: &str,
    tip: &str,
    base: Option<&str>,
    since: &str,
) -> Result<Publish, GitError> {
    check_rev(branch)?;
    check_rev(since)?;
    let upstream = match base {
        Some(base) => upstream_of(worktree, base)?,
        None => None,
    };
    let remote_name = upstream
        .as_ref()
        .map_or("origin", |(remote, _)| remote.as_str())
        .to_owned();
    let url = worktree.remote_url(&remote_name)?;
    let remote = url.is_some().then(|| remote_name.clone());
    let base_name = match (&upstream, base) {
        (Some((_, name)), _) => Some(name.clone()),
        (None, Some(base)) => Some(base.to_owned()),
        (None, None) => None,
    };
    let tracking = |name: &str| format!("refs/remotes/{remote_name}/{name}");
    let base_on_remote = remote.is_some()
        && base_name
            .as_deref()
            .is_some_and(|name| check_rev(name).is_ok() && has_ref(worktree, &tracking(name)));
    let pushed = remote.is_some() && has_ref(worktree, &tracking(branch));
    let unpushed = if pushed {
        commits_between(worktree, &tracking(branch), tip)?
    } else {
        commits_between(worktree, since, tip)?
    };
    Ok(Publish {
        remote,
        url,
        base: base_name,
        base_on_remote,
        pushed,
        unpushed,
    })
}

/// The subjects of the commits from `since` to `HEAD`, oldest first: what a pull request's
/// description starts from.
pub fn subjects(repo: &Repository, since: &str) -> Result<Vec<String>, GitError> {
    subjects_to(repo, since, "HEAD")
}

/// [`subjects`] up to the commit `tip`.
pub fn subjects_to(repo: &Repository, since: &str, tip: &str) -> Result<Vec<String>, GitError> {
    check_rev(since)?;
    check_rev(tip)?;
    let text = repo.run_text([
        "log",
        "--reverse",
        "--format=%s",
        &format!("{since}..{tip}"),
        "--",
    ])?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, commit_all, git, init_repo, repo};

    #[test]
    fn what_the_remote_has() {
        // A project with a commit on main, an empty `origin`, and a worktree on `glint/x` with a
        // commit of its own.
        let tmp = init_repo("publish");
        tmp.write("a.txt", "a\n");
        commit_all(&tmp, "init");
        let since = git(&tmp, &["rev-parse", "HEAD"]).trim().to_owned();
        let bare = TempDir::new("publish-bare");
        git(&bare, &["init", "-q", "--bare"]);
        let url = bare.path().to_str().expect("utf8");
        git(&tmp, &["worktree", "add", "-q", "-b", "glint/x", ".wt"]);
        let worktree = tmp.path().join(".wt");
        tmp.write(".wt/b.txt", "b\n");
        commit_all(&worktree, "b");
        let wt = repo(&worktree);
        let state = |base| publish_state(&wt, "glint/x", base, &since).expect("read");
        let on = |remote: &str, base: &str| Publish {
            remote: Some(remote.into()),
            url: Some(url.into()),
            base: Some(base.into()),
            base_on_remote: true,
            pushed: false,
            unpushed: 1,
        };

        // No remote: nowhere to propose to.
        let nowhere = Publish {
            remote: None,
            url: None,
            base_on_remote: false,
            ..on("", "main")
        };
        assert_eq!(state(Some("main")), nowhere);
        // main never pushed: by its own name, and not there.
        git(&tmp, &["remote", "add", "origin", url]);
        let unpushed = Publish {
            base_on_remote: false,
            ..on("origin", "main")
        };
        assert_eq!(state(Some("main")), unpushed);
        // Pushed, with its upstream set.
        git(&tmp, &["push", "-q", "-u", "origin", "main"]);
        assert_eq!(state(Some("main")), on("origin", "main"));
        let upstream = upstream_of(&repo(&tmp), "main").expect("read");
        assert_eq!(upstream, Some(("origin".into(), "main".into())));

        // The branch pushed: nothing to push, then one commit more.
        git(&worktree, &["push", "-q", "-u", "origin", "glint/x"]);
        let pushed = |unpushed| Publish {
            pushed: true,
            unpushed,
            ..on("origin", "main")
        };
        assert_eq!(state(Some("main")), pushed(0));
        tmp.write(".wt/c.txt", "c\n");
        commit_all(&worktree, "c");
        assert_eq!(state(Some("main")), pushed(1));
        assert_eq!(subjects(&wt, &since).expect("read"), ["b", "c"]);

        // A detached start has no base to propose into.
        let detached = Publish {
            base: None,
            base_on_remote: false,
            ..pushed(1)
        };
        assert_eq!(state(None), detached);

        // main tracks `trunk` of another remote: that remote, and that name. It has not the branch,
        // so its commits count from where the chat started.
        git(&tmp, &["remote", "add", "upstream", url]);
        git(&tmp, &["push", "-q", "upstream", "main:trunk"]);
        let track = "--set-upstream-to=upstream/trunk";
        git(&tmp, &["branch", "-q", track, "main"]);
        let upstream = Publish {
            unpushed: 2,
            ..on("upstream", "trunk")
        };
        assert_eq!(state(Some("main")), upstream);
    }
}
