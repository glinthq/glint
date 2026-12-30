//! The versions of Glint's extension API this host gives.

use crate::LoadError;

/// A version of Glint's extension API.
///
/// Each released version stays in the host for good: a later one is added beside it,
/// and an extension's manifest says which one it was built for (`code.api`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Api {
    /// `glint:extension@0.1.0`: language-server hooks and commands.
    V0_1,
}

impl Api {
    /// Every version this host gives, oldest first.
    pub const ALL: [Api; 1] = [Api::V0_1];

    /// The newest version this host gives.
    pub const NEWEST: Api = Api::V0_1;

    /// The version as a manifest's `code.api` writes it: `0.1`.
    pub fn name(self) -> &'static str {
        match self {
            Api::V0_1 => "0.1",
        }
    }

    /// The version `text` names: a manifest's `0.1`, or a WIT package's `0.1.0`.
    ///
    /// A version this host does not give is an error: [`LoadError::NeedsNewerGlint`]
    /// when it is newer than every version here, [`LoadError::UnknownApi`] otherwise.
    pub fn parse(text: &str) -> Result<Api, LoadError> {
        let wanted = numbers(text);
        if let Some(wanted) = wanted {
            if let Some(api) = Api::ALL.into_iter().find(|api| api.numbers() == wanted) {
                return Ok(api);
            }
            if wanted > Api::NEWEST.numbers() {
                return Err(LoadError::NeedsNewerGlint {
                    api: text.to_string(),
                });
            }
        }
        Err(LoadError::UnknownApi {
            api: text.to_string(),
        })
    }

    fn numbers(self) -> (u64, u64, u64) {
        match self {
            Api::V0_1 => (0, 1, 0),
        }
    }
}

/// `major.minor` or `major.minor.patch` as numbers; a missing patch is 0.
fn numbers(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = match parts.next() {
        Some(patch) => patch.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_read_as_manifests_and_wit_write_them() {
        assert_eq!(Api::parse("0.1"), Ok(Api::V0_1));
        assert_eq!(Api::parse("0.1.0"), Ok(Api::V0_1));
        assert!(matches!(
            Api::parse("0.2"),
            Err(LoadError::NeedsNewerGlint { .. })
        ));
        assert!(matches!(
            Api::parse("1.0.0"),
            Err(LoadError::NeedsNewerGlint { .. })
        ));
        assert!(matches!(
            Api::parse("0.0.9"),
            Err(LoadError::UnknownApi { .. })
        ));
        assert!(matches!(
            Api::parse("one"),
            Err(LoadError::UnknownApi { .. })
        ));
    }
}
