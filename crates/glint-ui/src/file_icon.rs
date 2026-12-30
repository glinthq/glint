//! File icons: VS Code's Seti file icon theme (the default in VS Code and
//! Cursor), single-color glyphs tinted per file type — the Rust gear in orange,
//! TypeScript in blue, … — with lighter or darker colors for light themes. Lucide
//! folders for directories.
//!
//! An extension's file icon theme (Material Icon Theme, vscode-icons, …) can
//! take their place: see [`set_file_icon_theme`]. Its icons are image files in
//! their own colors; what it does not cover keeps the glyphs above.
//!
//! A path resolves the way VS Code resolves it: its exact file name, then its
//! extensions longest first (`d.ts` before `ts`), then its language (through the
//! detector the app registers with [`set_language_detector`]), else the default
//! glyph.
//!
//! ```
//! use glint_ui::{FileIcon, FileType};
//! let rs = FileIcon::for_path("crates/glint-ui/src/lib.rs");
//! let open = FileIcon::folder(true);
//! assert_eq!(FileType::from_path("Cargo.lock").glyph(), "lock");
//! assert_eq!(FileType::from_path("assets/logo.PNG").glyph(), "image");
//! assert_eq!(FileType::from_language("python").glyph(), "python");
//! # let _ = (rs, open);
//! ```

mod table;
mod themed;

use std::path::Path;
use std::sync::{Arc, OnceLock};

use glint_platform::num::saturate;
use glint_theme::{Appearance, Theme};
use gpui_kit::{
    AnyElement, App, Hsla, ImageSource, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, img, rgb, svg,
};

use crate::assets::IconName;
use crate::icon::icon;
use crate::style::sizes;

pub use themed::{FileIconTheme, file_icon_theme, set_file_icon_theme};

/// A glyph and its colors on dark and light themes (`0xRRGGBB`).
#[derive(Clone, Copy, Debug)]
struct Definition {
    glyph: u16,
    dark: u32,
    light: u32,
}

/// Where the glyphs are served from ([`crate::Assets`]).
const PREFIX: &str = "icons/file-types/";

/// The SVG of an asset path under `icons/file-types/`.
pub(crate) fn file(path: &str) -> Option<&'static [u8]> {
    let name = path.strip_prefix(PREFIX)?.strip_suffix(".svg")?;
    table::GLYPHS
        .iter()
        .find(|(glyph, _)| *glyph == name)
        .map(|(_, bytes)| *bytes)
}

/// Every glyph's asset path.
pub(crate) fn files() -> impl Iterator<Item = String> {
    table::GLYPHS
        .iter()
        .map(|(glyph, _)| format!("{PREFIX}{glyph}.svg"))
}

type LanguageDetector = fn(&str) -> Option<&'static str>;

static LANGUAGE_DETECTOR: OnceLock<LanguageDetector> = OnceLock::new();

/// Lets icons fall back to a file's language (a VS Code language id) when its
/// name and extension say nothing: `main.rs` gets the Rust glyph because the
/// language of `.rs` files is `rust`. The app registers its language detection
/// once at startup; later calls are ignored.
pub fn set_language_detector(detector: LanguageDetector) {
    LANGUAGE_DETECTOR.set(detector).ok();
}

fn lookup(table: &[(&str, u16)], key: &str) -> Option<u16> {
    table
        .binary_search_by(|(entry, _)| (*entry).cmp(key))
        .ok()
        .map(|index| table[index].1)
}

/// What a file is, as far as its icon goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileType {
    definition: u16,
}

impl FileType {
    /// The type of a path or file name (`/` or `\` separated).
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let lower = name.to_lowercase();
        let found = lookup(&table::FILE_NAMES, &lower)
            .or_else(|| {
                // Extensions longest first: `foo.spec.ts` tries `spec.ts`, then `ts`.
                lower
                    .match_indices('.')
                    .map(|(dot, _)| &lower[dot + 1..])
                    .filter(|ext| !ext.is_empty())
                    .find_map(|ext| lookup(&table::EXTENSIONS, ext))
            })
            .or_else(|| {
                let detect = LANGUAGE_DETECTOR.get()?;
                lookup(&table::LANGUAGES, detect(path)?)
            });
        Self {
            definition: found.unwrap_or(table::DEFAULT),
        }
    }

    /// The type of a language (a VS Code language id such as `rust`,
    /// `typescriptreact`).
    pub fn from_language(id: &str) -> Self {
        Self {
            definition: lookup(&table::LANGUAGES, id).unwrap_or(table::DEFAULT),
        }
    }

    /// The default glyph, for files nothing identifies.
    pub fn default_type() -> Self {
        Self {
            definition: table::DEFAULT,
        }
    }

    /// Whether nothing identified the file.
    pub fn is_default(self) -> bool {
        self.definition == table::DEFAULT
    }

    fn definition(self) -> Definition {
        table::DEFINITIONS[self.definition as usize]
    }

    /// The glyph's name (`"rust"`, `"typescript"`, `"default"`, …).
    pub fn glyph(self) -> &'static str {
        table::GLYPHS[self.definition().glyph as usize].0
    }

    /// The glyph's asset path, for `svg().path(..)`.
    pub fn icon_path(self) -> String {
        format!("{PREFIX}{}.svg", self.glyph())
    }

    /// The glyph's color on `theme` (Seti's palette, darker on light themes).
    pub fn color(self, theme: &Theme) -> Hsla {
        let definition = self.definition();
        let hex = match theme.appearance {
            Appearance::Dark => definition.dark,
            Appearance::Light => definition.light,
        };
        rgb(hex).into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    /// A file: its Seti type, and what a file icon theme looks it up by (its
    /// name, or only its language).
    File {
        file_type: FileType,
        name: Option<SharedString>,
        language: Option<SharedString>,
    },
    Folder {
        open: bool,
        name: Option<SharedString>,
        root: bool,
    },
}

/// A file-type icon (a tinted Seti glyph in a fixed slot, or the file icon
/// theme's image) or a folder (Lucide, or the theme's).
///
/// shadcn: none: file-type icons.
#[derive(IntoElement, Clone, Debug)]
pub struct FileIcon {
    shape: Shape,
}

impl FileIcon {
    /// Icon for a path or file name.
    pub fn for_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        Self {
            shape: Shape::File {
                file_type: FileType::from_path(path),
                name: Some(SharedString::from(name.to_string())),
                language: None,
            },
        }
    }

    /// Icon for a VS Code language id.
    pub fn for_language(id: &str) -> Self {
        Self {
            shape: Shape::File {
                file_type: FileType::from_language(id),
                name: None,
                language: Some(SharedString::from(id.to_string())),
            },
        }
    }

    /// Icon for a resolved type (always the Seti glyph).
    pub fn file_type(file_type: FileType) -> Self {
        Self {
            shape: Shape::File {
                file_type,
                name: None,
                language: None,
            },
        }
    }

    /// A folder icon (open or closed).
    pub fn folder(open: bool) -> Self {
        Self {
            shape: Shape::Folder {
                open,
                name: None,
                root: false,
            },
        }
    }

    /// The icon of the folder named `name`: a file icon theme may give `src`,
    /// `tests`, `.github` … their own.
    pub fn folder_named(name: &str, open: bool) -> Self {
        Self {
            shape: Shape::Folder {
                open,
                name: Some(SharedString::from(name.to_string())),
                root: false,
            },
        }
    }

    /// Marks a folder icon as a workspace's root folder (a file icon theme may
    /// draw those differently).
    pub fn root(mut self) -> Self {
        if let Shape::Folder { root, .. } = &mut self.shape {
            *root = true;
        }
        self
    }

    /// The file icon theme's image for this icon, if a theme is set and has
    /// one.
    fn themed(&self, light: bool, cx: &App) -> Option<Arc<Path>> {
        let theme = file_icon_theme(cx)?;
        match &self.shape {
            Shape::File {
                name: Some(name), ..
            } => {
                let language = LANGUAGE_DETECTOR.get().and_then(|detect| detect(name));
                theme.file(name, language, light)
            }
            Shape::File {
                name: None,
                language,
                ..
            } => theme.file("", language.as_deref(), light),
            Shape::Folder { open, name, root } => {
                theme.folder(name.as_deref().unwrap_or(""), *open, *root, light)
            }
        }
    }
}

/// A file icon theme's image, `side` wide, crisp at the window's scale.
fn themed_image(path: Arc<Path>, side: gpui_kit::Pixels, window: &Window, cx: &App) -> AnyElement {
    let source = if themed::is_svg(&path) {
        let device = saturate::<u32>((f32::from(side) * window.scale_factor()).round());
        match themed::svg_image(&path, device, cx) {
            Some(image) => ImageSource::Render(image),
            None => return div().size(side).into_any_element(),
        }
    } else {
        ImageSource::from(path)
    };
    img(source).flex_none().size(side).into_any_element()
}

impl RenderOnce for FileIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let slot = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(sizes::FILE_ICON);
        if let Some(path) = self.themed(t.appearance == Appearance::Light, cx) {
            return slot.child(themed_image(path, sizes::FILE_ICON, window, cx));
        }
        match self.shape {
            Shape::File { file_type, .. } => slot.child(
                svg()
                    .path(file_type.icon_path())
                    .flex_none()
                    .size(sizes::FILE_GLYPH)
                    .mx((sizes::FILE_ICON - sizes::FILE_GLYPH) / 2.)
                    .text_color(file_type.color(t)),
            ),
            Shape::Folder { open, .. } => slot.child(icon(
                if open {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                },
                sizes::ICON_SM,
                t.text.muted,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gets_its_glyph_by_name_then_extension_then_language() {
        set_language_detector(|path| {
            glint_syntax::detect(std::path::Path::new(path)).map(glint_syntax::LanguageId::as_str)
        });
        #[rustfmt::skip]
        let files = [
            // By its whole name, before its extension.
            ("crates/a/Cargo.lock", "lock"), ("package.json", "npm"), ("Dockerfile", "docker"),
            ("README.md", "info"), ("Cargo.toml", "config"),
            // By the longest extension, in either case and with either separator.
            ("index.d.ts", "typescript"), ("notes.md", "markdown"), ("src\\App.TSX", "react"),
            ("photo.PNG", "image"), ("clip.mp4", "video"), ("song.mp3", "audio"),
            ("build.zig", "zig"), ("App.svelte", "svelte"), ("flake.nix", "nix"), ("api.proto", "db"),
            // By the language that Glint opens it in.
            ("src/main.rs", "rust"), ("app.py", "python"), ("main.go", "go2"), ("lib.kt", "kotlin"),
            ("run.sh", "shell"), ("ci.yml", "yml"), ("data.json", "json"), ("q.sql", "db"),
            ("", "default"), ("dir/", "default"), ("LICENSE.unknownext", "default"),
            ("data.qqq", "default"), (".somerc", "default"),
        ];
        for (path, glyph) in files {
            assert_eq!(FileType::from_path(path).glyph(), glyph, "{path:?}");
        }
        for (language, glyph) in [
            ("rust", "rust"),
            ("typescriptreact", "react"),
            ("shellscript", "shell"),
            ("plaintext", "default"),
            ("no-such-language", "default"),
        ] {
            assert_eq!(
                FileType::from_language(language).glyph(),
                glyph,
                "{language}"
            );
        }
    }

    #[test]
    fn tables_are_sorted_and_glyphs_exist() {
        for table in [
            &table::FILE_NAMES[..],
            &table::EXTENSIONS,
            &table::LANGUAGES,
        ] {
            assert!(table.windows(2).all(|w| w[0].0 < w[1].0), "sorted, unique");
            for (key, definition) in table {
                assert_eq!(key.to_lowercase(), *key, "lowercase key {key}");
                assert!((*definition as usize) < table::DEFINITIONS.len());
            }
        }
        for (name, bytes) in &table::GLYPHS {
            assert!(bytes.starts_with(b"<svg"), "{name} is an svg");
            assert_eq!(file(&format!("{PREFIX}{name}.svg")), Some(*bytes));
        }
        assert_eq!(files().count(), table::GLYPHS.len());
        assert!(file("icons/file-types/nope.svg").is_none());
        assert!(file("icons/search.svg").is_none());
    }
}
