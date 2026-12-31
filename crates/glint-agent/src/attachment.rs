//! What a message carries besides its text: pictures, files, folders.
//!
//! A picture in a format the API reads (PNG, JPEG, GIF, WebP) and of a sane size
//! is sent as an image, so the model sees it at once. Everything else — other
//! files, folders, pictures in other formats or too large — is sent as an
//! `@path` reference, which Claude Code resolves itself (it reads files, lists
//! folders and scales large pictures down).

use std::path::{Path, PathBuf};

use glint_platform::Platform;
use serde::{Deserialize, Serialize};

use crate::paths;

/// The largest picture sent inline. The API takes 5 MB per image; base64 adds
/// a third, so this leaves room.
const MAX_INLINE_IMAGE: u64 = 3_500_000;

/// An image attached to a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// `image/png`, `image/jpeg`, …
    pub media_type: String,
    pub base64: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttachmentKind {
    Image,
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attachment {
    #[serde(with = "crate::saved::path")]
    pub path: PathBuf,
    pub kind: AttachmentKind,
}

/// Extensions the chat treats as pictures (it shows a thumbnail when it can).
const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "tif", "tiff", "ico", "heic", "heif",
    "avif", "svg",
];

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The API's media type for a picture it reads.
fn media_type(path: &Path) -> Option<&'static str> {
    Some(match extension(path).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

impl Attachment {
    /// What `path` is, by looking at it.
    pub fn from_path(path: &Path) -> Self {
        let kind = if path.is_dir() {
            AttachmentKind::Folder
        } else if IMAGE_EXTENSIONS.contains(&extension(path).as_str()) {
            AttachmentKind::Image
        } else {
            AttachmentKind::File
        };
        Self {
            path: path.to_path_buf(),
            kind,
        }
    }

    /// The file's name.
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// The media type of a picture that goes to the model as a picture: one
    /// of the formats the APIs read, small enough to send. Anything else is
    /// sent as a reference.
    pub fn inline_media_type(&self) -> Option<&'static str> {
        if self.kind != AttachmentKind::Image {
            return None;
        }
        let media_type = media_type(&self.path)?;
        let size = std::fs::metadata(&self.path).ok()?.len();
        (size > 0 && size <= MAX_INLINE_IMAGE).then_some(media_type)
    }

    /// The picture as the API takes it: only for its formats, and only when it
    /// is small enough to send inline.
    pub fn inline_image(&self) -> Option<Image> {
        let media_type = self.inline_media_type()?;
        let bytes = std::fs::read(&self.path).ok()?;
        Some(Image {
            media_type: media_type.to_string(),
            base64: base64(&bytes),
        })
    }

    /// The `@path` reference for the message: relative to `cwd` when inside it,
    /// quoted when it has spaces, a trailing separator for a folder.
    ///
    /// The path is written the way this system writes it (`src\main.rs` on
    /// Windows, `src/main.rs` elsewhere): the CLI opens the file it names, and
    /// that is the spelling every program of the system takes.
    pub fn mention(&self, cwd: &Path) -> String {
        let platform = Platform::native();
        let (path, cwd) = (written(&self.path), written(cwd));
        let shown = match paths::below(&path, &cwd, platform) {
            // The project itself.
            Some("") => ".",
            Some(relative) => relative,
            None => &path,
        };
        reference(shown, self.kind == AttachmentKind::Folder, platform)
    }
}

impl Attachment {
    /// [`Attachment::mention`] for the agent that gets the message: one on another machine (not
    /// `here`), which may write paths another way, takes `/`, as every system does.
    pub(crate) fn mention_for(&self, cwd: &Path, here: bool) -> String {
        let mention = self.mention(cwd);
        match here {
            true => mention,
            false => mention.replace(Platform::native().path_separator(), "/"),
        }
    }
}

/// `path` as this system writes it: its own separator throughout, and on
/// Windows without the `\\?\` prefix a canonical path has, which is nothing a
/// CLI should be handed.
fn written(path: &Path) -> String {
    paths::plain(path)
        .components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

/// The `@path` reference to `path` (see [`Attachment::mention`]): a folder
/// ends in `platform`'s separator, a path with spaces is quoted.
fn reference(path: &str, folder: bool, platform: Platform) -> String {
    let mut path = path.to_string();
    if folder && !path.ends_with(|c| paths::is_separator(c, platform)) {
        path.push(platform.path_separator());
    }
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// A reference's path without the separator that marks a folder.
fn without_folder_mark(path: &str, platform: Platform) -> &str {
    path.trim_end_matches(|c| paths::is_separator(c, platform))
}

/// What a message with attachments is sent as: its text with the references
/// added, and the pictures that go inline. `here`: the agent runs on this computer.
pub fn compose(
    text: &str,
    attachments: &[Attachment],
    cwd: &Path,
    here: bool,
) -> (String, Vec<Image>) {
    let mut images = Vec::new();
    let mut mentions = Vec::new();
    for attachment in attachments {
        match attachment.inline_image() {
            Some(image) => images.push(image),
            None => mentions.push(attachment.mention_for(cwd, here)),
        }
    }
    let mut prompt = text.trim_end().to_string();
    if !mentions.is_empty() {
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt.push_str(&mentions.join(" "));
    }
    (prompt, images)
}

/// The other way: the references at the end of a recorded message, taken off
/// it. That is its last paragraph when it is nothing but `@path` references
/// (what [`compose`] appends) to things that still exist; a paragraph with
/// anything else in it, or naming something that is gone, stays text. Returns
/// the message without them and what they point at.
pub fn take_mentions(text: &str, cwd: &Path) -> (String, Vec<Attachment>) {
    let trimmed = text.trim_end();
    let (body, last) = match trimmed.rfind("\n\n") {
        Some(at) => (&trimmed[..at], &trimmed[at + 2..]),
        None => ("", trimmed),
    };
    let mut attachments = Vec::new();
    let mut rest = last.trim();
    while !rest.is_empty() {
        let Some(after) = rest.strip_prefix('@') else {
            return (text.to_string(), Vec::new());
        };
        let (path, tail) = match after.strip_prefix('"') {
            Some(quoted) => match quoted.split_once('"') {
                Some(parts) => parts,
                None => return (text.to_string(), Vec::new()),
            },
            None => after.split_once(char::is_whitespace).unwrap_or((after, "")),
        };
        let name = without_folder_mark(path, Platform::native());
        let path = cwd.join(name);
        if name.is_empty() || !path.exists() {
            return (text.to_string(), Vec::new());
        }
        attachments.push(Attachment::from_path(&path));
        rest = tail.trim_start();
    }
    if attachments.is_empty() {
        return (text.to_string(), Vec::new());
    }
    (body.trim_end().to_string(), attachments)
}

/// The file extension for a picture of this media type (the API's four).
pub fn image_extension(media_type: &str) -> Option<&'static str> {
    Some(match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return None,
    })
}

/// How many bytes a base64 text decodes to.
pub fn base64_len(text: &str) -> usize {
    let padding = text.bytes().rev().take_while(|byte| *byte == b'=').count();
    (text.len() / 4 * 3).saturating_sub(padding)
}

/// Decodes standard base64 with padding; `None` when it is anything else.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(base64_len(text));
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = (index + 1) * 4 == bytes.len();
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut triple = 0;
        for byte in &chunk[..4 - padding] {
            triple = triple << 6 | value(*byte)?;
        }
        triple <<= 6 * padding;
        out.extend_from_slice(&triple.to_be_bytes()[1..4 - padding]);
    }
    Some(out)
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(ALPHABET[(triple >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pictures go to the API in standard base64, and a recorded one comes back.
    #[test]
    fn base64_follows_the_standard_both_ways() {
        for (plain, encoded) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
            (&[0xff, 0xfe, 0xfd], "//79"),
            (&[0xfb, 0xef, 0xbe], "++++"),
        ] {
            assert_eq!(base64(plain), encoded);
            assert_eq!(base64_len(encoded), plain.len(), "{encoded}");
            assert_eq!(base64_decode(encoded).as_deref(), Some(plain), "{encoded}");
        }
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(base64_decode(&base64(&bytes)), Some(bytes));
        // Not base64: a wrong length, a stray character, padding in the middle.
        for broken in ["Zg=", "Zm9*", "Zg==Zm9v", "Z==="] {
            assert_eq!(base64_decode(broken), None, "{broken}");
        }
    }

    #[test]
    fn references_come_back_off_a_recorded_message() {
        let dir = glint_platform::temp::run_dir("glint-agent-mentions");
        std::fs::create_dir_all(dir.join("my docs")).unwrap();
        std::fs::write(dir.join("notes.md"), b"# hi").unwrap();
        std::fs::write(dir.join("photo.heic"), b"heic").unwrap();
        let (notes, heic, folder) = (
            Attachment::from_path(&dir.join("notes.md")),
            Attachment::from_path(&dir.join("photo.heic")),
            Attachment::from_path(&dir.join("my docs")),
        );

        // What `compose` appended comes back as it went.
        let sent = [notes.clone(), heic, folder.clone()];
        let (prompt, _) = compose("Look at these", &sent, &dir, true);
        let (text, found) = take_mentions(&prompt, &dir);
        assert_eq!(text, "Look at these");
        assert_eq!(found, sent);
        // A message that was references alone.
        let (prompt, _) = compose("", std::slice::from_ref(&folder), &dir, true);
        assert_eq!(take_mentions(&prompt, &dir), (String::new(), vec![folder]));
        // Earlier paragraphs stay; only the last one is looked at.
        let (text, found) = take_mentions("One\n\nTwo\n\n@notes.md", &dir);
        assert_eq!(text, "One\n\nTwo");
        assert_eq!(found, vec![notes]);

        // Text stays text: a sentence with a reference in it, a name that is
        // no file, a file that is gone.
        for text in [
            "Why does @notes.md say hi?",
            "Thanks\n\n@someone",
            "See\n\n@notes.md @gone.md",
            "See\n\n@notes.md and more",
            "plain",
            "",
        ] {
            assert_eq!(
                take_mentions(text, &dir),
                (text.to_string(), Vec::new()),
                "{text:?}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn kinds_and_mentions() {
        let dir = glint_platform::temp::run_dir("glint-agent-attach");
        std::fs::create_dir_all(dir.join("my docs")).unwrap();
        std::fs::write(dir.join("shot.png"), b"\x89PNG....").unwrap();
        std::fs::write(dir.join("my docs").join("notes.md"), b"# hi").unwrap();
        std::fs::write(dir.join("photo.heic"), b"heic").unwrap();
        // References are written with this system's separator.
        let sep = std::path::MAIN_SEPARATOR;

        let shot = Attachment::from_path(&dir.join("shot.png"));
        assert_eq!(shot.kind, AttachmentKind::Image);
        assert_eq!(shot.name(), "shot.png");
        assert_eq!(shot.mention(&dir), "@shot.png");
        let image = shot.inline_image().expect("a small PNG goes inline");
        assert_eq!(image.media_type, "image/png");
        assert_eq!(image.base64, base64(b"\x89PNG...."));

        let notes = Attachment::from_path(&dir.join("my docs").join("notes.md"));
        assert_eq!(notes.kind, AttachmentKind::File);
        assert_eq!(notes.mention(&dir), format!("@\"my docs{sep}notes.md\""));
        assert!(notes.inline_image().is_none());

        let folder = Attachment::from_path(&dir.join("my docs"));
        assert_eq!(folder.kind, AttachmentKind::Folder);
        assert_eq!(folder.mention(&dir), format!("@\"my docs{sep}\""));
        // The project itself is `.`, not an empty path.
        assert_eq!(
            Attachment::from_path(&dir).mention(&dir),
            format!("@.{sep}")
        );

        // A picture the API doesn't read is referenced, not sent inline.
        let heic = Attachment::from_path(&dir.join("photo.heic"));
        assert_eq!(heic.kind, AttachmentKind::Image);
        assert!(heic.inline_image().is_none());
        // Outside the project the path stays whole (quoted, should the
        // temporary folder's own path have a space).
        let outside = shot.mention(&dir.join("elsewhere"));
        assert!(outside.starts_with('@'), "{outside}");
        assert_eq!(
            outside.trim_start_matches('@').trim_matches('"'),
            written(&shot.path)
        );
        // A folder whose name only starts like the project's is outside it.
        let sibling = dir.with_file_name(format!(
            "{}-old",
            dir.file_name().unwrap().to_string_lossy()
        ));
        assert!(
            Attachment {
                path: sibling.join("a.rs"),
                kind: AttachmentKind::File,
            }
            .mention(&dir)
            .contains(&written(&sibling)),
        );

        let (prompt, images) = compose("Look at these ", &[shot, notes, heic], &dir, true);
        assert_eq!(
            prompt,
            format!("Look at these\n\n@\"my docs{sep}notes.md\" @photo.heic")
        );
        assert_eq!(images.len(), 1);
        let (prompt, images) = compose("", &[folder], &dir, true);
        assert_eq!(prompt, format!("@\"my docs{sep}\""));
        assert!(images.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn references_follow_each_system() {
        for unix in [Platform::Mac, Platform::Linux] {
            assert_eq!(reference("src/main.rs", false, unix), "@src/main.rs");
            assert_eq!(reference("src", true, unix), "@src/");
            assert_eq!(reference("src/", true, unix), "@src/");
            assert_eq!(reference("my docs/a.md", false, unix), "@\"my docs/a.md\"");
            assert_eq!(without_folder_mark("my docs/", unix), "my docs");
            // A backslash is a character of a name here.
            assert_eq!(without_folder_mark("odd\\", unix), "odd\\");
        }
        let windows = Platform::Windows;
        assert_eq!(reference(r"src\main.rs", false, windows), r"@src\main.rs");
        assert_eq!(reference("src", true, windows), r"@src\");
        // Marked already, with either separator.
        assert_eq!(reference(r"src\", true, windows), r"@src\");
        assert_eq!(reference("src/", true, windows), "@src/");
        assert_eq!(
            reference(r"C:\Users\me\my docs", true, windows),
            "@\"C:\\Users\\me\\my docs\\\""
        );
        assert_eq!(without_folder_mark(r"my docs\", windows), "my docs");
        assert_eq!(without_folder_mark("my docs/", windows), "my docs");
        assert_eq!(without_folder_mark(r"src\main.rs", windows), r"src\main.rs");
    }
}
