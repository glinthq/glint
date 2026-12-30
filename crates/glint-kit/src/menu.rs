//! What `dropdown-menu` and `context-menu` share: the surface, the rows, submenus and the keys.
//!
//! [`PopupMenu`] is the open menu, a view that a [`crate::dropdown_menu::DropdownMenu`] or a
//! [`crate::context_menu::ContextMenuExt`] opens, or that an application places itself. It is
//! filled with [`PopupMenuItem`]s and draws them from the parts below ([`MenuContent`],
//! [`MenuItem`] and the rest), which are shadcn's by class.
//!
//! ```ignore
//! PopupMenu::build(window, cx, |menu, window, cx| {
//!     menu.label("Tabs")
//!         .item(PopupMenuItem::new("Close").icon(IconName::X).shortcut("⌘W").on_click(close))
//!         .separator()
//!         .item(PopupMenuItem::new("Wrap Lines").checked(wraps).on_click(toggle))
//!         .submenu("Move to", window, cx, |menu, _, _| menu.item(PopupMenuItem::new("Right")))
//! })
//! ```
//!
//! Ported from gpui-component 0.13.0 (`menu/popup_menu.rs`, `menu/menu_item.rs`), Apache-2.0,
//! Copyright Longbridge: the selection, the keys, submenus and the side they open on, how a menu
//! closes. The look is shadcn's.

use std::rc::Rc;

use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_kit::base::{
    A11yDisabledExt as _, ElementExt as _, LayoutDirection, LogicalStyledExt as _, POPUP_PRIORITY,
    Side,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, AvailableSpace, Bounds, ClickEvent, Context,
    DismissEvent, Div, Edges, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, Keystroke, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Render, RenderOnce, Role, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement, Styled as _, TestSupportExt as _, WeakEntity, Window,
    anchored, canvas, deferred, div, point, px,
};

use smallvec::SmallVec;

use crate::Icon;
use crate::part::{From, comes_in, dressed, part};
use crate::scroll_area::bars;
use crate::tokens::{self, Elevation, TEXT_SM, TEXT_XS, colors, elevation, rem};

/// The key context of an open menu.
pub const KEY_CONTEXT: &str = "PopupMenu";

/// Binds the menu's keys: ↑ ↓ ← → ↵ and Esc.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("enter", Confirm { secondary: false }, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("up", SelectUp, context),
        KeyBinding::new("down", SelectDown, context),
        KeyBinding::new("left", SelectLeft, context),
        KeyBinding::new("right", SelectRight, context),
    ]);
}

/// Between the edge of a row and what it holds (`px-1.5`).
const ROW_PAD: Pixels = rem(0.375);
/// Between an icon and its label (`gap-1.5`).
const ROW_GAP: Pixels = rem(0.375);
/// Room for the tick at the right (`pr-8`).
const TICK_ROOM: Pixels = rem(2.);
/// From the tick to the row's edge (`right-2`).
const TICK_RIGHT: Pixels = rem(0.5);
/// Around the rows (`p-1`).
const MENU_PAD: Pixels = rem(0.25);
/// A menu is at least this wide (`min-w-32`)…
const MIN_WIDTH: Pixels = rem(8.);
/// …one at the pointer this (`min-w-36`)…
pub(crate) const CONTEXT_MIN_WIDTH: Pixels = rem(9.);
/// …and a submenu this (`min-w-[96px]`).
const SUBMENU_MIN_WIDTH: Pixels = px(96.);
/// The menu's own limit: shadcn's menus take the width of their trigger.
const MAX_WIDTH: Pixels = rem(31.25);
/// How far above its row a submenu starts (`alignOffset = -3`).
const SUBMENU_UP: Pixels = px(3.);
/// What stays clear between a submenu and the window's edges.
const WINDOW_MARGIN: Pixels = px(4.);
/// How many frames a menu that scrolls waits for its rows to be measured before it gives up
/// bringing the checked one into sight.
const SCROLL_TO_CHECKED_FRAMES: u8 = 4;

/// …and a menu of a bar (`min-w-36`) with its submenus (`min-w-32`).
const BAR_MIN_WIDTHS: (Pixels, Pixels) = (rem(9.), rem(8.));

/// Whose rows they are: shadcn draws those of a menu bar with the tick before the label, and the
/// name of a group as large as a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuLook {
    /// A menu of a button, or at the pointer.
    #[default]
    Menu,
    /// A menu of a [`crate::menubar::Menubar`].
    Menubar,
}

/// Whether a row does its thing or removes something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuItemVariant {
    /// shadcn's `default`.
    #[default]
    Default,
    /// shadcn's `destructive`.
    Destructive,
}

/// The surface of a menu.
///
/// shadcn: `DropdownMenuContent`, `ContextMenuContent`, `MenubarContent`; as a submenu's
/// `DropdownMenuSubContent`, `ContextMenuSubContent`, `MenubarSubContent`.
#[derive(IntoElement)]
pub struct MenuContent {
    base: Div,
    submenu: bool,
}
part!(MenuContent);

impl MenuContent {
    /// An empty surface.
    #[expect(
        clippy::new_without_default,
        reason = "an empty menu is not a useful default"
    )]
    pub fn new() -> Self {
        Self {
            base: div(),
            submenu: false,
        }
    }

    /// The surface of a submenu: it floats higher.
    pub fn submenu(mut self, submenu: bool) -> Self {
        self.submenu = submenu;
        self
    }

    /// `rounded-lg bg-popover text-popover-foreground shadow-md ring-1`.
    fn classes<E: gpui_kit::Styled>(surface: E, submenu: bool, cx: &App) -> E {
        let c = colors(cx);
        surface
            .flex()
            .flex_col()
            .rounded(tokens::rounded_lg(cx))
            .bg(c.popover)
            .text_color(c.popover_foreground)
            .shadow(elevation(Self::height(submenu), cx))
    }

    fn height(submenu: bool) -> Elevation {
        if submenu {
            Elevation::Lg
        } else {
            Elevation::Md
        }
    }
}

impl RenderOnce for MenuContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        dressed(self.base, |base| {
            Self::classes(base, self.submenu, cx)
                .p(MENU_PAD)
                .min_w(MIN_WIDTH)
        })
    }
}

/// A row's label, for a group of rows under it.
///
/// shadcn: `DropdownMenuLabel`, `ContextMenuLabel`, `MenubarLabel`.
#[derive(IntoElement)]
pub struct MenuLabel {
    base: Div,
    look: MenuLook,
    inset: bool,
    children: SmallVec<[AnyElement; 1]>,
}
part!(MenuLabel, children);

impl MenuLabel {
    /// An empty label.
    #[expect(clippy::new_without_default, reason = "a label says something")]
    pub fn new() -> Self {
        Self {
            base: div(),
            look: MenuLook::Menu,
            inset: false,
            children: SmallVec::new(),
        }
    }

    /// Whose menu it is in.
    pub fn look(mut self, look: MenuLook) -> Self {
        self.look = look;
        self
    }

    /// Starts where the labels of rows with an icon do.
    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }
}

impl RenderOnce for MenuLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = match self.look {
            MenuLook::Menu => TEXT_XS,
            // `text-sm`
            MenuLook::Menubar => TEXT_SM,
        };
        // `px-1.5 py-1 text-xs font-medium text-muted-foreground data-inset:pl-7`
        dressed(self.base, |base| {
            base.flex()
                .flex_row_dir(cx)
                .gap(ROW_GAP)
                .py(rem(0.25))
                .px(ROW_PAD)
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors(cx).muted_foreground)
                .whitespace_nowrap()
        })
        .when(self.inset, |label| label.child(icon_room()))
        .children(self.children)
    }
}

/// The room of an icon that is not there: `pl-7` is `pl-1.5`, an icon and `gap-1.5`. Made of the
/// same three, it is rounded to the screen's pixels as they are, and labels stand on one line.
fn icon_room() -> Div {
    div().flex_none().w(tokens::ICON)
}

/// A line between two groups of rows.
///
/// shadcn: `DropdownMenuSeparator`, `ContextMenuSeparator`, `MenubarSeparator`.
#[derive(IntoElement)]
pub struct MenuSeparator {
    base: Div,
}
part!(MenuSeparator);

impl MenuSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "as the menu's other parts")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for MenuSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `-mx-1 my-1 h-px bg-border`
        dressed(self.base, |base| {
            base.flex_none()
                .mx(-MENU_PAD)
                .my(rem(0.25))
                .h(px(1.))
                .bg(colors(cx).border)
        })
    }
}

/// The key of a row, at its right.
///
/// shadcn: `DropdownMenuShortcut`, `ContextMenuShortcut`, `MenubarShortcut`.
#[derive(IntoElement)]
pub struct MenuShortcut {
    base: Div,
    highlighted: bool,
}
part!(MenuShortcut);

impl MenuShortcut {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a shortcut names a key")]
    pub fn new() -> Self {
        Self {
            base: div(),
            highlighted: false,
        }
    }

    /// Whether its row is highlighted.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }
}

impl RenderOnce for MenuShortcut {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_XS;
        let c = colors(cx);
        // `ml-auto text-xs text-muted-foreground group-focus:text-accent-foreground`
        dressed(self.base, |base| {
            base.flex_none()
                .ms_auto(cx)
                .text_size(size)
                .line_height(line)
                .whitespace_nowrap()
                .text_color(if self.highlighted {
                    c.accent_foreground
                } else {
                    c.muted_foreground
                })
        })
    }
}

/// `ml-auto`, by the reading direction.
trait AutoMargin: gpui_kit::Styled + Sized {
    fn ms_auto(self, cx: &App) -> Self {
        self.ms(gpui_kit::Length::Auto, cx)
    }
}
impl<E: gpui_kit::Styled> AutoMargin for E {}

/// A row of a menu: what it holds, highlighted, ticked, dimmed or destructive as it is told.
/// [`PopupMenu`] draws its rows with it.
///
/// shadcn: `DropdownMenuItem`, `DropdownMenuCheckboxItem`, `DropdownMenuRadioItem`,
/// `DropdownMenuSubTrigger`, `ContextMenuItem`, `ContextMenuCheckboxItem`,
/// `ContextMenuRadioItem`, `ContextMenuSubTrigger`, `MenubarItem`, `MenubarCheckboxItem`,
/// `MenubarRadioItem`, `MenubarSubTrigger`.
#[derive(IntoElement)]
pub struct MenuItem {
    base: Stateful<Div>,
    look: MenuLook,
    role: Role,
    label: Option<SharedString>,
    position: Option<(usize, usize)>,
    variant: MenuItemVariant,
    inset: bool,
    highlighted: bool,
    disabled: bool,
    checked: Option<bool>,
    opens_submenu: bool,
    children: SmallVec<[AnyElement; 3]>,
}
part!(MenuItem, children);
impl StatefulInteractiveElement for MenuItem {}

impl MenuItem {
    /// An empty row.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            look: MenuLook::Menu,
            role: Role::MenuItem,
            label: None,
            position: None,
            variant: MenuItemVariant::Default,
            inset: false,
            highlighted: false,
            disabled: false,
            checked: None,
            opens_submenu: false,
            children: SmallVec::new(),
        }
    }

    /// Whose menu it is in.
    pub fn look(mut self, look: MenuLook) -> Self {
        self.look = look;
        self
    }

    /// What it does.
    pub fn variant(mut self, variant: MenuItemVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Its content starts where the labels of rows with an icon do.
    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    /// The pointer or the keyboard is on it, or its submenu is open.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// It cannot be chosen now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// It is an option: ticked or not. `None`: a command.
    pub fn checked(mut self, checked: Option<bool>) -> Self {
        self.checked = checked;
        self
    }

    /// It opens a submenu: an arrow at the right.
    pub fn opens_submenu(mut self, opens: bool) -> Self {
        self.opens_submenu = opens;
        self
    }

    /// What assistive technology calls it, and its place among the rows.
    fn described(
        mut self,
        role: Role,
        label: Option<SharedString>,
        position: (usize, usize),
    ) -> Self {
        self.role = role;
        self.label = label;
        self.position = Some(position);
        self
    }
}

impl RenderOnce for MenuItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let lit = self.highlighted && !self.disabled;
        // A menu bar ticks its options before their labels, in the room of an icon: `pl-7 pr-1.5`,
        // and `left-1.5` for the tick.
        let before = self.look == MenuLook::Menubar;
        let inset = self.inset || (before && self.checked.is_some());
        let (size, line) = TEXT_SM;
        let destructive = self.variant == MenuItemVariant::Destructive;
        let text = match (destructive, lit) {
            (true, _) => c.destructive,
            (false, true) => c.accent_foreground,
            (false, false) => c.popover_foreground,
        };
        let fill = if destructive {
            c.destructive
                .opacity(if tokens::is_dark(cx) { 0.2 } else { 0.1 })
        } else {
            c.accent
        };
        // `relative flex items-center gap-1.5 rounded-md px-1.5 py-1 text-sm
        // focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-disabled:opacity-50`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .items_center()
                .gap(ROW_GAP)
                .rounded(tokens::rounded_md(cx))
                .py(rem(0.25))
                .px(ROW_PAD)
                .when(self.checked.is_some() && !before, |row| {
                    row.pe(TICK_ROOM, cx)
                })
                .text_size(size)
                .line_height(line)
                .text_color(text)
                .cursor_default()
                .when(lit, |row| row.bg(fill))
                .when(self.disabled, |row| row.opacity(0.5))
        })
        .test_support()
        .role(self.role)
        .when_some(self.label, |row, label| row.aria_label(label))
        .when_some(self.position, |row, (position, size)| {
            row.aria_position_in_set(position).aria_size_of_set(size)
        })
        .aria_selected(self.highlighted)
        .when_some(self.checked, |row, checked| {
            row.aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
        })
        .when(inset, |row| row.child(icon_room()))
        .children(self.children)
        .when(self.checked == Some(true), |row| {
            row.child(
                div()
                    .debug_selector(|| "menu-tick".into())
                    .absolute()
                    .map(|tick| {
                        if before {
                            tick.inset_s(ROW_PAD, cx)
                        } else {
                            tick.inset_e(TICK_RIGHT, cx)
                        }
                    })
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(Icon::new(IconName::Check)),
            )
        })
        .when(self.opens_submenu, |row| {
            row.child(
                div()
                    .debug_selector(|| "menu-arrow".into())
                    .flex_none()
                    .ms_auto(cx)
                    .child(Icon::new(if LayoutDirection::global(cx).is_rtl() {
                        IconName::ChevronLeft
                    } else {
                        IconName::ChevronRight
                    })),
            )
        })
        .a11y_disabled(self.disabled)
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Draw = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// How a row that is an option says so to assistive technology.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Checkbox,
    Radio,
}

/// What the row holds after its icon.
enum Content {
    Label(SharedString),
    Element(Draw),
    Submenu(SharedString, Entity<PopupMenu>),
}

/// A row that can be chosen, or dimmed.
struct Row {
    content: Content,
    icon: Option<Icon>,
    name: Option<SharedString>,
    shortcut: Option<SharedString>,
    variant: MenuItemVariant,
    disabled: bool,
    checked: Option<(Mark, bool)>,
    on_click: Option<ClickHandler>,
}

impl Row {
    fn new(content: Content) -> Self {
        Self {
            content,
            icon: None,
            name: None,
            shortcut: None,
            variant: MenuItemVariant::Default,
            disabled: false,
            checked: None,
            on_click: None,
        }
    }

    /// What assistive technology reads.
    fn name(&self) -> Option<SharedString> {
        self.name.clone().or_else(|| match &self.content {
            Content::Label(label) | Content::Submenu(label, _) => Some(label.clone()),
            Content::Element(_) => None,
        })
    }
}

enum Kind {
    Separator,
    Label(SharedString),
    Row(Box<Row>),
}

/// What a [`PopupMenu`] is filled with: a row, a label over a group of rows, or a line.
pub struct PopupMenuItem(Kind);

impl PopupMenuItem {
    /// A row that shows `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self::row(Content::Label(label.into()))
    }

    /// A row with a content of its own, beside its icon, key and tick. Give it a name for
    /// assistive technology ([`Self::accessibility_label`]).
    pub fn element<E: IntoElement>(draw: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
        Self::row(Content::Element(Box::new(move |window, cx| {
            draw(window, cx).into_any_element()
        })))
    }

    /// A row that opens `menu` beside it.
    ///
    /// shadcn: `DropdownMenuSub`, `ContextMenuSub`, `MenubarSub`.
    pub fn submenu(label: impl Into<SharedString>, menu: Entity<PopupMenu>) -> Self {
        Self::row(Content::Submenu(label.into(), menu))
    }

    /// A line between two groups.
    pub fn separator() -> Self {
        Self(Kind::Separator)
    }

    /// The name of the group of rows under it.
    pub fn label(label: impl Into<SharedString>) -> Self {
        Self(Kind::Label(label.into()))
    }

    fn row(content: Content) -> Self {
        Self(Kind::Row(Box::new(Row::new(content))))
    }

    /// Changes a row; a label and a line have nothing to change.
    fn with(mut self, change: impl FnOnce(&mut Row)) -> Self {
        if let Kind::Row(row) = &mut self.0 {
            change(row);
        }
        self
    }

    /// The icon before the label.
    pub fn icon(self, icon: impl Into<Icon>) -> Self {
        let icon = icon.into();
        self.with(|row| row.icon = Some(icon))
    }

    /// The name assistive technology reads, for a row with a content of its own.
    pub fn accessibility_label(self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.with(|row| row.name = Some(label))
    }

    /// The key that does the same, as it is to be read (`⌘W`).
    pub fn shortcut(self, key: impl Into<SharedString>) -> Self {
        let key = key.into();
        self.with(|row| row.shortcut = Some(key))
    }

    /// The row cannot be chosen now, by pointer or by key.
    pub fn disabled(self, disabled: bool) -> Self {
        self.with(|row| row.disabled = disabled)
    }

    /// The row is an option that is on or off by itself: a tick at the right when it is on.
    pub fn checked(self, checked: bool) -> Self {
        self.with(|row| row.checked = Some((Mark::Checkbox, checked)))
    }

    /// The row is one of several options, of which one is on: the same tick.
    ///
    /// shadcn: `DropdownMenuRadioGroup`, `ContextMenuRadioGroup`, `MenubarRadioGroup`.
    pub fn radio(self, chosen: bool) -> Self {
        self.with(|row| row.checked = Some((Mark::Radio, chosen)))
    }

    /// The row removes something: shadcn's variant `destructive`.
    pub fn danger(self) -> Self {
        self.with(|row| row.variant = MenuItemVariant::Destructive)
    }

    /// What choosing the row does.
    pub fn on_click(self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.with(|row| row.on_click = Some(Rc::new(handler)))
    }

    fn as_row(&self) -> Option<&Row> {
        match &self.0 {
            Kind::Row(row) => Some(row),
            Kind::Separator | Kind::Label(_) => None,
        }
    }

    fn can_be_chosen(&self) -> bool {
        self.as_row().is_some_and(|row| !row.disabled)
    }

    fn is_separator(&self) -> bool {
        matches!(self.0, Kind::Separator)
    }

    fn is_checked(&self) -> bool {
        self.as_row()
            .and_then(|row| row.checked)
            .is_some_and(|(_, checked)| checked)
    }

    fn opened_menu(&self) -> Option<(&SharedString, &Entity<PopupMenu>)> {
        match &self.as_row()?.content {
            Content::Submenu(label, menu) => Some((label, menu)),
            Content::Label(_) | Content::Element(_) => None,
        }
    }
}

/// An open menu.
///
/// shadcn: `DropdownMenu`, `ContextMenu`; its groups (`DropdownMenuGroup`, `ContextMenuGroup`,
/// `MenubarGroup`) are the rows between two labels or lines.
pub struct PopupMenu {
    focus_handle: FocusHandle,
    look: MenuLook,
    items: Vec<PopupMenuItem>,
    /// What gets the keyboard when the menu closes.
    returns_focus_to: Option<FocusHandle>,
    name: Option<SharedString>,
    selected: Option<usize>,
    min_width: Pixels,
    max_width: Pixels,
    max_height: Option<Pixels>,
    scrollable: bool,
    scroll: ScrollHandle,
    /// Frames left to bring the checked row into sight as the menu opens; zero once it is, so
    /// that the person's own scrolling stays.
    scroll_to_checked: u8,
    /// Where the menu was last drawn.
    bounds: Bounds<Pixels>,
    parent: Option<WeakEntity<Self>>,
    /// The side of its parent this submenu is on, as last drawn.
    side: Side,
    at_pointer: bool,
    /// Each submenu is drawn over the menu it opens from.
    priority: usize,
}

impl EventEmitter<DismissEvent> for PopupMenu {}

impl FluentBuilder for PopupMenu {}

impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PopupMenu {
    fn new(cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            look: MenuLook::Menu,
            items: Vec::new(),
            returns_focus_to: None,
            name: None,
            selected: None,
            min_width: MIN_WIDTH,
            max_width: MAX_WIDTH,
            max_height: None,
            scrollable: false,
            scroll: ScrollHandle::default(),
            scroll_to_checked: SCROLL_TO_CHECKED_FRAMES,
            bounds: Bounds::default(),
            parent: None,
            side: Side::Right,
            at_pointer: false,
            priority: POPUP_PRIORITY,
        }
    }

    /// Makes a menu and fills it with `fill`.
    pub fn build(
        window: &mut Window,
        cx: &mut App,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        cx.new(|cx| fill(Self::new(cx), window, cx))
    }

    /// A menu that opens at the pointer.
    pub(crate) fn build_at_pointer(
        window: &mut Window,
        cx: &mut App,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        Self::build(window, cx, |mut menu, window, cx| {
            menu.min_width = CONTEXT_MIN_WIDTH;
            menu.at_pointer = true;
            fill(menu, window, cx)
        })
    }

    /// A menu of a menu bar.
    pub(crate) fn build_in_bar(
        window: &mut Window,
        cx: &mut App,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        Self::build(window, cx, |mut menu, window, cx| {
            menu.look = MenuLook::Menubar;
            menu.min_width = BAR_MIN_WIDTHS.0;
            fill(menu, window, cx)
        })
    }

    /// Puts the selection on the first row that can be chosen, or on the last: a key opened it.
    pub(crate) fn select_end(&mut self, last: bool, cx: &mut Context<Self>) {
        let mut rows = self.choosable();
        let end = if last { rows.next_back() } else { rows.next() };
        drop(rows);
        if let Some(ix) = end {
            self.select(ix, cx);
        }
    }

    /// Gives the keyboard to `handle` when the menu closes.
    pub fn returns_focus_to(mut self, handle: FocusHandle) -> Self {
        self.returns_focus_to = Some(handle);
        self
    }

    /// The same for a menu that is made already, and for its submenus.
    pub(crate) fn set_returns_focus_to(
        &mut self,
        handle: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        for (_, menu) in self.items.iter().filter_map(PopupMenuItem::opened_menu) {
            menu.update(cx, |menu, cx| menu.set_returns_focus_to(handle.clone(), cx));
        }
        self.returns_focus_to = handle;
    }

    pub(crate) fn focus_goes_back_to(&self) -> Option<FocusHandle> {
        self.returns_focus_to.clone()
    }

    /// The menu's name for assistive technology; a submenu has its row's.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.name = Some(label.into());
        self
    }

    /// At least this wide.
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = width.into();
        self
    }

    /// At most this wide; a longer label is cut with "…".
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = width.into();
        self
    }

    /// At most this high, when it is [`Self::scrollable`]. Else half of the window.
    pub fn max_h(mut self, height: impl Into<Pixels>) -> Self {
        self.max_height = Some(height.into());
        self
    }

    /// The rows scroll when there are more than fit.
    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    /// Adds a row, a label or a line.
    pub fn item(mut self, item: impl Into<PopupMenuItem>) -> Self {
        self.items.push(item.into());
        self
    }

    /// Adds a label over the rows that follow.
    pub fn label(self, label: impl Into<SharedString>) -> Self {
        self.item(PopupMenuItem::label(label))
    }

    /// Adds a line, unless it would be the first or come after another.
    pub fn separator(self) -> Self {
        match self.items.last() {
            None => self,
            Some(last) if last.is_separator() => self,
            Some(_) => self.item(PopupMenuItem::separator()),
        }
    }

    /// Adds a row that opens a menu filled with `fill`.
    pub fn submenu(
        self,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Self {
        self.submenu_with_icon(None, label, window, cx, fill)
    }

    /// The same, with an icon.
    pub fn submenu_with_icon(
        self,
        icon: Option<Icon>,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Self {
        let look = self.look;
        let menu = Self::build(window, cx, |mut menu, window, cx| {
            menu.look = look;
            menu.min_width = match look {
                MenuLook::Menu => SUBMENU_MIN_WIDTH,
                MenuLook::Menubar => BAR_MIN_WIDTHS.1,
            };
            fill(menu, window, cx)
        });
        let item = PopupMenuItem::submenu(label, menu);
        self.item(match icon {
            Some(icon) => item.icon(icon),
            None => item,
        })
    }

    /// Fills an open menu anew with `fill`: what it shows came to be known while it was open.
    /// The keyboard stays in it, and no row is selected.
    pub fn refill(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        fill: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) {
        let mut menu = std::mem::replace(self, Self::new(cx));
        menu.items.clear();
        menu.selected = None;
        *self = fill(menu, window, cx);
        cx.notify();
    }

    /// Whether there is nothing in it.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The submenu of the selected row, which is open.
    fn open_submenu(&self) -> Option<Entity<Self>> {
        let (_, menu) = self.items.get(self.selected?)?.opened_menu()?;
        Some(menu.clone())
    }

    fn choosable(&self) -> impl DoubleEndedIterator<Item = usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.can_be_chosen())
            .map(|(ix, _)| ix)
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.selected != Some(ix) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix);
            cx.notify();
        }
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let from = self.selected.unwrap_or(0);
        let before = self.choosable().rev().find(|ix| *ix < from);
        if let Some(ix) = before.or_else(|| self.choosable().next_back()) {
            self.select(ix, cx);
        }
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let after = self
            .selected
            .and_then(|from| self.choosable().find(|ix| *ix > from));
        if let Some(ix) = after.or_else(|| self.choosable().next()) {
            self.select(ix, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to(Side::Left, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to(Side::Right, window, cx);
    }

    /// ← or →: into the open submenu when it is on that side, out of it when it is not; and from
    /// a submenu back to its parent when that is there.
    fn go_to(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let submenu = self.open_submenu();
        let submenu_side = submenu
            .as_ref()
            .map_or(Side::Right, |menu| menu.read(cx).side);
        let had_submenu = submenu.is_some();
        if submenu_side == side {
            self.enter_submenu(window, cx);
        } else if let Some(menu) = submenu {
            menu.update(cx, |menu, cx| {
                menu.selected = None;
                cx.notify();
            });
        }
        let parent = self.parent.as_ref().and_then(WeakEntity::upgrade);
        let parent_side = if self.side.is_left() {
            Side::Right
        } else {
            Side::Left
        };
        match parent {
            Some(parent) if parent_side == side => {
                self.selected = None;
                parent.update(cx, |parent, cx| {
                    parent.focus_handle.focus(window, cx);
                    cx.notify();
                });
            }
            // For what holds the menu, a bar of menus say.
            None if !had_submenu => cx.propagate(),
            _ => {}
        }
    }

    /// Moves the keyboard into the open submenu, onto its first row.
    fn enter_submenu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(submenu) = self.open_submenu() else {
            return;
        };
        submenu.update(cx, |menu, cx| {
            menu.selected = None;
            let first = menu.choosable().next();
            if let Some(first) = first {
                menu.select(first, cx);
            }
            menu.focus_handle.focus(window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn clicked(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.prevent_default();
        self.selected = Some(ix);
        self.choose(event, window, cx);
    }

    /// A key pressed while the menu is open and something else keeps the keyboard: the field it is
    /// of. Whether the key was the menu's; one with ⌘ or Ctrl closes it and goes on.
    pub(crate) fn pressed_elsewhere(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            self.dismiss(&Cancel, window, cx);
            return false;
        }
        match key.key.as_str() {
            "up" => self.select_up(&SelectUp, window, cx),
            "down" => self.select_down(&SelectDown, window, cx),
            "enter" | "space" => self.confirm(&Confirm { secondary: false }, window, cx),
            "escape" => self.dismiss(&Cancel, window, cx),
            _ => {}
        }
        true
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(&ClickEvent::default(), window, cx);
    }

    /// Does what the selected row does, and closes the menu; a submenu's row opens it.
    fn choose(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self
            .selected
            .and_then(|ix| self.items.get(ix))
            .and_then(PopupMenuItem::as_row)
            .filter(|row| !row.disabled)
        else {
            return;
        };
        if matches!(row.content, Content::Submenu(..)) {
            self.enter_submenu(window, cx);
            return;
        }
        if let Some(handler) = row.on_click.clone() {
            handler(event, window, cx);
        }
        self.dismiss(&Cancel, window, cx);
    }

    /// Closes the menu and the menus it was opened from.
    fn dismiss(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        cx.emit(DismissEvent);
        // The keyboard goes back, unless what was chosen has taken it: a dialog, say.
        let taken = window.focused(cx).is_some() && !self.focus_handle.contains_focused(window, cx);
        if let Some(handle) = self.returns_focus_to.as_ref().filter(|_| !taken) {
            window.focus(handle, cx);
        }
        if let Some(parent) = self.parent.as_ref().and_then(WeakEntity::upgrade) {
            parent.update(cx, |parent, cx| parent.dismiss(&Cancel, window, cx));
        }
    }

    fn pressed_outside(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_parent = self
            .parent
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .is_some_and(|parent| parent.read(cx).bounds.contains(&event.position));
        // The press may be in the open submenu, which then decides itself: closed here, it would
        // be gone before its row's click.
        if in_parent || self.open_submenu().is_some() {
            return;
        }
        self.dismiss(&Cancel, window, cx);
    }

    /// The pointer came to the row `ix`, or left it.
    fn hovered(&mut self, ix: usize, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if over {
            // Another row closes the open submenu: the keyboard comes back out of it.
            let leaves_submenu = self.selected != Some(ix)
                && self
                    .open_submenu()
                    .is_some_and(|menu| menu.focus_handle(cx).contains_focused(window, cx));
            if leaves_submenu {
                self.focus_handle.focus(window, cx);
            }
            self.selected = Some(ix);
        } else if self.selected == Some(ix)
            // The pointer goes from the row into its submenu.
            && self.open_submenu().is_none()
            // A key ends the hover under a pointer that rests: the next arrow goes on from here.
            && !window.last_input_was_keyboard()
        {
            self.selected = None;
        }
        cx.notify();
    }

    /// Brings the checked row of a menu that scrolls to the top as it opens.
    ///
    /// The offset is the distance between the first row and the checked one in the same frame,
    /// so it does not depend on where the menu is. The rows are measured on the first prepaint;
    /// until then this asks for another frame.
    fn scroll_to_checked_row(&mut self, cx: &mut Context<Self>) {
        if !self.scrollable || self.scroll_to_checked == 0 {
            return;
        }
        let checked = self.items.iter().position(PopupMenuItem::is_checked);
        let Some(ix) = checked.filter(|ix| *ix > 0) else {
            self.scroll_to_checked = 0;
            return;
        };
        let (first, checked) = (
            self.scroll.bounds_for_item(0),
            self.scroll.bounds_for_item(ix),
        );
        if let (Some(first), Some(checked)) = (first, checked) {
            self.scroll_to_checked = 0;
            let mut offset = self.scroll.offset();
            offset.y = first.top() - checked.top();
            self.scroll.set_offset(offset);
        } else {
            self.scroll_to_checked -= 1;
            cx.notify();
        }
    }

    /// Ties the submenus to this menu: they close it, and are drawn over it.
    fn adopt_submenus(&self, cx: &mut Context<Self>) {
        let parent = cx.weak_entity();
        for (label, menu) in self.items.iter().filter_map(PopupMenuItem::opened_menu) {
            if menu.read(cx).parent.is_none() {
                menu.update(cx, |menu, _| {
                    menu.parent = Some(parent.clone());
                    menu.priority = self.priority + 1;
                    menu.name.get_or_insert_with(|| label.clone());
                });
            }
        }
    }

    fn render_row(
        &self,
        ix: usize,
        row: &Row,
        icons: bool,
        position: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MenuItem {
        let highlighted = self.selected == Some(ix);
        let name = row.name();
        let role = match row.checked {
            Some((Mark::Checkbox, _)) => Role::MenuItemCheckBox,
            Some((Mark::Radio, _)) => Role::MenuItemRadio,
            None => Role::MenuItem,
        };
        let element = MenuItem::new(ix)
            .look(self.look)
            .variant(row.variant)
            .inset(icons && row.icon.is_none())
            .highlighted(highlighted)
            .disabled(row.disabled)
            .checked(row.checked.map(|(_, checked)| checked))
            .opens_submenu(matches!(row.content, Content::Submenu(..)))
            .described(role, name.clone(), position)
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.hovered(ix, *over, window, cx);
            }))
            .when(!row.disabled, |element| {
                element
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, event, window, cx| {
                        this.clicked(ix, event, window, cx);
                    }))
            })
            .children(row.icon.clone())
            .child(
                div()
                    .debug_selector(move || format!("menu-content {ix}"))
                    .flex_1()
                    .min_w_0()
                    .map(|content| match &row.content {
                        Content::Element(draw) => {
                            content.flex().items_center().child(draw(window, cx))
                        }
                        Content::Label(label) | Content::Submenu(label, _) => {
                            content.truncate().child(label.clone())
                        }
                    }),
            )
            .when_some(row.shortcut.clone(), |element, key| {
                let selector = match &name {
                    Some(name) => format!("{name} {key}"),
                    None => key.to_string(),
                };
                element.child(
                    MenuShortcut::new()
                        .highlighted(highlighted && !row.disabled)
                        .debug_selector(move || selector)
                        // A label that is as long as the menu is wide keeps its distance.
                        .ps(rem(0.625), cx)
                        .child(key),
                )
            });
        match &row.content {
            Content::Submenu(_, menu) if highlighted && !row.disabled => {
                element.child(beside(menu.clone(), self.priority + 1, cx))
            }
            _ => element,
        }
    }

    fn render_items(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let icons = self
            .items
            .iter()
            .filter_map(PopupMenuItem::as_row)
            .any(|row| {
                row.icon.is_some() || (self.look == MenuLook::Menubar && row.checked.is_some())
            });
        // Lines are not in the accessibility tree, so the rest is counted without them.
        let count = self
            .items
            .iter()
            .filter(|item| !item.is_separator())
            .count();
        let last = self.items.len().saturating_sub(1);
        let mut position = 0;
        self.items
            .iter()
            .enumerate()
            // A line with nothing under it is not drawn.
            .filter(|(ix, item)| !(*ix == last && item.is_separator()))
            .map(|(ix, item)| match &item.0 {
                Kind::Separator => MenuSeparator::new()
                    .debug_selector(move || format!("menu-separator {ix}"))
                    .into_any_element(),
                Kind::Label(label) => {
                    position += 1;
                    MenuLabel::new()
                        .look(self.look)
                        .inset(icons)
                        .debug_selector(move || format!("menu-label {ix}"))
                        .child(label.clone())
                        .into_any_element()
                }
                Kind::Row(row) => {
                    position += 1;
                    self.render_row(ix, row, icons, (position, count), window, cx)
                        .into_any_element()
                }
            })
            .collect()
    }

    /// Where the menu slides in from.
    fn comes_from(&self) -> From {
        match (self.parent.is_some(), self.side) {
            (true, Side::Left) => From::Right,
            (true, Side::Right) => From::Left,
            (false, _) if self.at_pointer => From::Left,
            (false, _) => From::Above,
        }
    }
}

impl Render for PopupMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.adopt_submenus(cx);
        self.scroll_to_checked_row(cx);

        let max_height = self.max_height.unwrap_or_else(|| {
            let half = window.window_bounds().get_bounds().size.height * 0.5;
            half.min(rem(28.125))
        });
        let submenu = self.parent.is_some();
        let rows = self.render_items(window, cx);
        let view = cx.entity();
        let surface = MenuContent::classes(div().id("popup-menu"), submenu, cx)
            .test_support()
            .role(Role::Menu)
            .when_some(self.name.clone(), |menu, name| menu.aria_label(name))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .on_mouse_down_out(cx.listener(Self::pressed_outside))
            .relative()
            .occlude()
            .child(
                div()
                    .id("items")
                    .flex()
                    .flex_col()
                    .p(MENU_PAD)
                    .min_w(self.min_width)
                    .max_w(self.max_width)
                    .when(self.scrollable, |rows| {
                        rows.max_h(max_height)
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                    })
                    .children(rows),
            )
            // Measured on the surface: on the rows the probe would count as something to scroll.
            .on_prepaint(move |bounds, _, cx| {
                view.update(cx, |menu, cx| {
                    menu.bounds = bounds;
                    if let Some(parent) = menu.parent.as_ref().and_then(WeakEntity::upgrade) {
                        menu.side = side_of(bounds, parent.read(cx).bounds);
                    }
                });
            })
            .when(self.scrollable, |menu| {
                menu.child(bars("scrollbar", &self.scroll, true, false))
            });

        let from = self.comes_from();
        let shadow = elevation(MenuContent::height(submenu), cx);
        comes_in(
            surface,
            ("menu-enter", cx.entity_id()),
            move || from,
            shadow,
            tokens::ENTER,
            cx,
        )
    }
}

/// `menu` beside the row this is a child of: on its right, or on its left where it does not fit.
/// It is laid out once the row has its place, so that the first frame knows which.
fn beside(menu: Entity<PopupMenu>, priority: usize, cx: &App) -> impl IntoElement {
    let (corner, anchor) = if LayoutDirection::global(cx).is_rtl() {
        (Anchor::TopLeft, Anchor::TopRight)
    } else {
        (Anchor::TopRight, Anchor::TopLeft)
    };
    canvas(
        move |row, window, cx| {
            let from = Bounds::new(
                point(row.left(), row.top() - SUBMENU_UP),
                gpui_kit::size(row.size.width, row.size.height + SUBMENU_UP * 2.),
            );
            let mut submenu = deferred(
                anchored()
                    .attach(from, corner)
                    .anchor(anchor)
                    .snap_to_window_with_margin(Edges::all(WINDOW_MARGIN))
                    .child(div().id("submenu").test_support().occlude().child(menu)),
            )
            .with_priority(priority)
            .into_any_element();
            submenu.prepaint_as_root(row.origin, AvailableSpace::min_size(), window, cx);
            submenu
        },
        |_, mut submenu, window, cx| submenu.paint(window, cx),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The side of `parent` a submenu drawn at `bounds` is on.
fn side_of(bounds: Bounds<Pixels>, parent: Bounds<Pixels>) -> Side {
    if bounds.center().x < parent.center().x {
        Side::Left
    } else {
        Side::Right
    }
}

/// The point a menu opened by a key is put at: the bottom start corner of `trigger`, a pixel
/// inside it.
pub(crate) fn key_position(trigger: Bounds<Pixels>) -> Point<Pixels> {
    point(
        trigger.left(),
        (trigger.bottom() - px(1.)).max(trigger.top()),
    )
}
