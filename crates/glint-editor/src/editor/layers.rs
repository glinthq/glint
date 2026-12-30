//! The editor's API for the display layers: inlays and blocks. (Line-end notes are
//! [`super::LineAnnotation`]s.)

use gpui_kit::Context;

use super::Editor;
use crate::display_map::{BlockId, BlockProps, Inlay, InlayKind};
use crate::layout::LayoutCache;

impl Editor {
    /// Replaces every inlay of `kind` with `inlays` (offsets in the document's current
    /// text). Inlays of other kinds stay.
    pub fn replace_inlays(&mut self, kind: InlayKind, inlays: Vec<Inlay>, cx: &mut Context<Self>) {
        let rope = self.document.read(cx).text().clone();
        let version = self.document.read(cx).version();
        // Soft wrap re-breaks the rows whose inlays changed, when it describes this text;
        // otherwise the next frame re-wraps everything anyway.
        let current = !self.display.wraps.is_active() || self.wraps_version == version;
        let rows = if current {
            self.display.replace_inlays(kind, inlays, &rope)
        } else {
            self.display.inlays.replace(kind, inlays, &rope)
        };
        if !rows.is_empty() {
            self.cache = LayoutCache::default();
            self.widest_line = 0.0;
            cx.notify();
        }
    }

    /// Adds a block between lines. Returns its name, for [`Self::remove_blocks`].
    pub fn insert_block(&mut self, props: BlockProps, cx: &mut Context<Self>) -> BlockId {
        let rope = self.document.read(cx).text().clone();
        let id = self.display.blocks.insert(props, &rope);
        cx.notify();
        id
    }

    /// Removes the blocks named in `ids`.
    pub fn remove_blocks(&mut self, ids: &[BlockId], cx: &mut Context<Self>) {
        if !self.display.blocks.remove(ids).is_empty() {
            cx.notify();
        }
    }
}
