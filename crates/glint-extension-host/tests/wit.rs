//! The guest crate's WIT files are the host's, word for word.

use std::path::Path;

#[test]
fn the_guest_has_the_same_worlds() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let guest = root.join("../../infra/extensions-registry/api/wit");
    for version in ["v0.1", "v0.2", "v0.3"] {
        let world = |folder: &Path| {
            std::fs::read_to_string(folder.join(version).join("extension.wit"))
                .unwrap_or_else(|error| panic!("{} in {}: {error}", version, folder.display()))
        };
        assert!(
            world(&root.join("wit")) == world(&guest),
            "infra/extensions-registry/api/wit/{version}/extension.wit must be the same as \
             crates/glint-extension-host/wit/{version}/extension.wit"
        );
    }
}
