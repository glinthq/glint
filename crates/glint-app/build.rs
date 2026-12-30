//! What the binaries carry inside them: an Info.plist on macOS, the icon and the
//! version details on Windows.
//!
//! **macOS.** Glint runs as a plain executable, not an app bundle, so it has no
//! Info.plist of its own. macOS refuses (by killing the process) the
//! privacy-guarded APIs that dictation uses — the microphone and speech
//! recognition — to a process whose Info.plist does not say why it wants them. An
//! executable can carry an Info.plist in its `__TEXT,__info_plist` section; the
//! linker puts this one there.
//!
//! It names no bundle identifier. GPUI takes one as the sign of a real `.app`
//! and then opens the system notification center, which aborts a process that
//! is not in a bundle ("bundleProxyForCurrentProcess is nil"). The usage
//! reasons are read without it.
//!
//! **Windows.** The icon of `Glint.exe` (Explorer, the taskbar, Alt+Tab) and what
//! "Properties → Details" and the Task Manager say about it are resources linked
//! into the executable. The icon is resource 1: GPUI gives a window the icon with
//! that id. The application manifest (DPI awareness, common controls) is GPUI's
//! own resource and is not repeated here. The resource compiler (`rc.exe`) comes
//! with the Windows SDK, so this step runs when the build itself runs on Windows.
//!
//! **The commit.** A crash report names the commit Glint was built from, as `GLINT_COMMIT`: the
//! variable of that name when the build has one, else, in a release build, the commit the
//! checkout's `.git` names, read from its files (no `git` process). A debug build says `dev`:
//! reading `.git` would make every commit rebuild the app.

use std::path::{Path, PathBuf};

const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Glint</string>
    <key>CFBundleShortVersionString</key>
    <string>VERSION</string>
    <key>NSMicrophoneUsageDescription</key>
    <string>Glint listens to the microphone while you dictate a message to the agent.</string>
    <key>NSSpeechRecognitionUsageDescription</key>
    <string>Glint turns what you dictate into text for the agent chat.</string>
</dict>
</plist>
"#;

/// The Windows resource script: `ICON` is the path of the `.ico`, `VERSION` the
/// version as text (`0.1.3`), `NUMBERS` the same as four numbers (`0,1,3,0`).
const RESOURCES: &str = r#"#pragma code_page(65001)

1 ICON "ICON"

1 VERSIONINFO
FILEVERSION NUMBERS
PRODUCTVERSION NUMBERS
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Glint"
            VALUE "FileDescription", "Glint"
            VALUE "FileVersion", "VERSION"
            VALUE "InternalName", "Glint"
            VALUE "ProductName", "Glint"
            VALUE "ProductVersion", "VERSION"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    commit();
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => info_plist(&out, &version),
        Ok("windows") => windows_resources(&out, &version),
        _ => {}
    }
}

/// Sets `GLINT_COMMIT` for the crate: a short commit hash, `dev` or `unknown`.
fn commit() {
    println!("cargo:rerun-if-env-changed=GLINT_COMMIT");
    if let Ok(commit) = std::env::var("GLINT_COMMIT")
        && !commit.trim().is_empty()
    {
        println!("cargo:rustc-env=GLINT_COMMIT={}", short(commit.trim()));
        return;
    }
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        println!("cargo:rustc-env=GLINT_COMMIT=dev");
        return;
    }
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let commit = git_head(&manifest_dir).unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=GLINT_COMMIT={}", short(&commit));
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// The commit `HEAD` names in the repository around `dir`, and the files to watch for it.
fn git_head(dir: &Path) -> Option<String> {
    let dot_git = dir
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|p| p.exists())?;
    // A worktree's `.git` is a file that names its folder; the branches live in the
    // repository's own folder, which `commondir` names.
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let path = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
        if path.is_absolute() {
            path
        } else {
            dot_git.parent()?.join(path)
        }
    } else {
        dot_git
    };
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|rel| git_dir.join(rel.trim()))
        .unwrap_or_else(|| git_dir.clone());
    let head_file = git_dir.join("HEAD");
    println!("cargo:rerun-if-changed={}", head_file.display());
    let head = std::fs::read_to_string(&head_file).ok()?;
    let Some(name) = head.trim().strip_prefix("ref:").map(str::trim) else {
        return Some(head.trim().to_string());
    };
    for base in [&git_dir, &common] {
        let file = base.join(name);
        if let Ok(hash) = std::fs::read_to_string(&file) {
            println!("cargo:rerun-if-changed={}", file.display());
            return Some(hash.trim().to_string());
        }
    }
    let packed = common.join("packed-refs");
    println!("cargo:rerun-if-changed={}", packed.display());
    std::fs::read_to_string(packed)
        .ok()?
        .lines()
        .find_map(|line| {
            let (hash, reference) = line.split_once(' ')?;
            (reference == name).then(|| hash.to_string())
        })
}

fn info_plist(out: &Path, version: &str) {
    let path = out.join("Info.plist");
    std::fs::write(&path, INFO_PLIST.replace("VERSION", version)).expect("write Info.plist");
    println!(
        "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        path.display()
    );
}

fn windows_resources(out: &Path, version: &str) {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let icon = manifest_dir.join("../../assets/brand/app-icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let script = out.join("glint.rc");
    std::fs::write(&script, resource_script(&icon, version)).expect("write glint.rc");
    compile_resources(&script);
}

/// The resource script for this version, with the icon at `icon`.
fn resource_script(icon: &Path, version: &str) -> String {
    // "1.2.3-beta.1" is 1,2,3,0: a resource version is four numbers.
    let mut numbers: Vec<String> = version
        .split(['-', '+'])
        .next()
        .unwrap_or_default()
        .split('.')
        .map(|part| part.parse::<u16>().unwrap_or(0).to_string())
        .take(4)
        .collect();
    numbers.resize(4, "0".to_string());
    // A backslash starts an escape in a resource string; a slash is a separator
    // the resource compiler takes as well.
    let icon = icon.display().to_string().replace('\\', "/");
    RESOURCES
        .replace("ICON \"ICON\"", &format!("ICON \"{icon}\""))
        .replace("NUMBERS", &numbers.join(","))
        .replace("VERSION\"", &format!("{version}\""))
}

/// Compiles the script and links the result into the binaries. An executable
/// without its icon still runs, so a failure is a warning.
#[cfg(windows)]
fn compile_resources(script: &Path) {
    if let Err(error) = embed_resource::compile(script, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=Glint.exe gets no icon: {error}");
    }
}

/// Built for Windows on another system: there is no `rc.exe` to run.
#[cfg(not(windows))]
fn compile_resources(_: &Path) {
    println!("cargo:warning=Glint.exe gets no icon: resources are compiled on Windows only");
}
