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
    /// `glint:extension@0.2.0`: 0.1, and files shown as pictures.
    V0_2,
    /// `glint:extension@0.3.0`: 0.2, and a view may edit its own file.
    V0_3,
}

impl Api {
    /// Every version this host gives, oldest first.
    pub const ALL: [Api; 3] = [Api::V0_1, Api::V0_2, Api::V0_3];

    /// The newest version this host gives.
    pub const NEWEST: Api = Api::V0_3;

    /// The version as a manifest's `code.api` writes it: `0.1`.
    pub fn name(self) -> &'static str {
        match self {
            Api::V0_1 => "0.1",
            Api::V0_2 => "0.2",
            Api::V0_3 => "0.3",
        }
    }

    /// The version `text` names: a manifest's `0.1`, or a WIT package's `0.1.0`.
    ///
    /// A version this host does not give is an error: [`LoadError::NeedsNewerGlint`]
    /// when it is newer than every version here, [`LoadError::UnknownApi`] otherwise.
    pub fn parse(text: &str) -> Result<Api, LoadError> {
        Self::parse_up_to(text, Self::NEWEST)
    }

    fn parse_up_to(text: &str, newest: Api) -> Result<Api, LoadError> {
        let wanted = numbers(text);
        if let Some(wanted) = wanted {
            if wanted > newest.numbers() {
                return Err(LoadError::NeedsNewerGlint {
                    api: text.to_string(),
                });
            }
            if let Some(api) = Api::ALL.into_iter().find(|api| api.numbers() == wanted) {
                return Ok(api);
            }
        }
        Err(LoadError::UnknownApi {
            api: text.to_string(),
        })
    }

    fn numbers(self) -> (u64, u64, u64) {
        match self {
            Api::V0_1 => (0, 1, 0),
            Api::V0_2 => (0, 2, 0),
            Api::V0_3 => (0, 3, 0),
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
    fn editable_views_need_a_newer_glint_than_the_last_release() {
        assert!(matches!(
            Api::parse_up_to("0.3", Api::V0_2),
            Err(LoadError::NeedsNewerGlint { .. })
        ));
        assert_eq!(Api::parse("0.3"), Ok(Api::V0_3));
        assert_eq!(Api::parse("0.3.0"), Ok(Api::V0_3));
    }

    #[test]
    fn versions_read_as_manifests_and_wit_write_them() {
        assert_eq!(Api::parse("0.1"), Ok(Api::V0_1));
        assert_eq!(Api::parse("0.1.0"), Ok(Api::V0_1));
        assert_eq!(Api::parse("0.2"), Ok(Api::V0_2));
        assert_eq!(Api::parse("0.2.0"), Ok(Api::V0_2));
        assert!(matches!(
            Api::parse("0.4"),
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
