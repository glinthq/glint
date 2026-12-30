//! Files and pictures that go with what the person writes: the chat's next message and New
//! Task's text. Both take them the same way, dropped from Finder or the Files tree, or pasted
//! (copied files, a copied picture or a screenshot), and show them as the same chips.

use std::path::PathBuf;

use glint_agent::{Attachment, AttachmentKind};
use glint_kit::attachment as kit;
use glint_l10n::tr;
use glint_ui::{FileIcon, IconName};
use gpui_kit::{
    App, ClickEvent, ClipboardEntry, ClipboardItem, ElementId, ParentElement as _, SharedString,
    Window, prelude::FluentBuilder as _,
};

/// What a paste attaches: the files the clipboard holds (copied in Finder), else a picture
/// it holds (a screenshot, an image copied in another app), saved to a temporary file.
/// Empty when it holds text: the field takes that, also when a picture comes along with it
/// (a copied piece of a page).
pub fn clipboard_paths(item: &ClipboardItem) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut has_text = false;
    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(files) => {
                paths.extend(files.paths().iter().cloned());
            }
            ClipboardEntry::String(text) => has_text |= !text.text().trim().is_empty(),
            _ => {}
        }
    }
    if paths.is_empty() && !has_text {
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry
                && let Some(path) = save_pasted_image(image)
            {
                paths.push(path);
            }
        }
    }
    paths
}

/// Saves a pasted picture to a temporary file (the CLI takes pictures as files or bytes; a
/// file also gives the chip its thumbnail). Each paste gets a folder of its own, so the file
/// keeps a plain name, `image.png`, on the chip and wherever it is copied.
fn save_pasted_image(image: &gpui_kit::Image) -> Option<PathBuf> {
    use gpui_kit::ImageFormat;
    let extension = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Svg => "svg",
        _ => "png",
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir()
        .join("glint-agent-pasted")
        .join(stamp.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("image.{extension}"));
    std::fs::write(&path, &image.bytes).ok()?;
    Some(path)
}

/// Whether GPUI draws `attachment` as a thumbnail; other pictures show their file icon.
fn has_thumbnail(attachment: &Attachment) -> bool {
    attachment.kind == AttachmentKind::Image
        && attachment
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                [
                    "png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "tif", "tiff",
                ]
                .contains(&ext.to_ascii_lowercase().as_str())
            })
}

/// What pressing a chip, or its ×, does.
pub type OnPress = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A chip for an attachment, the kit's `Attachment`: a thumbnail or file icon and the name;
/// with `on_remove`, a × that calls it. `opens`: what a click on the chip does.
pub fn chip(
    id: SharedString,
    attachment: &Attachment,
    on_remove: Option<OnPress>,
    opens: Option<OnPress>,
    cx: &App,
) -> kit::Attachment {
    let name = SharedString::from(attachment.name());
    let media = kit::AttachmentMedia::new();
    let media = match attachment.kind {
        AttachmentKind::Folder => media.child(FileIcon::folder(false)),
        _ if has_thumbnail(attachment) => media
            .variant(kit::AttachmentMediaVariant::Image)
            .image(attachment.path.clone()),
        _ => media.child(FileIcon::for_path(&name)),
    };
    let locale = glint_ui::locale(cx);
    kit::Attachment::new(id.clone())
        .size(kit::AttachmentSize::Sm)
        .media(media)
        .content(kit::AttachmentContent::new().title(kit::AttachmentTitle::text(name.clone())))
        .when_some(opens, |chip, opens| {
            chip.trigger(
                kit::AttachmentTrigger::new((ElementId::from(id.clone()), "open"), opens)
                    .accessibility_label(name.clone()),
            )
        })
        .when_some(on_remove, |chip, on_remove| {
            chip.actions(
                kit::AttachmentActions::new().child(
                    kit::attachment_action((ElementId::from(id), "remove"))
                        .icon(IconName::X)
                        .accessibility_label(tr!(locale, "Remove {name}", name = name))
                        .on_click(on_remove),
                ),
            )
        })
}
