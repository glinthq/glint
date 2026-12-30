//! The repository's `CHANGELOG.md` is what every build shows as its release
//! notes, so it must parse, and the version being built must have its notes.

use glint_update::Version;
use glint_update::notes;

/// The file as the app compiles it in. `include_str!` rather than a path read at
/// run time: a path baked in from `CARGO_MANIFEST_DIR` keeps pointing at the old
/// place when the checkout moves and cargo reuses the test binary.
fn changelog() -> String {
    include_str!("../../../CHANGELOG.md").to_owned()
}

#[test]
fn has_the_workspace_version() {
    let version = Version::parse(env!("CARGO_PKG_VERSION")).expect("workspace version");
    let notes = notes::parse(&changelog()).expect("CHANGELOG.md parses");
    assert!(
        notes.get(&version).is_some(),
        "CHANGELOG.md has no section for {version}: write its notes with the version bump"
    );
}
