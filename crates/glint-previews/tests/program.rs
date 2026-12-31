//! The program: its four commands.

use std::path::{Component, Path};
use std::time::Duration;

use base64::Engine as _;
use glint_previews::store::{self, Painter};
use glint_previews::{colors, icons};
use glint_theme::{Theme, hex};
use glint_ui::style::sizes;
use glint_ui::{FileType, IconName};
use gpui_kit::{AssetSource as _, Pixels, Rgba};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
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
    // The same file as a light theme: what it leaves open is filled in from Glint's light one, such as
    // the terminal's green, which is the 16th color.
    let day = &theme["themes"][1];
    assert_eq!(day["label"], "Day");
    assert_eq!(day["light"], true);
    let day = day["colors"].as_str().expect("colors");
    let of = |colors: &str, at: usize| colors[at * 6..][..6].to_string();
    for (digits, glints) in [(digits, Theme::dark()), (day, Theme::light())] {
        let green = &colors::hex(&glints)[15 * 6..][..6];
        assert_eq!(of(digits, 15), green, "{digits}");
        assert_eq!(of(digits, 2), "102030", "{digits}");
    }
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
    // Patterns that lead one to the next, until the stack of the program that draws them is used up.
    let chain: String = (0..6000)
        .map(|at| {
            let next = at + 1;
            format!(r##"<pattern id="p{at}" width="1" height="1"><rect width="9" height="9" fill="url(#p{next})"/></pattern>"##)
        })
        .collect();
    let svg = |inside: &str| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{inside}</svg>"#)
    };
    let chain = svg(&format!(
        r##"{chain}<rect width="9" height="9" fill="url(#p0)"/>"##
    ));
    store.publish(&squares("icons-chain", chain.as_bytes()));
    // A picture inside an SVG: no picture at all, one whose size can be read and whose pixels cannot, an
    // SVG that is none, and one with a side of 4097 pixels.
    let png = |width: u32| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::GrayImage::new(width, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("a PNG");
        bytes.into_inner()
    };
    let mut torn = png(40);
    torn.truncate(torn.len() - 20);
    for (id, kind, bytes) in [
        ("icons-no-png", "png", b"\x89PNG\r\n\x1a\nno more".to_vec()),
        ("icons-torn", "png", torn),
        ("icons-no-svg", "svg+xml", b"<svg".to_vec()),
        ("icons-long", "png", png(4097)),
    ] {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let image =
            format!(r#"<image width="16" height="16" href="data:image/{kind};base64,{data}"/>"#);
        store.publish(&squares(id, svg(&image).as_bytes()));
    }
    // More than one pack may take of the file.
    let mut large = theme("theme-large", night());
    let label = "long ".repeat(200_001);
    let contributes = json!({ "themes": [
        { "label": label, "uiTheme": "vs-dark", "path": "themes/theme.json" }
    ] });
    large = with(large, json!({ "contributes": contributes }));
    store.publish(&large);
    // Icons that no PNG makes small, another one for each name: their picture is larger than the site takes.
    let names = icons::names();
    let mut noise = 1_u32;
    let noisy: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|name| {
            let picture = image::RgbImage::from_fn(40, 40, |_, _| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let [r, g, b, _] = noise.to_be_bytes();
                image::Rgb([r, g, b])
            });
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("a PNG");
            (format!("{}.png", name.replace('/', "")), bytes.into_inner())
        })
        .collect();
    let definitions: serde_json::Map<String, Value> = noisy
        .iter()
        .map(|(path, _)| (path.clone(), json!({ "iconPath": path })))
        .collect();
    let by_name: serde_json::Map<String, Value> = names
        .iter()
        .filter(|name| !name.ends_with('/'))
        .map(|name| (name.clone(), json!(format!("{name}.png"))))
        .collect();
    let noisy: Vec<(&str, &[u8])> = noisy
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    store.publish(&icon_pack(
        "icons-noise",
        &json!({ "iconDefinitions": definitions, "fileNames": by_name }),
        &noisy,
    ));
    // The name of a file that is not there, with commands for GitHub Actions: one on a line of its own, and
    // one of the older kind, which counts anywhere in a line.
    let command = "none\n::error::theme-first is broken\u{1b}[2J ##[error]so.svg";
    store.publish(&icon_pack("icons-command", &icon_at(command), &[]));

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
        ("icons-chain", "drawing it ended with"),
        ("icons-no-png", "any.svg: a picture inside it"),
        ("icons-torn", "any.svg: a picture inside it"),
        ("icons-no-svg", "any.svg: a picture inside it"),
        ("icons-long", "any.svg: a picture inside it"),
        ("theme-large", "more than the 1000000 that one pack may"),
        (
            "icons-command",
            r"none\n::error::theme-first is broken\u{1b}[2J ##\[error]so.svg",
        ),
        ("icons-noise", "more than the 100000 that the site takes"),
    ] {
        let name = format!("{id}-1.0.0.tar.gz: ");
        let line = complaint.lines().find(|line| line.contains(&name));
        assert!(
            line.is_some_and(|line| line.contains(reason)),
            "{id}: {complaint}"
        );
    }
    // Each pack is one line after the first one, and each reason is said once.
    assert_eq!(complaint.lines().count(), 1 + 19, "{complaint}");
    let broken = complaint.lines().find(|line| line.contains("theme-broken"));
    let broken = broken.expect("its line");
    assert_eq!(broken.matches("line 1 column").count(), 1, "{broken}");
}

/// That the file is not there is said on a line of its own, and not as the fault of a pack.
#[test]
fn a_file_that_cannot_be_written_is_said_apart() {
    let store = Store::new("nowhere");
    store.publish(&theme_pack("theme-night", "1.0.0", &night()));
    std::fs::remove_file(store.archive("theme-night", "1.0.0")).expect("removed");
    let (archives, out) = (
        store.dir.path().join("archives"),
        store.dir.path().join("none").join("out.json"),
    );
    let output = store.run(
        "make",
        &[
            "--archives",
            archives.to_str().expect("a path"),
            "--out",
            out.to_str().expect("a path"),
        ],
        false,
    );
    assert!(!output.status.success());
    let complaint = complaint(&output);
    let lines: Vec<&str> = complaint.lines().collect();
    let [head, pack, file] = lines.as_slice() else {
        panic!("{complaint}");
    };
    assert!(head.ends_with("not in the file:"), "{complaint}");
    assert!(
        pack.contains("theme-night-1.0.0.tar.gz: its archive: "),
        "{complaint}"
    );
    assert!(!pack.contains("out.json"), "{complaint}");
    assert!(file.starts_with("the file is not written: "), "{complaint}");
    assert!(file.contains("out.json: "), "{complaint}");
}

/// A drawing that never ends costs only its own pack: the program that draws it is stopped.
#[test]
fn a_pack_that_takes_too_long_is_left_out() {
    let store = Store::new("endless");
    let endless = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><filter id="f"><feTurbulence baseFrequency="0.05" numOctaves="2000000000"/></filter><rect width="16" height="16" filter="url(#f)"/></svg>"##;
    store.publish(&squares("icons-endless", endless));
    let painter = Painter {
        program: Path::new(env!("CARGO_BIN_EXE_glint-previews")),
        time: Duration::from_millis(500),
    };
    let archives = store.dir.path().join("archives");
    let (previews, left_out) = store::make(&store.index(), &archives, painter).expect("a file");
    assert!(previews.extensions.is_empty() && previews.pictures.is_empty());
    let [pack] = left_out.as_slice() else {
        panic!("{left_out:?}");
    };
    assert_eq!(pack.archive, "icons-endless-1.0.0.tar.gz");
    assert!(pack.reason.contains("took more than 500ms"), "{pack:?}");
}

/// The site refuses a file of more than 8 MB for all packs, so such a file is not made.
#[test]
fn a_file_too_large_for_the_site_is_not_made() {
    let store = Store::new("large");
    let painter = Painter {
        program: Path::new("none"),
        time: Duration::ZERO,
    };
    let (mut previews, _) = store::make(&store.index(), store.dir.path(), painter).expect("a file");
    let mut fill = |bytes: usize| {
        previews.pictures.insert("0".into(), "A".repeat(bytes));
        previews.to_json()
    };
    let rest = fill(0).expect("a small file").len();
    assert_eq!(fill(8_000_000 - rest).expect("the file").len(), 8_000_000);
    let error = fill(8_000_001 - rest).expect_err("too large");
    assert!(error.to_string().contains("8000001 bytes"), "{error}");
}

/// A link is one file for the check that a pack's files are in its folder and may be another for the
/// code that reads them.
#[cfg(unix)]
#[test]
fn a_folder_with_a_link_is_refused() {
    let dir = Dir::new("links");
    let package = json!({
        "publisher": "someone", "name": "night", "version": "1.0.0",
        "contributes": { "themes": [
            { "label": "%night%", "uiTheme": "vs-dark", "path": "./a/theme.json" }
        ] },
    });
    let folder = dir.unpacked(
        "night",
        &vec![
            file("package.json", &package),
            file("b/c/theme.json", &night()),
        ],
    );
    let secret = dir.path().join("secret.json");
    std::fs::write(&secret, r#"{ "night": "a secret" }"#).expect("written");
    for (link, target) in [
        ("a", Path::new("b/c")),
        ("package.nls.json", secret.as_path()),
    ] {
        let link = folder.join(link);
        std::os::unix::fs::symlink(target, &link).expect("a link");
        let out = dir.path().join("out.json");
        let output = run(&[
            "folder",
            folder.to_str().expect("a path"),
            "--out",
            out.to_str().expect("a path"),
        ]);
        assert!(!output.status.success() && !out.exists());
        assert!(complaint(&output).contains("is a link"));
        std::fs::remove_file(link).expect("removed");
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

/// How solid each pixel of a sample is with the glyph at `path` in its middle, `size` large in the slot
/// of a file's icon. None for a glyph that comes closer than a pixel to the sample's edge: such a one is
/// moved or made smaller.
fn shape_of(path: &str, size: Pixels) -> Option<Vec<u8>> {
    let svg = glint_ui::Assets.load(path).expect("read").expect("an icon");
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default()).expect("an SVG");
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = size / sizes::FILE_ICON * 40. / width.max(height);
    let to_middle = Transform::from_scale(scale, scale)
        .post_translate((40. - width * scale) / 2., (40. - height * scale) / 2.);
    let shape = tree
        .root()
        .abs_stroke_bounding_box()
        .transform(to_middle)
        .expect("its place");
    let free = 1.;
    if shape.left() < free
        || shape.top() < free
        || shape.right() > 40. - free
        || shape.bottom() > 40. - free
    {
        return None;
    }
    let mut tile = Pixmap::new(40, 40).expect("a sample");
    resvg::render(&tree, to_middle, &mut tile.as_mut());
    Some(tile.pixels().iter().map(|pixel| pixel.alpha()).collect())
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
            { "label": "%night%", "uiTheme": "vs-dark", "path": "./themes/theme.json" },
            { "label": "Day", "uiTheme": "vs", "path": "./themes/theme.json" },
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
    glint_ui::set_language_detector(|name| {
        glint_syntax::detect(Path::new(name)).map(glint_syntax::LanguageId::as_str)
    });
    for (ground, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let png = std::fs::read(own.join(format!("{ground}.png"))).expect("the picture");
        let picture = png_of(&png);
        // What Glint draws for each name: a glyph in a color.
        let glints = icons::names().map(|name| {
            let (glyph, color) = if name == "src/" {
                (IconName::FolderOpen.path(), theme.text.muted)
            } else if name.ends_with('/') {
                (IconName::Folder.path(), theme.text.muted)
            } else {
                let kind = FileType::from_path(&name);
                (kind.icon_path().into(), kind.color(&theme))
            };
            (name, glyph.to_string(), color)
        });
        let mut compared = Vec::new();
        for (name, glyph, color) in &glints {
            let tile = sample(&picture, name);
            // The glyph that Glint has for the name, as large as Glint draws it.
            let size = if name.ends_with('/') {
                sizes::ICON_SM
            } else {
                sizes::FILE_GLYPH
            };
            if let Some(shape) = shape_of(glyph, size) {
                let differs =
                    |(pixel, solid): (&image::Rgba<u8>, u8)| pixel.0[3].abs_diff(solid) > 2;
                assert!(
                    !tile.pixels().zip(shape).any(differs),
                    "{ground} {name} is not {glyph}"
                );
                compared.push(name.as_str());
            }
            let solid = tile.pixels().find(|pixel| pixel.0[3] == 255);
            let [r, g, b, _] = solid
                .unwrap_or_else(|| panic!("{ground} {name}: nothing"))
                .0;
            let found = Rgba::from(hex(u32::from_be_bytes([0, r, g, b])));
            assert_eq!(found, Rgba::from(*color), "{ground} {name}");
            // Two names have one drawing where they have one glyph in one color, and only there.
            for (other, others_glyph, others_color) in &glints {
                assert_eq!(
                    tile == sample(&picture, other),
                    (glyph, color) == (others_glyph, others_color),
                    "{ground} {name} {other}"
                );
            }
            // No glyph is cut at the edge of its sample.
            for at in 0..40 {
                for (x, y) in [(0, at), (39, at), (at, 0), (at, 39)] {
                    assert_eq!(tile.get_pixel(x, y).0[3], 0, "{ground} {name} {x} {y}");
                }
            }
        }
        // Both folders and most files: few glyphs stick out of their slot.
        assert!(compared.contains(&"src/"), "{compared:?}");
        assert!(compared.contains(&"node_modules/"), "{compared:?}");
        assert!(compared.len() > 20, "{compared:?}");
    }
}
