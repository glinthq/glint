//! API 0.3 adds an editing session to the view. Its host functions are the
//! ones from 0.1, so all three worlds check permissions in the same place.

use wasmtime::component::{HasSelf, Linker};

use crate::state::State;
use crate::v0_1::bindings::glint::extension::host;

// The WIT documents each record as a whole. Bindgen leaves its fields bare.
#[allow(missing_docs)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/v0.3/extension.wit",
        world: "extension",
        with: {
            "glint:extension/types": crate::v0_1::bindings::glint::extension::types,
            "glint:extension/host": crate::v0_1::bindings::glint::extension::host,
        },
    });
}

pub use crate::v0_1::bindings::glint::extension::types::TextEdit as EditText;
pub(crate) use bindings::Extension as Bindings;
pub(crate) use bindings::ExtensionPre as BindingsPre;
pub use bindings::glint::extension::views::{
    ActionState, Align, Answer, Button, Cursor, Event, Layer, Line, Mark, Paste, Phase, Point,
    Pointer, Rect, TextField, ViewFile as EditFile,
};

// Reuse the first API's functions under the name the new component imports.
// The generated linker for a shared interface would use its original version.
pub(crate) fn add_to_linker(linker: &mut Linker<State>) -> wasmtime::Result<()> {
    host::add_to_linker_instance::<State, HasSelf<State>>(
        &mut linker.instance("glint:extension/host@0.3.0")?,
        |state| state,
    )
}

/// Keep coordinates finite even after converting them to screen pixels at the
/// maximum zoom. A drawing may start at a negative coordinate.
fn coordinate(value: f64) -> bool {
    value.abs() <= 1_000_000_000.
}

fn id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256
}

impl Rect {
    fn drawable(&self) -> bool {
        coordinate(self.x)
            && coordinate(self.y)
            && coordinate(self.width)
            && coordinate(self.height)
            && self.width >= 0.
            && self.height >= 0.
    }
}

impl Point {
    fn drawable(&self) -> bool {
        coordinate(self.x) && coordinate(self.y)
    }
}

impl Answer {
    /// Checks a reply before passing it to the renderer. The tab checks
    /// layer membership, ordering and edit offsets against its actual state.
    pub fn is_drawable(&self) -> bool {
        let mut bytes = 0usize;
        self.bounds.drawable()
            && self.changed.iter().all(|layer| {
                bytes = bytes.saturating_add(layer.svg.as_ref().map_or(0, String::len));
                bytes <= crate::limits::LARGEST_PICTURE
                    && id(&layer.id)
                    && coordinate(layer.x)
                    && coordinate(layer.y)
            })
            && self.removed.iter().all(|name| id(name))
            && self.order.iter().flatten().all(|name| id(name))
            && self.actions.iter().all(|action| id(&action.id))
            && self.marks.iter().all(|mark| match mark {
                Mark::Frame(rect) | Mark::Area(rect) => rect.drawable(),
                Mark::Handle(point) => point.drawable(),
                Mark::Line(line) => line.from.drawable() && line.to.drawable(),
            })
            && self.field.as_ref().is_none_or(|field| {
                field.bounds.drawable()
                    && field.size > 0.
                    && field.size <= 10_000.
                    && (0.5..=10.).contains(&field.line_height)
                    && field
                        .wrap
                        .is_none_or(|width| width > 0. && coordinate(width))
                    && field.font.len() <= 256
                    && field
                        .color
                        .strip_prefix('#')
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            })
    }
}
