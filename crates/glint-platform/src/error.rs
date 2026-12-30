//! An error that can be handed to several readers.

use std::error::Error;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// A system's or a parser's error inside an error type that is cloned or compared: those
/// errors are neither, and their text alone would lose the kind and the position. Two are
/// equal when they say the same.
#[derive(Debug)]
pub struct Shared<E>(Arc<E>);

impl<E> From<E> for Shared<E> {
    fn from(error: E) -> Self {
        Self(Arc::new(error))
    }
}

impl<E> Clone for Shared<E> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<E> Deref for Shared<E> {
    type Target = E;

    fn deref(&self) -> &E {
        &self.0
    }
}

impl<E: fmt::Display> PartialEq for Shared<E> {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_string() == other.0.to_string()
    }
}

impl<E: fmt::Display> Eq for Shared<E> {}

impl<E: fmt::Display> fmt::Display for Shared<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<E: Error + 'static> Error for Shared<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.0)
    }
}

/// An error of a kind only the caller knows (a keychain the app chose, a browser it opens),
/// inside an error type that is cloned or compared. Two are equal when they say the same.
#[derive(Clone, Debug)]
pub struct AnyError(Arc<dyn Error + Send + Sync>);

impl AnyError {
    /// `error`, kept whole: its kind is found again through [`Error::source`].
    pub fn new(error: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self(Arc::from(error.into()))
    }
}

impl PartialEq for AnyError {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_string() == other.0.to_string()
    }
}

impl Eq for AnyError {}

impl fmt::Display for AnyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for AnyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ways to hand one error on: it says the same, and a reader can still ask what it is.
    #[test]
    fn a_shared_error_keeps_its_kind_and_its_source() {
        let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (shared, any) = (Shared::from(denied()), AnyError::new(denied()));
        assert_eq!(shared.kind(), denied().kind());
        for error in [&shared as &dyn Error, &any] {
            let source = error.source().expect("what it holds");
            let source = source.downcast_ref::<std::io::Error>();
            let source = source.expect("the system's own error");
            assert_eq!(source.kind(), denied().kind());
            assert_eq!(error.to_string(), denied().to_string());
        }
        // Two are equal when they say the same.
        assert_eq!(shared, Shared::from(denied()));
        assert_eq!(any, AnyError::new(denied()));
        assert_ne!(any, AnyError::new("no keychain"));
    }
}
