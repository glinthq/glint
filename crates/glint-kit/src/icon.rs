//! An icon inside a component.

use gpui_kit::assets::IconNamed;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Hsla, InteractiveElement as _, IntoElement, Pixels, RenderOnce, SharedString, Styled as _,
    Transformation, Window, percentage, svg,
};

use crate::tokens::ICON;

/// A Lucide icon as shadcn's components draw it: 1 rem, in the color of the text it is beside
/// (`[&_svg:not([class*='size-'])]:size-4`).
///
/// ```ignore
/// PopupMenuItem::new("Copy").icon(IconName::Copy)
/// ```
///
/// shadcn: `lucide-react`'s icons.
#[derive(IntoElement, Clone, Debug)]
pub struct Icon {
    path: SharedString,
    color: Option<Hsla>,
    size: Option<Pixels>,
    turn: f32,
}

impl<N: IconNamed> From<N> for Icon {
    fn from(name: N) -> Self {
        Self::path(name.path())
    }
}

impl Icon {
    /// The icon `name`.
    pub fn new(name: impl Into<Icon>) -> Self {
        name.into()
    }

    /// The SVG at `path` of the application's assets, drawn in one color.
    pub fn path(path: impl Into<SharedString>) -> Self {
        Self {
            path: path.into(),
            color: None,
            size: None,
            turn: 0.,
        }
    }

    /// A size of its own (`size-3`), which the component it is in leaves alone.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    /// The SVG it shows, for a component that paints it itself.
    pub(crate) fn asset(&self) -> SharedString {
        self.path.clone()
    }

    /// The size a component gives an icon that names none.
    pub(crate) fn size_unless_set(mut self, size: Pixels) -> Self {
        self.size.get_or_insert(size);
        self
    }

    /// Turned clockwise by `turn` of a whole turn.
    pub(crate) fn turned(mut self, turn: f32) -> Self {
        self.turn = turn;
        self
    }

    /// A color of its own: a brand's, a state's.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        svg()
            .path(self.path.clone())
            .flex_none()
            .size(self.size.unwrap_or(ICON))
            .text_color(color)
            .when(self.turn != 0., |icon| {
                icon.with_transformation(Transformation::rotate(percentage(self.turn)))
            })
            // A test finds an icon by what it shows and in what color.
            .when(cfg!(any(test, feature = "test-support")), |icon| {
                icon.debug_selector(|| {
                    let shown = u32::from(gpui_kit::Rgba::from(color));
                    format!("icon {} #{shown:08x}", self.path)
                })
            })
    }
}
