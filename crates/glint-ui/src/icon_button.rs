//! Square icon buttons (`.ib` in the mockups: `radius.md`, transparent), in a
//! few fixed sizes ([`IconButtonSize`]) — never a size of its own, so icons
//! side by side anywhere in Glint are the same size:
//!
//! | Size | Button | Icon | Where |
//! |---|---|---|---|
//! | `Toolbar` (the default) | `metrics.icon_button` (24px; the density's tab pill − 2) | 14px | a tool's header ([`crate::ToolHeader`]), toolbars, rows, section headers |
//! | `Small` | `metrics.icon_button_sm` (20px; a row − 4) | 12px | inside a field or a card |
//! | `TitleBar` | 28px | 16px | the window's title bar |
//! | `Large` | 32px | 16px | a player's controls |
//!
//! ```ignore
//! use glint_ui::{IconButton, IconName};
//! IconButton::new("toggle-left", IconName::PanelLeft)
//!     .size(IconButtonSize::TitleBar)
//!     .toggled(left_visible)                 // on = text.primary, off = text.muted
//!     .tooltip("Left panel ⌘1")
//!     .on_click(|_, window, cx| { /* … */ });
//! IconButton::new("smart", IconName::Zap).accent(true);      // emerald tint
//! IconButton::new("bell", IconName::Bell).indicator(true);   // emerald dot
//! // Title-bar panel toggles: solid icon when open, dashed + faint when closed.
//! IconButton::panel_toggle("toggle-right", PanelSide::Right, false);
//! ```

use std::rc::Rc;

use glint_kit::Icon;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::tooltip::TooltipTrigger as _;
use gpui_kit::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use crate::assets::IconName;
use crate::style::sizes;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Which panel a title-bar toggle controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelSide {
    /// The left panel (⌘B).
    Left,
    /// The bottom panel (⌘J).
    Bottom,
    /// The right panel (⌥⌘B).
    Right,
}

impl PanelSide {
    /// The Lucide icon of the toggle: `panel-*` when the panel is open,
    /// `panel-*-dashed` when it is closed (DESIGN.md title bar).
    pub fn icon(self, open: bool) -> IconName {
        match (self, open) {
            (PanelSide::Left, true) => IconName::PanelLeft,
            (PanelSide::Left, false) => IconName::PanelLeftDashed,
            (PanelSide::Bottom, true) => IconName::PanelBottom,
            (PanelSide::Bottom, false) => IconName::PanelBottomDashed,
            (PanelSide::Right, true) => IconName::PanelRight,
            (PanelSide::Right, false) => IconName::PanelRightDashed,
        }
    }
}

/// How big an icon button is: its button and icon sizes, by where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconButtonSize {
    /// Inside a field or a card.
    Small,
    /// A tool's header, a toolbar, a row: the size almost every icon button has.
    #[default]
    Toolbar,
    /// The window's title bar.
    TitleBar,
    /// A player's controls.
    Large,
}

impl IconButtonSize {
    /// The button's side and its icon's, in `t`'s density.
    pub fn pixels(self, t: &glint_theme::Theme) -> (Pixels, Pixels) {
        match self {
            IconButtonSize::Small => (t.metrics.icon_button_sm, px(12.)),
            IconButtonSize::Toolbar => (t.metrics.icon_button, px(14.)),
            IconButtonSize::TitleBar => (sizes::ICON_BUTTON, sizes::ICON),
            IconButtonSize::Large => (px(32.), px(16.)),
        }
    }

    /// The kit's size next to it, which has its corner.
    fn kit(self) -> ButtonSize {
        match self {
            IconButtonSize::Small => ButtonSize::IconXs,
            IconButtonSize::Toolbar => ButtonSize::IconSm,
            IconButtonSize::TitleBar => ButtonSize::Icon,
            IconButtonSize::Large => ButtonSize::IconLg,
        }
    }

    /// `button` as a square of this size without a fill of its own.
    fn dress(self, button: Button, t: &glint_theme::Theme) -> Button {
        let (side, _) = self.pixels(t);
        button.ghost().size(self.kit()).w(side).h(side)
    }
}

/// A transparent square button showing one Lucide icon.
///
/// shadcn: the kit's `Button` (`ghost`, icon only) in the named sizes of DESIGN.md "Tool headers
/// and icon buttons".
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    size: IconButtonSize,
    toggled: Option<bool>,
    faint_when_off: bool,
    accent: bool,
    indicator: bool,
    disabled: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    icon_selector: Option<SharedString>,
}

impl IconButton {
    /// A [`IconButtonSize::Toolbar`] button.
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            icon,
            size: IconButtonSize::Toolbar,
            toggled: None,
            faint_when_off: false,
            accent: false,
            indicator: false,
            disabled: false,
            tooltip: None,
            on_click: None,
            icon_selector: None,
        }
    }

    /// Names the icon for tests (`debug_bounds`), where its size is what they check.
    pub fn icon_selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.icon_selector = Some(selector.into());
        self
    }

    /// Makes this a toggle: `true` draws the icon in `text.primary`, `false` in
    /// `text.muted` (the panel toggles in the title bar).
    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    /// A title-bar panel toggle: the solid panel icon in `text.primary` when
    /// `open`, the dashed variant in `text.faint` when closed.
    pub fn panel_toggle(id: impl Into<ElementId>, side: PanelSide, open: bool) -> Self {
        let mut button = Self::new(id, side.icon(open))
            .size(IconButtonSize::TitleBar)
            .toggled(open);
        button.faint_when_off = true;
        button
    }

    /// A toggle that is off draws its icon in `text.faint`, not `text.muted` (a chat's follow
    /// switch).
    pub fn faint_when_off(mut self) -> Self {
        self.faint_when_off = true;
        self
    }

    /// Emerald tint (icon in accent, `accent.soft` fill), e.g. Smart mode on.
    pub fn accent(mut self, on: bool) -> Self {
        self.accent = on;
        self
    }

    /// Shows a small accent dot in the top-right corner (notifications).
    pub fn indicator(mut self, on: bool) -> Self {
        self.indicator = on;
        self
    }

    /// Dims the button and ignores clicks.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its size (default [`IconButtonSize::Toolbar`]).
    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Hover tooltip text.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Click handler.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let (side, icon_side) = self.size.pixels(t);
        let color = match self.toggled {
            Some(true) => t.text.primary,
            Some(false) if self.faint_when_off => t.text.faint,
            _ => t.text.muted,
        };
        let (accent, soft) = (t.accent.primary, t.accent.soft);
        let icon = Icon::new(self.icon)
            .size(icon_side)
            .when(self.accent && !self.disabled, |icon| icon.color(accent));
        self.size
            .dress(Button::new(self.id), t)
            .text_color(color)
            .disabled(self.disabled)
            .when(self.accent, |button| button.bg(soft))
            .child(
                div()
                    .flex_none()
                    .when_some(self.icon_selector, |icon, selector| {
                        icon.debug_selector(move || selector.to_string())
                    })
                    .child(icon),
            )
            .when(self.indicator, |button| {
                button.child(
                    div()
                        .absolute()
                        .top(side * 0.2)
                        .right(side * 0.2)
                        .size(sizes::DOT)
                        .rounded_full()
                        .bg(accent),
                )
            })
            .when_some(self.tooltip, |button, text| {
                button
                    .accessibility_label(text.clone())
                    .tip(move |_, _| crate::tooltip(text.clone()))
            })
            .when_some(self.on_click, |button, handler| {
                button.on_click(move |event, window, cx| {
                    // Not a click of the title bar or the row it is in.
                    cx.stop_propagation();
                    handler(event, window, cx)
                })
            })
    }
}

/// An [`IconButton`] that opens a menu or a popover: drawn the same (size,
/// corner, colors), so it sits beside icon buttons as one of them, and takes
/// the kit's `dropdown_menu_with_anchor` as the kit's own buttons do (and is a
/// popover's trigger). While what it opened is open it shows as pressed.
///
/// ```ignore
/// use glint_kit::dropdown_menu::DropdownMenu as _;
/// IconMenuButton::new("git-more", IconName::Ellipsis)
///     .tooltip("More Actions")
///     .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, _| menu.label("…"));
/// ```
///
/// shadcn: the kit's `Button` (`ghost`, icon only) in the named sizes of [`IconButton`].
#[derive(IntoElement)]
pub struct IconMenuButton {
    base: Button,
    icon: IconName,
    size: IconButtonSize,
    open: bool,
    tooltip: Option<SharedString>,
}

impl IconMenuButton {
    /// A [`IconButtonSize::Toolbar`] button showing `icon`.
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            base: Button::new(id),
            icon,
            size: IconButtonSize::Toolbar,
            open: false,
            tooltip: None,
        }
    }

    /// Its size, as [`IconButton::size`].
    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// The tooltip on hover.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

impl Styled for IconMenuButton {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for IconMenuButton {
    fn interactivity(&mut self) -> &mut gpui_kit::Interactivity {
        self.base.interactivity()
    }
}

impl gpui_kit::base::Selectable for IconMenuButton {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for IconMenuButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let (_, icon_side) = self.size.pixels(t);
        let open = self.open;
        self.size
            .dress(self.base, t)
            .open(open)
            .when(!open, |button| button.text_color(t.text.muted))
            .icon(Icon::new(self.icon).size(icon_side))
            .when_some(self.tooltip, |button, text| {
                button
                    .accessibility_label(text.clone())
                    .when(!open, |button| {
                        button.tip(move |_, _| crate::tooltip(text.clone()))
                    })
            })
    }
}
