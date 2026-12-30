//! The guest crate's WIT file is the host's, word for word.

use std::path::Path;

#[test]
fn the_guest_has_the_same_world() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let host = root.join("wit").join("v0.1").join("extension.wit");
    let guest = root
        .join("..")
        .join("..")
        .join("infra")
        .join("extensions-registry")
        .join("api")
        .join("wit")
        .join("extension.wit");
    let host = std::fs::read_to_string(&host).expect("the host's world");
    let guest = std::fs::read_to_string(&guest).expect("the guest crate's world");
    assert!(
        host == guest,
        "infra/extensions-registry/api/wit/extension.wit must be the same as \
         crates/glint-extension-host/wit/v0.1/extension.wit"
    );
}
