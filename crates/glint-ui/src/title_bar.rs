//! The title bar (`metrics.titlebar_height`, 38px) drawn on the window canvas, with the
//! window's own buttons as each platform has them ([`WindowChrome`]).
//!
//! The window is created without a native title bar ([`TitleBar::window_options`]):
//!
//! - **macOS** still draws the traffic lights at `theme.metrics.traffic_light_{x,y}`
//!   and the bar leaves room for them. Dragging the empty bar moves the window,
//!   double-click zooms (system setting).
//! - **Windows** has no buttons left, so the bar draws minimize, maximize / restore
//!   and close at its right end. They and the bar are only *named* to the system
//!   (caption, minimize button, …), which then does everything itself: dragging, the
//!   double-click, the snap layouts over the maximize button.
//! - **Linux** asks for client-side decorations and draws the buttons the compositor
//!   supports; the bar moves the window, a double-click maximizes it and a right
//!   click opens the window menu. Where the window manager keeps its own title bar
//!   (X11 without a compositor) the bar draws no buttons and leaves the window alone.
//!
//! ```ignore
//! use glint_ui::{IconButton, IconName, PanelSide, TitleBar, WorkspaceTitle};
//! let options = TitleBar::window_options(glint_theme::theme(cx), glint_theme::platform(cx));
//! // in render:
//! TitleBar::new()
//!     .left(IconButton::panel_toggle("left", PanelSide::Left, true))
//!     .left(TitleBar::separator())
//!     .center(WorkspaceTitle::new("glint").branch("main").sync("↑2 ↓1"))
//!     .right(IconButton::new("search", IconName::Search).size(IconButtonSize::TitleBar))
//! ```

use std::rc::Rc;

use glint_theme::{Platform, Theme};
use gpui_kit::{
    AnyElement, App, ClickEvent, Decorations, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, TitlebarOptions, Window, WindowControlArea,
    WindowDecorations, WindowOptions, div, point, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::assets::IconName;
use crate::icon::icon;
use crate::style::sizes;

/// The buttons the bar draws in a client-decorated Linux window: the ones its
/// compositor can honor (a tiling one may support neither minimize nor maximize).
/// Close is always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinuxControls {
    /// Draw the minimize button.
    pub minimize: bool,
    /// Draw the maximize / restore button.
    pub maximize: bool,
    /// A right click on the bar opens the window menu.
    pub window_menu: bool,
}

impl LinuxControls {
    /// Every control (the usual desktop).
    pub const ALL: Self = Self {
        minimize: true,
        maximize: true,
        window_menu: true,
    };
}

/// The window's own chrome, as far as the title bar is concerned: what it leaves
/// room for and what it draws itself. A value, so the Windows and Linux bars can be
/// drawn on any machine ([`WindowChrome::resolve`] reads the real window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowChrome {
    /// macOS: the system draws the traffic lights; the bar leaves them room unless
    /// `traffic_lights` is off (a screenshot that draws its own).
    Mac {
        /// Leave room for the lights.
        traffic_lights: bool,
    },
    /// Windows: minimize, maximize / restore and close at the right end.
    Windows {
        /// The window is maximized (the middle button restores).
        maximized: bool,
        /// Full screen: no buttons (the system shows none either).
        fullscreen: bool,
    },
    /// Linux.
    Linux {
        /// The buttons to draw; `None` while the window manager decorates the window
        /// itself: its title bar has them.
        controls: Option<LinuxControls>,
        /// The window is maximized (the middle button restores).
        maximized: bool,
    },
}

impl WindowChrome {
    /// What `window` needs on the application's platform.
    pub fn resolve(window: &Window, cx: &App) -> Self {
        match glint_theme::platform(cx) {
            Platform::Mac => WindowChrome::Mac {
                traffic_lights: true,
            },
            Platform::Windows => WindowChrome::Windows {
                maximized: window.is_maximized(),
                fullscreen: window.is_fullscreen(),
            },
            Platform::Linux => {
                let client = matches!(window.window_decorations(), Decorations::Client { .. });
                let supported = window.window_controls();
                WindowChrome::Linux {
                    controls: client.then_some(LinuxControls {
                        minimize: supported.minimize,
                        maximize: supported.maximize,
                        window_menu: supported.window_menu,
                    }),
                    maximized: window.is_maximized(),
                }
            }
        }
    }

    /// A plain window of `platform`: not maximized, every button (screenshots,
    /// galleries).
    pub fn of(platform: Platform) -> Self {
        match platform {
            Platform::Mac => WindowChrome::Mac {
                traffic_lights: true,
            },
            Platform::Windows => WindowChrome::Windows {
                maximized: false,
                fullscreen: false,
            },
            Platform::Linux => WindowChrome::Linux {
                controls: Some(LinuxControls::ALL),
                maximized: false,
            },
        }
    }

    /// Whether the bar itself moves the window when dragged (macOS and
    /// client-decorated Linux; Windows moves a bar named as its caption, a
    /// server-decorated window has the window manager's title bar for that).
    fn bar_moves_window(self) -> bool {
        match self {
            WindowChrome::Mac { .. } => true,
            WindowChrome::Windows { .. } => false,
            WindowChrome::Linux { controls, .. } => controls.is_some(),
        }
    }
}

/// What one of the bar's window buttons (or gestures) asks for. The bar does not
/// act on the window itself: the application does, so that closing goes through
/// its question about unsaved changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowControl {
    /// Minimize the window.
    Minimize,
    /// Maximize it, or restore it when it is maximized.
    ToggleMaximize,
    /// Close it.
    Close,
    /// Open the window menu at this position (a right click on the bar).
    Menu(Point<Pixels>),
}

type ControlHandler = Rc<dyn Fn(WindowControl, &mut Window, &mut App)>;

/// Title-bar layout with left / center / right slots.
///
/// shadcn: kit `TitleBar`. Not used: kit draws each system's window buttons by
/// `cfg(target_os)`; Glint's are a `Platform` value (`WindowChrome`), so win-/linux- scenes
/// render on a Mac.
#[derive(IntoElement)]
pub struct TitleBar {
    left: SmallVec<[AnyElement; 6]>,
    center: SmallVec<[AnyElement; 2]>,
    right: SmallVec<[AnyElement; 6]>,
    /// `None`: what the window needs ([`WindowChrome::resolve`]).
    chrome: Option<WindowChrome>,
    /// macOS only: whether to leave room for the lights, when no chrome is given.
    traffic_lights: bool,
    on_control: Option<ControlHandler>,
}

impl Default for TitleBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TitleBar {
    /// An empty title bar for the window it is drawn in: room for the traffic lights
    /// on macOS, the window's buttons on Windows and Linux.
    pub fn new() -> Self {
        Self {
            left: SmallVec::new(),
            center: SmallVec::new(),
            right: SmallVec::new(),
            chrome: None,
            traffic_lights: true,
            on_control: None,
        }
    }

    /// Draws this chrome instead of what the window needs (screenshots of another
    /// platform's bar).
    pub fn chrome(mut self, chrome: WindowChrome) -> Self {
        self.chrome = Some(chrome);
        self
    }

    /// What to do when a window button of the bar is used (Linux; Windows acts on
    /// its named buttons itself). Without it the buttons act on the window
    /// directly, and close removes it without asking.
    pub fn on_window_control(
        mut self,
        handler: impl Fn(WindowControl, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_control = Some(Rc::new(handler));
        self
    }

    /// Appends to the left slot (after the traffic lights).
    pub fn left(mut self, child: impl IntoElement) -> Self {
        self.left.push(child.into_any_element());
        self
    }

    /// Appends to the center slot (centered in the window).
    pub fn center(mut self, child: impl IntoElement) -> Self {
        self.center.push(child.into_any_element());
        self
    }

    /// Appends to the right slot.
    pub fn right(mut self, child: impl IntoElement) -> Self {
        self.right.push(child.into_any_element());
        self
    }

    /// macOS: whether to leave room for the traffic lights (default: yes). Other
    /// platforms have none.
    pub fn traffic_light_space(mut self, reserve: bool) -> Self {
        self.traffic_lights = reserve;
        self
    }

    /// A 1×16 vertical divider between groups of title-bar buttons.
    pub fn separator() -> impl IntoElement {
        title_separator()
    }

    /// Left padding before the first left-slot item: the traffic lights plus
    /// their trailing gap when reserved, otherwise the plain edge inset.
    ///
    /// `span` is how wide the native lights are, in window points, and `zoom`
    /// the window's zoom. The bar is laid out zoomed, the lights are not: they
    /// keep their size, at `traffic_light_x` × `zoom` (see the app's zoom), so
    /// their width is divided by the zoom to be in the bar's pixels. Without
    /// that, a zoom under 100% would draw the first control under the lights.
    pub fn leading_inset(theme: &Theme, traffic_lights: bool, span: Pixels, zoom: f32) -> Pixels {
        if traffic_lights {
            theme.metrics.traffic_light_x + span / zoom.max(0.1) + sizes::TRAFFIC_LIGHT_TRAILING
        } else {
            theme.metrics.traffic_light_x
        }
    }

    /// Native title-bar options: transparent, traffic lights at the theme's
    /// position (vertically centered in the title bar).
    pub fn titlebar_options(theme: &Theme) -> TitlebarOptions {
        TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(point(
                theme.metrics.traffic_light_x,
                theme.metrics.traffic_light_y,
            )),
        }
    }

    /// Window options for a window that draws this title bar on `platform`.
    ///
    /// macOS: the app owns the title-bar drag (the bar calls `start_window_move`
    /// itself), which avoids AppKit's double-click disambiguation delay on clicks in
    /// the bar. Windows: no native caption; the title is what the taskbar shows.
    /// Linux: client-side decorations, so the compositor draws no title bar above
    /// this one (it may refuse; [`WindowChrome::resolve`] sees what it granted).
    pub fn window_options(theme: &Theme, platform: Platform) -> WindowOptions {
        match platform {
            Platform::Mac => WindowOptions {
                titlebar: Some(Self::titlebar_options(theme)),
                app_owns_titlebar_drag: true,
                ..Default::default()
            },
            Platform::Windows | Platform::Linux => WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Glint".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_decorations: platform.is_linux().then_some(WindowDecorations::Client),
                ..Default::default()
            },
        }
    }
}

/// The line between the bar's groups.
fn title_separator() -> glint_kit::separator::Separator {
    crate::vertical_separator()
        .h(px(16.))
        .self_center()
        .mx(px(6.))
}

/// The native traffic lights as the app measured them in its windows (macOS
/// draws them; their size changed with macOS 26). Without it the bar reserves
/// [`sizes::TRAFFIC_LIGHT_SPAN`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficLights {
    /// From the left edge of the first light to the right edge of the last,
    /// in window points.
    pub span: Pixels,
}

impl gpui_kit::Global for TrafficLights {}

/// Whether the left button went down on the bar itself (not on a control).
struct DragState {
    armed: bool,
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("glint-title-bar-drag", cx, |_, _| DragState {
            armed: false,
        });
        let t = glint_theme::theme(cx);
        let chrome = match self.chrome {
            Some(chrome) => chrome,
            None => match WindowChrome::resolve(window, cx) {
                WindowChrome::Mac { .. } => WindowChrome::Mac {
                    traffic_lights: self.traffic_lights,
                },
                other => other,
            },
        };
        let span = cx
            .try_global::<TrafficLights>()
            .map_or(sizes::TRAFFIC_LIGHT_SPAN, |lights| lights.span);
        let inset = match chrome {
            WindowChrome::Mac { traffic_lights } => {
                Self::leading_inset(t, traffic_lights, span, window.zoom())
            }
            WindowChrome::Windows { .. } | WindowChrome::Linux { .. } => sizes::TITLE_BAR_INSET,
        };
        // The right end: the edge inset, or the window buttons (Windows' reach the
        // corner).
        let trailing = match chrome {
            WindowChrome::Windows {
                fullscreen: false, ..
            } => px(0.),
            WindowChrome::Linux {
                controls: Some(_), ..
            } => px(6.),
            _ => px(10.),
        };
        let height = t.metrics.titlebar_height;
        let windows = matches!(chrome, WindowChrome::Windows { .. });
        let moves_window = chrome.bar_moves_window();
        let linux_controls = match chrome {
            WindowChrome::Linux { controls, .. } => controls,
            _ => None,
        };
        let on_control = self.on_control.clone();
        // On Windows the bar is the window's caption for the system, which then
        // sees every press on it. A child that should be clicked has to stand in
        // front of the caption, so the slots' children block what is behind them.
        let slot = move |child: AnyElement| -> AnyElement {
            if windows {
                div().flex_none().occlude().child(child).into_any_element()
            } else {
                child
            }
        };

        div()
            .id("glint-title-bar")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(height)
            .w_full()
            .pl(inset)
            .pr(trailing)
            .gap(px(4.))
            .bg(t.surface.canvas)
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.primary)
            .when(windows, |bar| {
                bar.window_control_area(WindowControlArea::Drag)
            })
            .when(moves_window, |bar| {
                bar.on_mouse_down(MouseButton::Left, {
                    let state = state.clone();
                    move |_, window, cx| {
                        let armed = !window.default_prevented();
                        state.update(cx, |s, _| s.armed = armed);
                    }
                })
                .on_mouse_up(MouseButton::Left, {
                    let state = state.clone();
                    move |_, _, cx| state.update(cx, |s, _| s.armed = false)
                })
                .on_mouse_move({
                    let state = state.clone();
                    move |event: &MouseMoveEvent, window, cx| {
                        let armed = state.read(cx).armed;
                        if event.pressed_button != Some(MouseButton::Left) {
                            if armed {
                                state.update(cx, |s, _| s.armed = false);
                            }
                            return;
                        }
                        if armed {
                            state.update(cx, |s, _| s.armed = false);
                            window.start_window_move();
                        }
                    }
                })
                .on_click({
                    let on_control = on_control.clone();
                    move |event: &ClickEvent, window, cx| {
                        if event.click_count() != 2 {
                            return;
                        }
                        match chrome {
                            // The system setting decides: zoom, minimize or nothing.
                            WindowChrome::Mac { .. } => window.titlebar_double_click(),
                            _ => control(&on_control, WindowControl::ToggleMaximize, window, cx),
                        }
                    }
                })
            })
            .when(linux_controls.is_some_and(|c| c.window_menu), |bar| {
                let on_control = on_control.clone();
                bar.on_mouse_down(
                    MouseButton::Right,
                    move |event: &MouseDownEvent, window, cx| {
                        if !window.default_prevented() {
                            control(&on_control, WindowControl::Menu(event.position), window, cx);
                        }
                    },
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .children(self.left.into_iter().map(slot)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(self.center.into_iter().map(slot)),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .children(self.right.into_iter().map(slot)),
            )
            .children(window_buttons(chrome, on_control, t))
    }
}

/// Acts on a window control: through the application's handler, else on the window
/// itself.
fn control(
    handler: &Option<ControlHandler>,
    what: WindowControl,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(handler) = handler {
        handler(what, window, cx);
        return;
    }
    match what {
        WindowControl::Minimize => window.minimize_window(),
        WindowControl::ToggleMaximize => window.zoom_window(),
        WindowControl::Close => window.remove_window(),
        WindowControl::Menu(position) => window.show_window_menu(position),
    }
}

/// The window's buttons at the right end of the bar, where the bar draws them.
fn window_buttons(
    chrome: WindowChrome,
    on_control: Option<ControlHandler>,
    t: &Theme,
) -> Option<AnyElement> {
    match chrome {
        WindowChrome::Mac { .. } => None,
        WindowChrome::Windows {
            fullscreen: true, ..
        } => None,
        WindowChrome::Windows { maximized, .. } => {
            // Windows' own caption buttons: 46 px wide, the bar's height, square,
            // flush with the corner. They only say what they are; the system minimizes,
            // maximizes (and shows the snap layouts) and closes.
            let button = |id: &'static str, glyph: IconName, area: WindowControlArea| {
                let close = area == WindowControlArea::Close;
                let (hover_bg, hover_fg) = if close {
                    (t.status.error, crate::style::on_status(t))
                } else {
                    (t.surface.hover, t.text.primary)
                };
                let active_bg = if close {
                    t.status.error.opacity(0.85)
                } else {
                    t.surface.active
                };
                div()
                    .id(id)
                    .group(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(sizes::WINDOW_BUTTON_WIDTH)
                    .h_full()
                    .occlude()
                    .window_control_area(area)
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(active_bg))
                    .child(
                        icon(glyph, px(16.), t.text.muted)
                            .group_hover(id, move |s| s.text_color(hover_fg)),
                    )
            };
            let middle = if maximized {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            };
            Some(
                div()
                    .id("window-buttons")
                    .flex()
                    .flex_none()
                    .h_full()
                    .ml(px(6.))
                    .child(button(
                        "window-minimize",
                        IconName::WindowMinimize,
                        WindowControlArea::Min,
                    ))
                    .child(button("window-maximize", middle, WindowControlArea::Max))
                    .child(button(
                        "window-close",
                        IconName::WindowClose,
                        WindowControlArea::Close,
                    ))
                    .into_any_element(),
            )
        }
        WindowChrome::Linux { controls: None, .. } => None,
        WindowChrome::Linux {
            controls: Some(controls),
            maximized,
        } => {
            // The look of the bar's other buttons; each one asks the application.
            let button = |id: &'static str, glyph: IconName, what: WindowControl| {
                let on_control = on_control.clone();
                let close = what == WindowControl::Close;
                let hover_bg = if close {
                    t.status.error
                } else {
                    t.surface.hover
                };
                let hover_fg = if close {
                    crate::style::on_status(t)
                } else {
                    t.text.primary
                };
                div()
                    .id(id)
                    .group(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(sizes::ICON_BUTTON)
                    .rounded(t.radius.md)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    // The bar must not take the press for the start of a drag.
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        control(&on_control, what, window, cx);
                    })
                    .child(
                        icon(glyph, px(14.), t.text.muted)
                            .group_hover(id, move |s| s.text_color(hover_fg)),
                    )
            };
            let middle = if maximized {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            };
            Some(
                div()
                    .id("window-buttons")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .ml(px(6.))
                    .when(controls.minimize, |row| {
                        row.child(button(
                            "window-minimize",
                            IconName::WindowMinimize,
                            WindowControl::Minimize,
                        ))
                    })
                    .when(controls.maximize, |row| {
                        row.child(button(
                            "window-maximize",
                            middle,
                            WindowControl::ToggleMaximize,
                        ))
                    })
                    .child(button(
                        "window-close",
                        IconName::WindowClose,
                        WindowControl::Close,
                    ))
                    .into_any_element(),
            )
        }
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The centered "workspace ▾ · branch ↑↓" title (FleetMain / DESIGN.md):
/// semibold name with a chevron, branch with a git-branch icon in muted text,
/// optional ahead/behind counts in muted text.
///
/// shadcn: none: the title bar's project and branch.
#[derive(IntoElement)]
pub struct WorkspaceTitle {
    name: SharedString,
    branch: Option<SharedString>,
    sync: Option<SharedString>,
    on_branch_click: Option<ClickHandler>,
}

impl WorkspaceTitle {
    /// A title with the workspace name.
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            branch: None,
            sync: None,
            on_branch_click: None,
        }
    }

    /// The current branch.
    pub fn branch(mut self, branch: impl Into<SharedString>) -> Self {
        self.branch = Some(branch.into());
        self
    }

    /// Ahead/behind counts after the branch (`"↑2 ↓1"`); empty text hides them.
    pub fn sync(mut self, text: impl Into<SharedString>) -> Self {
        self.sync = Some(text.into());
        self
    }

    /// Click on the branch (opens the branch popup).
    pub fn on_branch_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_branch_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for WorkspaceTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let muted = t.text.muted;
        let hover = t.surface.hover;
        let faint = t.text.faint;
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(t.text.primary)
                    .child(self.name)
                    .child(icon(IconName::ChevronDown, px(12.), faint)),
            )
            .when_some(self.branch, |this, branch| {
                let mut label = div()
                    .id("workspace-branch")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(4.))
                    .rounded(t.radius.sm)
                    .text_color(muted)
                    .child(icon(IconName::GitBranch, sizes::ICON_SM, muted))
                    .child(branch);
                if let Some(handler) = self.on_branch_click {
                    label = label
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            handler(event, window, cx)
                        });
                }
                this.child(label)
            })
            .when_some(self.sync.filter(|s| !s.is_empty()), |this, sync| {
                this.child(
                    div()
                        .text_size(t.font.ui_size)
                        .text_color(muted)
                        .child(sync),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_platforms_window_has_its_own_frame() {
        let theme = Theme::dark();
        let lights = point(theme.metrics.traffic_light_x, theme.metrics.traffic_light_y);
        // Where the system's own buttons stand, what the taskbar calls the window and what the
        // compositor is asked for: on Linux the window draws its own frame.
        for (platform, lights, title, decorations) in [
            (Platform::Mac, Some(lights), None, None),
            (Platform::Windows, None, Some("Glint"), None),
            (
                Platform::Linux,
                None,
                Some("Glint"),
                Some(WindowDecorations::Client),
            ),
        ] {
            let options = TitleBar::window_options(&theme, platform);
            assert_eq!(options.window_decorations, decorations, "{platform}");
            // On macOS a click in the bar would wait for a second one.
            assert_eq!(
                options.app_owns_titlebar_drag,
                platform.is_mac(),
                "{platform}"
            );
            let bar = options.titlebar.expect("titlebar options");
            assert!(bar.appears_transparent, "{platform}");
            assert_eq!(bar.traffic_light_position, lights, "{platform}");
            assert_eq!(bar.title.as_deref(), title, "{platform}");
        }
        // A press on the bar moves the window, and Glint draws the window's buttons.
        let fullscreen = WindowChrome::Windows {
            maximized: false,
            fullscreen: true,
        };
        let window_managers = WindowChrome::Linux {
            controls: None,
            maximized: false,
        };
        for (what, chrome, moves, draws) in [
            (
                "macOS has its lights",
                WindowChrome::of(Platform::Mac),
                true,
                false,
            ),
            // It moves the window by the part it was told is the caption.
            ("Windows", WindowChrome::of(Platform::Windows), false, true),
            ("Windows, the whole screen", fullscreen, false, false),
            ("Linux", WindowChrome::of(Platform::Linux), true, true),
            (
                "a title bar of the window manager's",
                window_managers,
                false,
                false,
            ),
        ] {
            assert_eq!(chrome.bar_moves_window(), moves, "{what}");
            let buttons = window_buttons(chrome, None, &theme);
            assert_eq!(buttons.is_some(), draws, "{what}");
        }
    }

    #[test]
    fn leading_inset_clears_the_traffic_lights() {
        let theme = Theme::dark();
        let x = theme.metrics.traffic_light_x;
        // macOS 26+: 3 × 14pt lights 9pt apart, then an 18px margin.
        let span = sizes::TRAFFIC_LIGHT_SPAN;
        assert_eq!(TitleBar::leading_inset(&theme, true, span, 1.), x + px(78.));
        assert_eq!(TitleBar::leading_inset(&theme, false, span, 1.), x);
        // Zoomed, the lights keep their size: at 80% they take 75px of the bar,
        // so the margin still starts past them.
        let zoomed = TitleBar::leading_inset(&theme, true, span, 0.8);
        assert_eq!(zoomed, x + px(75.) + px(18.));
        assert!(
            (x + px(75.)) * 0.8 >= x * 0.8 + span,
            "the margin starts where the lights end, in window points"
        );
    }
}
