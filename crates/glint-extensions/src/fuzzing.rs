//! The bodies of the fuzz targets for what this crate reads from outside: `.vsix` archives, VS Code
//! and Glint extension manifests, TextMate grammars, panel responses and the store's index. `fuzz/` calls them under libFuzzer, and
//! this crate's tests replay the inputs kept in `fuzz/regressions/` through the same bodies. Each
//! one only has to return: a panic, a hang or a huge allocation is the finding.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use std::path::Path;

use crate::glint::download::System;
use crate::glint::manifest::{Host, Manifest as GlintManifest};
use crate::manifest::Manifest;
use crate::store::index;

/// Keeps `value` from being optimized away: the target looks at what it parsed, as Glint would.
fn seen<T>(value: T) {
    std::hint::black_box(&value);
}

/// The text of `data`, as a reader that took bytes from a file would see it.
fn text(data: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(data)
}

/// A Glint that knows two languages, so `languages` checks have something to match.
fn host() -> Host {
    Host::this_glint(vec![
        ("rust".to_string(), "Rust".to_string()),
        ("python".to_string(), "Python".to_string()),
    ])
}

/// The folder a manifest is read as being in. Parsing only joins paths to it and reads no file,
/// so it need not exist.
const DIR: &str = "/fuzz/extension";

/// `vsix`: a `.vsix` archive, as `glint_extensions::install` opens one.
pub fn vsix(data: &[u8]) {
    seen(crate::vsix::read_file(data, "extension/package.json"));
    seen(crate::vsix::read_file(data, "extension.vsixmanifest"));
}

/// `vscode_manifest`: a `package.json`, and after the first NUL byte its `package.nls.json`.
pub fn vscode_manifest(data: &[u8]) {
    let text = text(data);
    let (package, nls) = match text.split_once('\0') {
        Some((package, nls)) => (package, Some(nls)),
        None => (&*text, None),
    };
    seen(Manifest::parse(Path::new(DIR), package, nls));
}

/// `glint_manifest`: a `glint-extension.json`.
pub fn glint_manifest(data: &[u8]) {
    let host = host();
    if let Ok(manifest) = GlintManifest::parse(Path::new(DIR), &text(data), &host) {
        seen(manifest.is_connector());
        for server in &manifest.mcp_servers {
            seen(server.is_remote());
            seen(server.host());
        }
    }
}

/// `textmate`: the JSON grammar contributed by one language pack.
pub fn textmate(data: &[u8]) {
    crate::glint::manifest::fuzz_grammar(&text(data));
}

/// `extension_panel`: a guest's response to a snapshot containing a task and a question.
pub fn extension_panel(data: &[u8]) {
    use crate::glint::manifest::{PanelAccess, PanelContribution};
    use crate::glint::panel::View;
    if let Ok(value) = serde_json::from_slice(data) {
        let panel = PanelContribution {
            id: "demo.show".into(),
            title: "Demo".into(),
            ru: None,
            status_bar: true,
            access: vec![
                PanelAccess::Chats,
                PanelAccess::Reply,
                PanelAccess::Tasks,
                PanelAccess::Notifications,
                PanelAccess::Storage,
            ],
        };
        seen(View::read(value, &panel, |id| match id {
            "task" => Some(false),
            "question" => Some(true),
            _ => None,
        }));
    }
}

/// `store_index`: the store's signed index, read past its signature, then asked what Glint asks
/// of it.
///
/// The index is a string inside the file's JSON, where a changed byte breaks the escaping sooner
/// than it says anything new. So the input is also read as the index alone, wrapped here.
pub fn store_index(data: &[u8]) {
    let text = text(data);
    let wrapped = serde_json::json!({ "payload": &*text, "signature": "" }).to_string();
    for file in [&*text, &wrapped] {
        if let Ok(index) = index::read_unchecked(file) {
            ask(&index);
        }
    }
}

/// What the Store page and the updates ask of an index.
fn ask(index: &index::Index) {
    let host = host();
    for entry in &index.extensions {
        for system in System::ALL {
            seen(index.choose(&entry.id, &host, system));
        }
        for version in &entry.versions {
            seen(version.semver());
            seen(version.read(&host));
        }
        seen(entry.keywords());
        seen(entry.languages());
        seen(entry.mcp_tools());
    }
}

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod replay;

#[cfg(test)]
mod tests {
    use super::replay;

    const HERE: &str = env!("CARGO_MANIFEST_DIR");

    #[test]
    fn fuzz_regressions_do_not_panic() {
        replay::replay(HERE, "vsix", super::vsix);
        replay::replay(HERE, "vscode_manifest", super::vscode_manifest);
        replay::replay(HERE, "glint_manifest", super::glint_manifest);
        replay::replay(HERE, "textmate", super::textmate);
        replay::replay(HERE, "extension_panel", super::extension_panel);
        replay::replay(HERE, "store_index", super::store_index);
    }
}
