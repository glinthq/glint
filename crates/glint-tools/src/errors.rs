//! Errors of this crate's background work: `anyhow`, whose `Display` is the text a surface shows,
//! with the library's own error kept under it.

use anyhow::Error;
use glint_project::git::GitError;

/// `error` said the way `text` says it; the error itself stays its source.
pub fn saying<E>(error: E, text: impl FnOnce(&E) -> String) -> Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    let text = text(&error);
    Error::new(error).context(text)
}

/// git's refusal in its own words ([`GitError::words`]).
pub fn in_git_words(error: GitError) -> Error {
    saying(error, GitError::words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_shown_keeps_the_error_under_it() {
        let error = in_git_words(GitError::Command {
            args: "push -q origin main".into(),
            code: Some(1),
            stderr: "remote: the branch is protected\n".into(),
        });
        assert_eq!(error.to_string(), "remote: the branch is protected");
        assert!(matches!(
            error.downcast_ref::<GitError>(),
            Some(GitError::Command { code: Some(1), .. })
        ));
    }
}
