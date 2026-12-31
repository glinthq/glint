//! The program: its four commands.

use std::path::{Component, Path};

use glint_previews::{colors, icons};
use glint_theme::{Theme, hex};
use glint_ui::FileType;
use gpui_kit::Rgba;
use serde_json::{Value, json};

use crate::support::{
    Dir, Files, Store, complaint, file, icon_pack, manifest, night, picture, png_of, run, said,
    sample, square, theme_pack,
};

fn squares(id: &str, icon: &[u8]) -> Files {
    let theme = json!({ "iconDefinitions": { "any": { "iconPath": "any.svg" } }, "file": "any" });
    icon_pack(id, &theme, &[("any.svg", icon)])
}

/// The pack `files` with other fields in its manifest.
fn with(mut files: Files, fields: Value) -> Files {
    let mut manifest: Value = serde_json::from_slice(&files[0].1).expect("a manifest");
    for (key, value) in fields.as_object().expect("fields") {
        manifest[key] = value.clone();
    }
    files[0].1 = manifest.to_string().into_bytes();
    files
}

#[test]
fn list_names_what_the_site_shows() {
    let store = Store::new("list");
    let themes = |id: &str, version: &str| store.publish(&theme_pack(id, version, &night()));
    // The newest version that is no pre-release.
    themes("theme-new", "1.9.0");
    themes("theme-new", "1.10.0");
    themes("theme-new", "2.0.0-beta.1");
    // The newest is withdrawn; then every one is.
    themes("theme-back", "1.0.0");
    themes("theme-back", "1.1.0");
    store
        .stand_in
        .withdraw("theme-back", &["1.1.0"], "malicious");
    themes("theme-gone", "1.0.0");
    store.stand_in.withdraw("theme-gone", &["*"], "malicious");
    themes("theme-soon", "1.0.0-rc.1");
    // The site shows no version without a name.
    themes("theme-named", "1.0.0");
    let nameless = theme_pack("theme-named", "1.1.0", &night());
    store.publish(&with(nameless, json!({ "name": "" })));
    store.publish(&squares("icons-squares", &square("#ff0000")));
    // No pack any more, an empty list, and no pack at all.
    let other = |id: &str, version: &str, contributes: Value| {
        store.publish(&vec![file(
            "glint-extension.json",
            &manifest(id, version, contributes),
        )]);
    };
    themes("theme-was", "1.0.0");
    other("theme-was", "1.1.0", json!({}));
    other(
        "theme-none",
        "1.0.0",
        json!({ "themes": [], "iconThemes": [] }),
    );
    other(
        "words",
        "1.0.0",
        json!({ "snippets": [{ "language": "rust", "path": "a.json" }] }),
    );

    let output = store.run("list", &[], false);
    let mut names: Vec<String> = said(&output).lines().map(str::to_string).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "icons-squares-1.0.0.tar.gz",
            "theme-back-1.0.0.tar.gz",
            "theme-named-1.0.0.tar.gz",
            "theme-new-1.10.0.tar.gz",
        ]
    );
}

#[test]
fn make_is_repeatable() {
    let store = Store::new("make");
    store.publish(&theme_pack("theme-night", "1.2.0", &night()));
    // For a Glint that is not there yet.
    let newer = theme_pack("theme-newer", "1.0.0", &night());
    store.publish(&with(newer, json!({ "glint": ">=99.1.0" })));
    store.publish(&squares("icons-one", &square("#ff0000")));
    store.publish(&squares("icons-two", &square("#ff0000")));

    let (output, first) = store.make();
    said(&output);
    let (output, second) = store.make();
    said(&output);
    assert_eq!(first, second);

    let made: Value = serde_json::from_slice(&first).expect("JSON");
    let keys: Vec<&String> = made.as_object().expect("an object").keys().collect();
    assert_eq!(keys.len(), 5, "{keys:?}");
    assert_eq!(made["format"], 1);
    assert_eq!(made["colors"], json!(colors::names()));
    assert_eq!(made["samples"], json!(icons::names()));
    let extensions = &made["extensions"];
    assert_eq!(extensions.as_object().expect("packs").len(), 4);
    let theme = &extensions["theme-night"];
    assert_eq!(theme["version"], "1.2.0");
    assert_eq!(theme["themes"][0]["label"], "Night");
    assert_eq!(theme["themes"][0]["light"], false);
    // The third color is the editor's, the 23rd the keyword's: half red over it.
    let digits = theme["themes"][0]["colors"].as_str().expect("colors");
    assert_eq!(digits.len(), 29 * 6);
    assert_eq!(
        (&digits[2 * 6..3 * 6], &digits[22 * 6..23 * 6]),
        ("102030", "881018")
    );
    assert!(theme.get("icons").is_none());
    assert_eq!(extensions["theme-newer"]["themes"], theme["themes"]);

    let icons = &extensions["icons-one"]["icons"][0];
    assert_eq!(icons["id"], "icons-one");
    assert_eq!(icons["label"], "Squares");
    assert_eq!(icons["count"], 1);
    // Both packs have the same drawing, and each of its two grounds has its own folders.
    let pictures = made["pictures"].as_object().expect("pictures");
    assert_eq!(pictures.len(), 2);
    for ground in ["dark", "light"] {
        assert_eq!(icons[ground], extensions["icons-two"]["icons"][0][ground]);
        picture(&made, &icons[ground]);
    }
    for name in pictures.keys() {
        assert!(name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

/// A path that leads from any folder to `file`.
fn way_out(file: &Path) -> String {
    let names = file.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_str().expect("a name").to_string()),
        _ => None,
    });
    let up = std::iter::repeat_n("..".to_string(), 40);
    up.chain(names).collect::<Vec<_>>().join("/")
}

#[test]
fn a_bad_pack_holds_nobody() {
    let store = Store::new("bad");
    let outside = Dir::new("outside");
    let secret = |name: &str, bytes: &[u8]| {
        let path = outside.path().join(name);
        std::fs::write(&path, bytes).expect("a file");
        way_out(&path)
    };
    let theme_outside = secret("theme.json", night().to_string().as_bytes());
    let icon_outside = secret("icon.svg", &square("#ff0000"));
    let icon_at =
        |path: &str| json!({ "iconDefinitions": { "any": { "iconPath": path } }, "file": "any" });
    let theme = |id: &str, theme: Value| theme_pack(id, "1.0.0", &theme);

    store.publish(&theme("theme-first", night()));
    for id in ["theme-missing", "theme-short", "theme-other"] {
        store.publish(&theme(id, night()));
    }
    std::fs::remove_file(store.archive("theme-missing", "1.0.0")).expect("removed");
    let short = store.archive("theme-short", "1.0.0");
    let mut bytes = std::fs::read(&short).expect("the archive");
    bytes.pop();
    std::fs::write(&short, bytes).expect("written");
    let other = store.archive("theme-other", "1.0.0");
    let mut bytes = std::fs::read(&other).expect("the archive");
    *bytes.last_mut().expect("a byte") ^= 1;
    std::fs::write(&other, bytes).expect("written");

    store.publish(&theme(
        "theme-includes-out",
        json!({ "include": theme_outside }),
    ));
    store.publish(&theme(
        "theme-rules-out",
        json!({ "tokenColors": theme_outside }),
    ));
    store.publish(&theme(
        "theme-no-include",
        json!({ "include": "./none.json" }),
    ));
    let mut broken = theme("theme-broken", night());
    broken[1].1 = b"{ \"colors\": ".to_vec();
    store.publish(&broken);
    store.publish(&icon_pack("icons-out", &icon_at(&icon_outside), &[]));
    store.publish(&icon_pack("icons-missing", &icon_at("none.svg"), &[]));
    store.publish(&squares("icons-svg", b"<svg"));
    store.publish(&icon_pack(
        "icons-png",
        &icon_at("any.png"),
        &[("any.png", b"\x89PNG\r\n\x1a\nno more")],
    ));
    store.publish(&squares("icons-good", &square("#ff0000")));
    store.publish(&theme("theme-last", night()));

    let (output, bytes) = store.make();
    let complaint = complaint(&output);
    assert!(!output.status.success(), "{complaint}");
    let made: Value = serde_json::from_slice(&bytes).expect("JSON");
    let mut good: Vec<&String> = made["extensions"]
        .as_object()
        .expect("packs")
        .keys()
        .collect();
    good.sort();
    assert_eq!(good, ["icons-good", "theme-first", "theme-last"]);
    for (id, reason) in [
        ("theme-missing", "its archive"),
        ("theme-short", "is not the one that the index lists"),
        ("theme-other", "is not the one that the index lists"),
        ("theme-includes-out", "outside the extension's folder"),
        ("theme-rules-out", "outside the extension's folder"),
        ("theme-no-include", "themes"),
        ("theme-broken", "themes"),
        ("icons-out", "outside the extension's folder"),
        ("icons-missing", "none.svg"),
        ("icons-svg", "any.svg"),
        ("icons-png", "any.png"),
    ] {
        let name = format!("{id}-1.0.0.tar.gz: ");
        let line = complaint.lines().find(|line| line.contains(&name));
        assert!(
            line.is_some_and(|line| line.contains(reason)),
            "{id}: {complaint}"
        );
    }
}

#[test]
fn a_strange_index_is_refused() {
    let store = Store::new("strange");
    store.publish(&theme_pack("theme-night", "1.0.0", &night()));
    let out = store.dir.path().join("strange.json");
    let archives = store.dir.path().join("archives");
    let make = [
        "--archives",
        archives.to_str().expect("a path"),
        "--out",
        out.to_str().expect("a path"),
    ];
    // Without `--key` the index has to be the store's own.
    for output in [store.run("list", &[], true), store.run("make", &make, true)] {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(
            complaint(&output).contains("signature"),
            "{}",
            complaint(&output)
        );
    }
    assert!(!out.exists());
    said(&store.run("list", &[], false));
}

#[test]
fn folder_and_own() {
    // The same theme, from the store and from an extension of VS Code with its label elsewhere.
    let store = Store::new("folder");
    store.publish(&theme_pack("theme-night", "1.0.0", &night()));
    let (output, bytes) = store.make();
    said(&output);
    let made: Value = serde_json::from_slice(&bytes).expect("JSON");
    let package = json!({
        "publisher": "someone", "name": "night", "version": "3.2.1",
        "contributes": { "themes": [
            { "label": "%night%", "uiTheme": "vs-dark", "path": "./themes/theme.json" }
        ] },
    });
    let files = vec![
        file("package.json", &package),
        file("package.nls.json", &json!({ "night": "Night" })),
        file("themes/theme.json", &night()),
    ];
    let folder = store.dir.unpacked("night", &files);
    let out = store.dir.path().join("night.json");
    let (folder, out) = (
        folder.to_str().expect("a path"),
        out.to_str().expect("a path"),
    );
    said(&run(&["folder", folder, "--out", out]));
    let alone: Value =
        serde_json::from_slice(&std::fs::read(out).expect("the file")).expect("JSON");
    assert_eq!(
        alone,
        json!({ "version": "3.2.1", "themes": made["extensions"]["theme-night"]["themes"] })
    );

    let own = store.dir.path().join("own");
    said(&run(&["own", "--out", own.to_str().expect("a path")]));
    for (ground, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let png = std::fs::read(own.join(format!("{ground}.png"))).expect("the picture");
        let picture = png_of(&png);
        let color_of = |name: &str| {
            let tile = sample(&picture, name);
            let solid = tile.pixels().find(|pixel| pixel.0[3] == 255);
            let [r, g, b, _] = solid
                .unwrap_or_else(|| panic!("{ground} {name}: nothing"))
                .0;
            Rgba::from(hex(u32::from_be_bytes([0, r, g, b])))
        };
        for name in icons::names() {
            color_of(&name);
        }
        assert_eq!(
            color_of("lib.rs"),
            Rgba::from(FileType::from_language("rust").color(&theme))
        );
        assert_eq!(color_of("docs/"), Rgba::from(theme.text.muted));
    }
}
