//! The UI font, bundled: JetBrains Mono 2.304 in the weights Glint draws
//! (regular, medium, semibold, bold) and italics, under the SIL Open Font License
//! 1.1 (`assets/fonts/OFL.txt`).
//!
//! The whole interface is set in JetBrains Mono, but a Mac does not come with it.
//! [`install`] hands the bundled files to the text system when the family is not
//! installed, before the theme picks its fonts, so every copy of Glint looks the
//! same. An installed JetBrains Mono (perhaps a newer one) is left to win.

use std::borrow::Cow;

use gpui_kit::App;

/// The family the bundled files belong to.
pub const FAMILY: &str = "JetBrains Mono";

/// The bundled font files (about 1.6 MB).
pub const FILES: [&[u8]; 6] = [
    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
];

/// Whether the text system finds [`FAMILY`] itself (it falls back to another
/// family for a name it does not know).
pub fn available(cx: &App) -> bool {
    let text = cx.text_system();
    let id = text.resolve_font(&gpui_kit::font(FAMILY));
    text.get_font_for_id(id)
        .is_some_and(|font| font.family.as_ref() == FAMILY)
}

/// Registers the bundled JetBrains Mono unless it is installed. Returns whether
/// the bundled files were registered.
pub fn install(cx: &App) -> bool {
    if available(cx) {
        return false;
    }
    let files = FILES.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
    match cx.text_system().add_fonts(files) {
        Ok(()) => true,
        Err(error) => {
            log::warn!("the bundled JetBrains Mono could not be loaded: {error:#}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_files_are_the_family() {
        for bytes in FILES {
            assert!(
                bytes.starts_with(&[0, 1, 0, 0]),
                "a TrueType font (sfnt version 1.0)"
            );
            // The family name is in the name table, UTF-16 big-endian on Apple's
            // and Microsoft's platforms.
            let utf16: Vec<u8> = FAMILY.encode_utf16().flat_map(u16::to_be_bytes).collect();
            assert!(
                bytes.windows(utf16.len()).any(|w| w == utf16.as_slice()),
                "names {FAMILY}"
            );
        }
    }

    /// On a Mac without JetBrains Mono, GPUI finds a family in the fonts handed
    /// to `add_fonts` first (font-kit's memory source, by family name). The six
    /// files must come back as one family with every weight and style Glint draws.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_bundled_files_are_found_as_one_family() {
        use font_kit::handle::Handle;
        use font_kit::properties::Style;
        use font_kit::sources::mem::MemSource;
        use std::sync::Arc;

        let handles = FILES
            .iter()
            .map(|bytes| Handle::from_memory(Arc::new(bytes.to_vec()), 0));
        let source = MemSource::from_fonts(handles).expect("the files load");
        let family = source.select_family_by_name(FAMILY).expect("the family");
        let mut faces: Vec<(u32, bool)> = family
            .fonts()
            .iter()
            .map(|handle| {
                let font = handle.load().expect("a face loads");
                let properties = font.properties();
                (
                    glint_platform::num::saturate::<u32>(properties.weight.0.round()),
                    properties.style == Style::Italic,
                )
            })
            .collect();
        faces.sort();
        assert_eq!(
            faces,
            [
                (400, false),
                (400, true),
                (500, false),
                (600, false),
                (700, false),
                (700, true)
            ]
        );
    }
}
