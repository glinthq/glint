//! `menubar`: the menus of an application side by side, each under its name.
//!
//! ```ignore
//! Menubar::new("menus")
//!     .menu(MenubarMenu::new("File", |menu, window, cx| {
//!         menu.item(PopupMenuItem::new("New Tab").shortcut("⌘T").on_click(new_tab))
//!             .separator()
//!             .submenu("Share", window, cx, |menu, _, _| menu.item(PopupMenuItem::new("Mail")))
//!     }))
//!     .menu(MenubarMenu::new("Edit", edit_menu))
//! ```
//!
//! Tab comes to the bar once. ← and → go along it, closed and open; ↓, ↵ and Space open a menu,
//! and while one is open the pointer opens the next by coming to its name. The menus are
//! [`PopupMenu`]s, which draw their rows as shadcn draws those of a bar.
//!
//! Ported from gpui-component 0.13.0 (`menu/app_menu_bar.rs`), Apache-2.0, Copyright Longbridge:
//! how the bar goes from one open menu to the next and gives the keyboard back. The look, the keys
//! of a closed bar and where the menus come from are not.

use std::rc::Rc;

use gpui_kit::accesskit::Role;
use gpui_kit::base::LayoutDirection;
use gpui_kit::base::actions::{
    SelectDown, SelectFirst, SelectLast, SelectLeft, SelectRight, SelectUp,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, Context, DismissEvent, Div, Edges, ElementId, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _,
    Pixels, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled as _,
    Subscription, Window, anchored, deferred, div, px,
};

pub use crate::menu::{
    MenuContent, MenuItem, MenuItemVariant, MenuLabel, MenuLook, MenuSeparator, MenuShortcut,
    PopupMenu, PopupMenuItem,
};

use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, rem};

const KEY_CONTEXT: &str = "Menubar";

/// `sideOffset = 8`: between a name and its menu.
const SIDE_OFFSET: Pixels = px(8.);
/// `alignOffset = -4`: the menu starts before its name, and its labels under the name's.
const ALIGN_OFFSET: Pixels = px(-4.);
/// What stays clear between a menu and the window's edges.
const WINDOW_MARGIN: Pixels = px(4.);

type Fill = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Binds the keys of a bar. A menu that is open has its own, and hands ← and → on.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", SelectLeft, context),
        KeyBinding::new("right", SelectRight, context),
        KeyBinding::new("down", SelectDown, context),
        KeyBinding::new("up", SelectUp, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
    ]);
}

/// One menu of a bar and its name.
///
/// shadcn: `MenubarMenu`.
pub struct MenubarMenu {
    name: SharedString,
    fill: Fill,
    disabled: bool,
}

impl MenubarMenu {
    /// The menu `name`, made by `fill` as it opens.
    pub fn new(
        name: impl Into<SharedString>,
        fill: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            fill: Rc::new(fill),
            disabled: false,
        }
    }

    /// It cannot be opened now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// The menus of an application, side by side.
///
/// shadcn: `Menubar`.
#[derive(IntoElement)]
pub struct Menubar {
    base: Div,
    id: ElementId,
    menus: Vec<MenubarMenu>,
}
part!(Menubar, styled);

impl Menubar {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            menus: Vec::new(),
        }
    }

    /// Adds a menu.
    pub fn menu(mut self, menu: MenubarMenu) -> Self {
        self.menus.push(menu);
        self
    }
}

/// How a menu was asked for: a key puts the selection on a row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Pointer,
    KeyToFirst,
    KeyToLast,
}

/// The open menu of a bar.
struct Opened {
    ix: usize,
    by: By,
    /// Made as it is drawn for the first time.
    menu: Option<(Entity<PopupMenu>, Subscription)>,
}

/// A bar from one frame to the next.
struct Bar {
    /// The names, which Tab and the arrows come to.
    names: Vec<FocusHandle>,
    /// Which menus can be opened.
    can: Vec<bool>,
    /// The name that Tab comes to.
    current: usize,
    opened: Option<Opened>,
    /// What had the keyboard before a menu opened.
    before: Option<FocusHandle>,
}

impl Bar {
    fn open(&mut self, ix: usize, by: By, window: &mut Window, cx: &mut Context<Self>) {
        if self.can.get(ix) != Some(&true) {
            return;
        }
        if self.opened.is_none() {
            self.before = window.focused(cx);
        }
        // The keyboard that came from a name goes back to the name of the last menu.
        if let Some(before) = &mut self.before
            && self.names.contains(before)
            && let Some(name) = self.names.get(ix)
        {
            *before = name.clone();
        }
        self.current = ix;
        self.opened = Some(Opened { ix, by, menu: None });
        cx.notify();
    }

    /// The menu has closed by itself, and given the keyboard back.
    fn closed(&mut self, cx: &mut Context<Self>) {
        self.opened = None;
        self.before = None;
        cx.notify();
    }

    /// A press on the name `ix`.
    fn pressed(&mut self, ix: usize, by: By, window: &mut Window, cx: &mut Context<Self>) {
        if self.opened.as_ref().is_some_and(|opened| opened.ix == ix) {
            if let Some(before) = self.before.take() {
                before.focus(window, cx);
            }
            self.closed(cx);
        } else {
            self.open(ix, by, window, cx);
        }
    }

    /// The pointer came to the name `ix`: an open bar shows its menu.
    fn hovered(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.opened.as_ref().is_some_and(|opened| opened.ix != ix) {
            self.open(ix, By::Pointer, window, cx);
        }
    }

    /// The next name that can be opened, round the ends.
    fn beside(&self, ix: usize, forward: bool) -> Option<usize> {
        let count = self.can.len();
        (1..count)
            .map(|step| {
                if forward {
                    (ix + step) % count
                } else {
                    (ix + count - step) % count
                }
            })
            .find(|ix| self.can[*ix])
    }

    fn end(&self, last: bool) -> Option<usize> {
        if last {
            self.can.iter().rposition(|can| *can)
        } else {
            self.can.iter().position(|can| *can)
        }
    }

    /// Takes the keyboard to the name `ix`, or opens its menu when one is open.
    fn go(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = ix else {
            return;
        };
        if self.opened.is_some() {
            self.open(ix, By::KeyToFirst, window, cx);
            return;
        }
        self.current = ix;
        if let Some(name) = self.names.get(ix) {
            name.focus(window, cx);
        }
        cx.notify();
    }

    fn step(&mut self, to_the_right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let forward = to_the_right != LayoutDirection::global(cx).is_rtl();
        let from = self
            .opened
            .as_ref()
            .map_or(self.current, |opened| opened.ix);
        self.go(self.beside(from, forward), window, cx);
    }
}

impl RenderOnce for Menubar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bar = window.use_keyed_state((self.id.clone(), "bar"), cx, |_, _| Bar {
            names: Vec::new(),
            can: Vec::new(),
            current: 0,
            opened: None,
            before: None,
        });
        // What its owner drew it with, for the keys: nobody is told.
        #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
        bar.update(cx, |bar, cx| {
            bar.can = self.menus.iter().map(|menu| !menu.disabled).collect();
            bar.names
                .resize_with(self.menus.len(), || cx.focus_handle());
            if bar.can.get(bar.current) != Some(&true) {
                bar.current = bar.end(false).unwrap_or(0);
            }
            if bar
                .opened
                .as_ref()
                .is_some_and(|opened| bar.can.get(opened.ix) != Some(&true))
            {
                bar.opened = None;
            }
        });
        let names = self
            .menus
            .into_iter()
            .enumerate()
            .map(|(ix, menu)| name(&bar, ix, menu, window, cx))
            .collect::<Vec<_>>();
        let on = |step: fn(&mut Bar, &mut Window, &mut Context<Bar>)| {
            let bar = bar.clone();
            move |window: &mut Window, cx: &mut App| {
                bar.update(cx, |bar, cx| step(bar, window, cx));
            }
        };
        let left = on(|bar, window, cx| bar.step(false, window, cx));
        let right = on(|bar, window, cx| bar.step(true, window, cx));
        let first = on(|bar, window, cx| bar.go(bar.end(false), window, cx));
        let last = on(|bar, window, cx| bar.go(bar.end(true), window, cx));
        let down = on(|bar, window, cx| bar.open(bar.current, By::KeyToFirst, window, cx));
        let up = on(|bar, window, cx| bar.open(bar.current, By::KeyToLast, window, cx));
        // `flex h-8 items-center gap-0.5 rounded-lg border p-[3px]`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .h(rem(2.))
                .gap(rem(0.125))
                .p(px(3.))
                .rounded(tokens::rounded_lg(cx))
                .border_1()
                .border_color(colors(cx).border)
        })
        .id(self.id)
        .role(Role::MenuBar)
        .key_context(KEY_CONTEXT)
        .on_action(move |_: &SelectLeft, window, cx| left(window, cx))
        .on_action(move |_: &SelectRight, window, cx| right(window, cx))
        .on_action(move |_: &SelectFirst, window, cx| first(window, cx))
        .on_action(move |_: &SelectLast, window, cx| last(window, cx))
        .on_action(move |_: &SelectDown, window, cx| down(window, cx))
        .on_action(move |_: &SelectUp, window, cx| up(window, cx))
        .children(names)
    }
}

/// The name `ix` of a bar, with its menu while that is open.
fn name(
    bar: &Entity<Bar>,
    ix: usize,
    menu: MenubarMenu,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let state = bar.read(cx);
    let open = state.opened.as_ref().is_some_and(|opened| opened.ix == ix);
    let focus = state.names.get(ix).cloned();
    let current = state.current == ix;
    let opened = open.then(|| opened_menu(bar, &menu, window, cx)).flatten();
    let (presses, keys, hovers) = (bar.clone(), bar.clone(), bar.clone());
    let selector = menu.name.clone();
    let trigger = MenubarTrigger::new(ix)
        .open(open)
        .disabled(menu.disabled)
        .debug_selector(move || format!("menubar {selector}"))
        .when_some(focus.filter(|_| !menu.disabled), |trigger, focus| {
            trigger.track_focus(&focus.tab_index(0).tab_stop(current))
        })
        .when(!menu.disabled, |trigger| {
            trigger
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // The keyboard stays where it is, and the window is not dragged by the bar.
                    window.prevent_default();
                    cx.stop_propagation();
                    presses.update(cx, |bar, cx| bar.pressed(ix, By::Pointer, window, cx));
                })
                .on_click(move |event, window, cx| {
                    // ↵ and Space: the pointer has opened it as it went down.
                    if event.is_keyboard() {
                        keys.update(cx, |bar, cx| bar.pressed(ix, By::KeyToFirst, window, cx));
                    }
                })
                .on_hover(move |over, window, cx| {
                    if *over {
                        hovers.update(cx, |bar, cx| bar.hovered(ix, window, cx));
                    }
                })
        })
        .child(menu.name);
    let rtl = LayoutDirection::global(cx).is_rtl();
    div()
        .relative()
        .flex_none()
        .child(trigger)
        .children(opened.map(|menu| {
            // At the lower corner of the name, where the anchored layer finds its place.
            div()
                .absolute()
                .top_full()
                .mt(SIDE_OFFSET)
                .size_0()
                .map(|corner| {
                    if rtl {
                        corner.right(ALIGN_OFFSET)
                    } else {
                        corner.left(ALIGN_OFFSET)
                    }
                })
                .child(
                    deferred(
                        anchored()
                            .anchor(if rtl {
                                Anchor::TopRight
                            } else {
                                Anchor::TopLeft
                            })
                            .snap_to_window_with_margin(Edges::all(WINDOW_MARGIN))
                            .child(div().occlude().child(menu)),
                    )
                    .with_priority(gpui_kit::base::POPUP_PRIORITY),
                )
        }))
}

/// The open menu, made and given the keyboard as it is drawn first.
fn opened_menu(
    bar: &Entity<Bar>,
    of: &MenubarMenu,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<PopupMenu>> {
    let opened = bar.read(cx).opened.as_ref()?;
    if let Some((menu, _)) = &opened.menu {
        return Some(menu.clone());
    }
    let (by, before) = (opened.by, bar.read(cx).before.clone());
    let (name, fill) = (of.name.clone(), of.fill.clone());
    let menu = PopupMenu::build_in_bar(window, cx, |menu, window, cx| {
        fill(menu.accessibility_label(name), window, cx)
    });
    menu.update(cx, |menu, cx| {
        menu.set_returns_focus_to(before, cx);
        match by {
            By::Pointer => {}
            By::KeyToFirst => menu.select_end(false, cx),
            By::KeyToLast => menu.select_end(true, cx),
        }
    });
    menu.focus_handle(cx).focus(window, cx);
    // Weak: the bar holds the menu and the subscription.
    let closes = bar.downgrade();
    let subscription = cx.subscribe(&menu, move |_, _: &DismissEvent, cx| {
        closes.update(cx, Bar::closed).ok();
    });
    bar.update(cx, |bar, _| {
        if let Some(opened) = &mut bar.opened {
            opened.menu = Some((menu.clone(), subscription));
        }
    });
    Some(menu)
}

/// The name of a menu in a bar. [`Menubar`] draws its own with it.
///
/// shadcn: `MenubarTrigger`.
#[derive(IntoElement)]
pub struct MenubarTrigger {
    base: Stateful<Div>,
    open: bool,
    disabled: bool,
}
part!(MenubarTrigger);
impl StatefulInteractiveElement for MenubarTrigger {}

impl MenubarTrigger {
    /// Without words.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            open: false,
            disabled: false,
        }
    }

    /// Its menu is open (`aria-expanded`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Its menu cannot be opened now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for MenubarTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        let muted = colors(cx).muted;
        // `flex items-center rounded-sm px-1.5 py-[2px] text-sm font-medium hover:bg-muted
        // aria-expanded:bg-muted`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .rounded(tokens::rounded_sm(cx))
                .px(rem(0.375))
                .py(px(2.))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .cursor_default()
                .when(self.open, |base| base.bg(muted))
        })
        .role(Role::MenuItem)
        .aria_expanded(self.open)
        .when(!self.disabled, |trigger| {
            // The original shows nothing for the keyboard; the name it is on is lit here as one
            // under the pointer.
            trigger
                .hover(|trigger| trigger.bg(muted))
                .focus_visible(|trigger| trigger.bg(muted))
        })
    }
}
