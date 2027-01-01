//! The 30 samples of an icon pack.

use std::path::Path;

use glint_previews::icons;
use image::{Rgba, RgbaImage};
use serde_json::json;

use crate::support::{Dir, icon_pack, picture, png_of, sample, square};

const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

fn has_a_drawing(tile: &RgbaImage) -> bool {
    tile.pixels().any(|pixel| pixel.0[3] > 0)
}

/// A PNG of 80 × 40 pixels: `color` on the left half of its width, clear black on the right.
fn half_png(color: [u8; 4]) -> Vec<u8> {
    let picture = RgbaImage::from_fn(80, 40, |x, _| if x < 40 { Rgba(color) } else { CLEAR });
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a PNG");
    bytes.into_inner()
}

/// The site says how many icons a pack has, and a pack that draws each of them for dark and for light
/// themes has them once.
#[test]
fn a_pack_drawn_for_dark_and_for_light_counts_its_icons_once() {
    let theme = json!({
        "iconDefinitions": {
            "ts": { "iconPath": "./ts.svg" }, "go": { "iconPath": "./go.svg" },
            "rs": { "iconPath": "./rs.svg" },
            "ts-light": { "iconPath": "./ts-light.svg" }, "go-light": { "iconPath": "./go-light.svg" },
        },
        "fileExtensions": { "ts": "ts", "go": "go", "rs": "rs" },
        // One fewer than on a dark theme, whose number is the pack's.
        "light": { "fileExtensions": { "ts": "ts-light", "go": "go-light", "rs": "go-light" } },
    });
    let [dark, light] = [square("#ffffff"), square("#000000")];
    let files = icon_pack(
        "icons-twice",
        &theme,
        &[
            ("ts.svg", &dark),
            ("go.svg", &dark),
            ("rs.svg", &dark),
            ("ts-light.svg", &light),
            ("go-light.svg", &light),
        ],
    );
    let dir = Dir::new("twice");
    let pack = glint_previews::pack::folder(&dir.unpacked("twice", &files)).expect("the pack");
    assert_eq!(pack.entry.icons[0].count, 3);
}

#[test]
fn samples_follow_the_pack_and_fall_back() {
    let theme = json!({
        "iconDefinitions": {
            "red": { "iconPath": "./red.svg" }, "green": { "iconPath": "./green.svg" },
            "blue": { "iconPath": "./blue.svg" }, "white": { "iconPath": "./white.svg" },
            "wide": { "iconPath": "./wide.svg" }, "low": { "iconPath": "./low.svg" },
            "words": { "iconPath": "./words.svg" }, "words-2": { "iconPath": "./words-2.svg" },
            "words-3": { "iconPath": "./words-3.svg" },
            "half": { "iconPath": "./half.png" }, "named": { "iconPath": "./named.svg" },
        },
        "folderNames": { "src": "blue", "tests": "green" },
        "folderNamesExpanded": { "src": "red" },
        "fileNames": { "package.json": "red", "Dockerfile": "wide" },
        "fileExtensions": { "json": "blue", "ts": "blue", "test.ts": "green", "js": "words", "py": "words-2", "go": "words-3", "html": "low", "png": "half", "mp4": "named" },
        "languageIds": { "rust": "red", "typescript": "red" },
        "light": { "folderNames": { "tests": "white" }, "fileExtensions": { "ts": "white" }, "languageIds": { "rust": "blue" } },
    });
    // It draws far outside its own bounds.
    let wide = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="-99" width="299" height="16" fill="#ff0000"/></svg>"##;
    // The same letters in a font that Glint carries, one that most machines have, and one that none has.
    let words = |font: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><text x="1" y="12" font-family="{font}" font-size="12" fill="#ff0000">JS</text></svg>"##
        )
    };
    let words = [
        "JetBrains Mono",
        "Arial, DejaVu Sans, sans-serif",
        "No Such Font",
    ]
    .map(words);
    // Twice as wide as high, and it draws above and below its bounds.
    let low = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 16"><rect y="-99" width="32" height="299" fill="#ff0000"/></svg>"##;
    let dir = Dir::new("samples");
    let outside = dir.path().join("half.png");
    std::fs::write(&outside, half_png([255; 4])).expect("a picture");
    let named = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><image width="16" height="16" href="{}"/></svg>"##,
        outside.display()
    );
    let files = icon_pack(
        "icons-squares",
        &theme,
        &[
            ("red.svg", &square("#ff0000")),
            ("green.svg", &square("#00ff00")),
            ("blue.svg", &square("#0000ff")),
            ("white.svg", &square("#ffffff")),
            ("wide.svg", wide),
            ("low.svg", low),
            ("words.svg", words[0].as_bytes()),
            ("words-2.svg", words[1].as_bytes()),
            ("words-3.svg", words[2].as_bytes()),
            ("half.png", &half_png([255; 4])),
            ("named.svg", named.as_bytes()),
        ],
    );
    let pack = glint_previews::pack::folder(&dir.unpacked("squares", &files)).expect("the pack");
    assert_eq!(pack.entry.icons[0].count, 11);
    let pack = serde_json::to_value(pack).expect("JSON");
    let entry = &pack["icons"][0];

    let [red, green, blue, white] =
        [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]].map(|[r, g, b]| Rgba([r, g, b, 255]));
    for (light, side, tests, typescript, rust) in [
        (false, "dark", green, blue, red),
        (true, "light", white, white, blue),
    ] {
        let picture = picture(&pack, &entry[side]);
        let own = png_of(&icons::own(light).expect("Glint's own"));
        for (name, color, why) in [
            ("src/", red, "the open folder's own name"),
            ("tests/", tests, "a folder's name"),
            ("package.json", red, "a file's name, before its ending"),
            ("tsconfig.json", blue, "an ending"),
            ("index.ts", typescript, "an ending, before the language"),
            ("theme.test.ts", green, "the longest ending"),
            ("lib.rs", rust, "a language"),
            ("Dockerfile", red, "a name, and a drawing cut at the sample"),
        ] {
            let tile = sample(&picture, name);
            assert!(tile.pixels().all(|p| *p == color), "{side} {name}: {why}");
        }
        for name in [
            "components/",
            ".github/",
            "App.tsx",
            "deploy.yml",
            "LICENSE",
        ] {
            let (tile, glints) = (sample(&picture, name), sample(&own, name));
            assert!(tile == glints, "{side} {name}: a gap shows Glint's own");
        }
        // The letters are there, and the same, whatever font the icon names.
        let letters = sample(&picture, "server.js");
        assert!(has_a_drawing(&letters), "{side}");
        for name in ["main.py", "main.go"] {
            assert!(sample(&picture, name) == letters, "{side} {name}");
        }
        // What an icon draws outside its bounds is cut at them, not at the sample's.
        let tile = sample(&picture, "index.html");
        for (y, there) in [(9, false), (10, true), (29, true), (30, false)] {
            assert_eq!(tile.get_pixel(20, y).0[3] > 0, there, "{side} {y}");
        }
        // A picture that the icon names by its path is not opened.
        assert!(!has_a_drawing(&sample(&picture, "teaser.mp4")), "{side}");
        // Twice as wide as high: in the middle, with no dark edge where it ends.
        let tile = sample(&picture, "photo.png");
        assert_eq!(*tile.get_pixel(5, 20), white);
        for clear in [(5, 5), (5, 34), (30, 20)] {
            assert_eq!(tile.get_pixel(clear.0, clear.1).0[3], 0, "{clear:?}");
        }
        assert!(
            tile.pixels()
                .all(|p| p.0[3] == 0 || p.0[..3] == [255, 255, 255])
        );
    }
}

/// The languages are written down in this crate, so that the program does not carry every grammar.
#[test]
fn sample_languages_are_glints() {
    let names = icons::names();
    assert_eq!(names.len(), 30);
    for name in names.iter().filter(|name| !name.ends_with('/')) {
        assert_eq!(
            icons::language(name),
            glint_syntax::detect(Path::new(name)).map(glint_syntax::LanguageId::as_str),
            "{name}"
        );
    }
}
