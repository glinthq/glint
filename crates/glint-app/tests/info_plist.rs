//! The Info.plist the build embeds in the Glint binary (see `build.rs`).

/// The app's own `<plist>…</plist>` text in the binary, if any. Only the macOS build embeds one.
/// Other plists live in the binary as string constants too (the login item's launch agent; the
/// updater's test bundle), so the one that names the app wins, not the first one found.
#[cfg(target_os = "macos")]
fn embedded_plist(binary: &[u8]) -> Option<String> {
    let mut from = 0;
    while let Some(start) = binary[from..].windows(6).position(|w| w == b"<plist") {
        let start = from + start;
        let end = binary[start..].windows(8).position(|w| w == b"</plist>")? + start + 8;
        let plist = String::from_utf8_lossy(&binary[start..end]).into_owned();
        if plist.contains("<key>CFBundleName</key>") {
            return Some(plist);
        }
        from = end;
    }
    None
}

/// The Info.plist of the packaged `Glint.app` (`bundle/Info.plist`, filled in
/// by `scripts/release-macos.sh`).
const BUNDLE_PLIST: &str = include_str!("../bundle/Info.plist");

/// Why Glint listens: macOS kills a process that asks for either without a reason.
const REASONS: [&str; 2] = [
    "NSMicrophoneUsageDescription",
    "NSSpeechRecognitionUsageDescription",
];

fn plist_value<'a>(plist: &'a str, key: &str) -> Option<&'a str> {
    let (_, after) = plist.split_once(&format!("<key>{key}</key>"))?;
    let (_, after) = after.split_once("<string>")?;
    after.split_once("</string>").map(|(value, _)| value.trim())
}

/// The bare binary gives the reasons the packaged app gives, and names no bundle identifier:
/// GPUI would take the binary for an `.app` and open the notification center, which aborts a
/// process outside a bundle at launch.
#[cfg(target_os = "macos")]
#[test]
fn the_binary_says_why_it_listens_and_is_no_bundle() {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_Glint")).expect("the Glint binary");
    let plist = embedded_plist(&binary).expect("an embedded Info.plist");
    for key in REASONS {
        let why = plist_value(&plist, key);
        assert_eq!(why, plist_value(BUNDLE_PLIST, key), "{key}");
    }
    assert!(!plist.contains("CFBundleIdentifier"), "{plist}");
}

/// The packaged app says why it listens, and `scripts/release-macos.sh` puts the version where
/// the updater reads it back (`glint_update::install`).
#[test]
fn the_bundle_plist_has_its_reasons_and_a_place_for_the_version() {
    for key in REASONS {
        let why = plist_value(BUNDLE_PLIST, key);
        assert!(why.is_some_and(|why| !why.is_empty()), "{key}");
    }
    for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
        assert_eq!(plist_value(BUNDLE_PLIST, key), Some("VERSION"), "{key}");
    }

    let dir = glint_platform::temp::run_dir("glint-bundle-plist");
    let app = dir.join("Glint.app");
    std::fs::create_dir_all(app.join("Contents")).expect("dirs");
    let filled_in = BUNDLE_PLIST.replace("VERSION", "1.2.3");
    std::fs::write(app.join("Contents/Info.plist"), filled_in).expect("plist");
    let version = glint_update::install::bundle_version(&app);
    assert_eq!(version, Some(glint_update::Version::new(1, 2, 3)));
    std::fs::remove_dir_all(&dir).ok();
}
