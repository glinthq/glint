//! The pictures an agent made, under their steps: read and scaled down in the background the first
//! time a step is drawn, from the file Codex saved or from the bytes that came with the step.
//! Nothing is fetched from the network.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_agent::attachment::base64_decode;
use glint_agent::tools as agent_tools;
use glint_agent::{EntryId, ToolCall};
use glint_l10n::tr;
use glint_platform::num::saturate;
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Task, div, img, prelude::FluentBuilder as _, px,
};

use super::{AgentEvent, AgentView};

/// The longer side of a picture in the chat, in the window's pixels.
const SIDE: u32 = 320;
/// The longer side kept to draw from: two of the screen's pixels for one of the window's.
const KEPT_SIDE: u32 = SIDE * 2;
/// The largest file read, in bytes, and the longest side and the most memory decoding takes: a
/// broken file must not claim a picture of any size.
const MOST_BYTES: u64 = 64 * 1024 * 1024;
const MOST_SIDE: u32 = 16_384;
const MOST_MEMORY: u64 = 512 * 1024 * 1024;
/// How many pictures a chat keeps ready; past that, those drawn are read again.
const KEPT: usize = 64;

/// The pictures of a chat's steps, by the step's entry.
#[derive(Default)]
pub(super) struct Pictures(HashMap<EntryId, Picture>);

enum Picture {
    Reading(#[expect(dead_code, reason = "the reading ends when it is dropped")] Task<()>),
    Ready(Ready),
    /// It is gone, or is no picture.
    Broken,
}

#[derive(Clone)]
struct Ready {
    image: Arc<RenderImage>,
    /// The size it is drawn at.
    size: (u32, u32),
}

/// Where a picture's bytes are.
enum Source {
    File(PathBuf),
    /// Base64, as it came.
    Data(String),
}

/// `size` made to fit `side` on its longer side; one that fits stays as it is.
fn fit(size: (u32, u32), side: u32) -> (u32, u32) {
    let longer = size.0.max(size.1);
    if longer <= side {
        return size;
    }
    let scaled = |length: u32| {
        let length = u64::from(length) * u64::from(side) / u64::from(longer);
        saturate::<u32>(length).max(1)
    };
    (scaled(size.0), scaled(size.1))
}

/// Reads and decodes a picture; `None` for what is no picture. For the background.
fn read(source: Source) -> Option<Ready> {
    let bytes = match source {
        Source::File(path) => {
            let about = std::fs::metadata(&path).ok()?;
            if !about.is_file() || about.len() > MOST_BYTES {
                return None;
            }
            std::fs::read(&path).ok()?
        }
        Source::Data(data) => base64_decode(&data)?,
    };
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST_SIDE);
    limits.max_image_height = Some(MOST_SIDE);
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let natural = (picture.width(), picture.height());
    if natural.0 == 0 || natural.1 == 0 {
        return None;
    }
    let kept = fit(natural, KEPT_SIDE);
    let mut pixels = if kept == natural {
        picture.into_rgba8()
    } else {
        picture.thumbnail_exact(kept.0, kept.1).into_rgba8()
    };
    // GPUI's rasters are BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Ready {
        image: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
        size: fit(natural, SIDE),
    })
}

impl AgentView {
    /// The picture of the step `id`: its file in Glint at a click, where it has one.
    pub(super) fn render_picture(
        &mut self,
        id: EntryId,
        call: &ToolCall,
        file: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        if !self.pictures.0.contains_key(&id) {
            self.read_picture(id, call, file, cx);
        }
        let ready = match self.pictures.0.get(&id) {
            Some(Picture::Ready(ready)) => ready.clone(),
            Some(Picture::Broken) => {
                return div()
                    .debug_selector(move || format!("agent-picture-broken-{}", id.0))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(SharedString::from(tr!(
                        glint_ui::locale(cx),
                        "The picture cannot be shown"
                    )))
                    .into_any_element();
            }
            Some(Picture::Reading(_)) | None => return div().into_any_element(),
        };
        let (width, height) = ready.size;
        let side = |length: u32| px(saturate::<u16>(length).into());
        let opens = file.map(PathBuf::from);
        div()
            .id(("agent-picture", id.0))
            .debug_selector(move || format!("agent-picture-{}", id.0))
            .w(side(width))
            .h(side(height))
            .max_w_full()
            .rounded(t.radius.md)
            .overflow_hidden()
            .when_some(opens, |picture, path| {
                picture
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AgentEvent::OpenFile {
                            path: path.clone(),
                            line: None,
                        });
                    }))
            })
            .child(
                img(ready.image)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .rounded(t.radius.md),
            )
            .into_any_element()
    }

    fn read_picture(
        &mut self,
        id: EntryId,
        call: &ToolCall,
        file: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.pictures.0.len() >= KEPT {
            self.forget_pictures(cx);
        }
        let source = match file {
            Some(file) => Source::File(Path::new(file).to_path_buf()),
            None => Source::Data(
                agent_tools::picture_bytes(call)
                    .unwrap_or_default()
                    .to_owned(),
            ),
        };
        let reading = cx.background_spawn(async move { read(source) });
        let task = cx.spawn(async move |this, cx| {
            let picture = reading.await.map_or(Picture::Broken, Picture::Ready);
            this.update(cx, |this, cx| {
                this.pictures.0.insert(id, picture);
                // Its row grew.
                this.remeasure(cx);
            })
            .ok();
        });
        self.pictures.0.insert(id, Picture::Reading(task));
    }

    /// Lets the pictures go, and what the windows drew of them.
    pub(super) fn forget_pictures(&mut self, cx: &mut Context<Self>) {
        let pictures = std::mem::take(&mut self.pictures.0);
        // Not while a window draws: that one would keep what it drew.
        cx.defer(move |cx| {
            for picture in pictures.into_values() {
                if let Picture::Ready(ready) = picture {
                    cx.drop_image(ready.image, None);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_and_never_grows() {
        for (natural, drawn) in [
            ((1024, 1024), (320, 320)),
            ((1536, 1024), (320, 213)),
            ((1024, 1536), (213, 320)),
            ((200, 100), (200, 100)),
            ((320, 320), (320, 320)),
            // A line is still there.
            ((10_000, 1), (320, 1)),
        ] {
            assert_eq!(fit(natural, SIDE), drawn, "{natural:?}");
        }
    }
}
