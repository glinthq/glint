//! "Let agents use this PC": the page of a computer that runs the tasks of another Glint. One
//! switch does it: Glint listens, keeps running after its window is closed, and shows the code to
//! type on the other computer. Nothing else has to be pressed.
//!
//! The card draws what the workspace says ([`Hosting`]) and hands a press back ([`HostAct`]).

use std::rc::Rc;

use glint_kit::button::Button;
use glint_kit::switch::Switch;
use glint_l10n::tr;
use glint_ui::{DialogCard, IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};

/// Width of the card.
const WIDTH: f32 = 560.;

/// A Glint that is paired with this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedRow {
    /// Its key.
    pub key: String,
    /// Its name ("Anna's MacBook Pro").
    pub name: String,
    /// When it last connected, and how many agents it runs here.
    pub detail: String,
}

/// What the card shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hosting {
    /// The computer that pairs with this one is called a Mac: this is a Windows PC.
    pub for_a_mac: bool,
    /// The switch.
    pub on: bool,
    /// "Keep running after Glint is closed".
    pub background: bool,
    /// "Only when nobody is using this PC".
    pub idle: bool,
    /// The folder for projects.
    pub folder: String,
    /// The code shown now, and its seconds left.
    pub code: Option<(String, u64)>,
    /// What is wrong, or what became of the code.
    pub status: Option<String>,
    /// The Glints paired with it.
    pub paired: Vec<PairedRow>,
}

/// What the card asks the workspace to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostAct {
    /// Whether another Glint may run agents here.
    Host(bool),
    /// Whether Glint keeps running after its window is closed.
    Background(bool),
    /// Whether new tasks wait until nobody uses this computer.
    Idle(bool),
    /// Choose the folder for projects.
    ChooseFolder,
    /// Show a new code.
    NewCode,
    /// Disconnect the Glint with this key.
    Disconnect(String),
    /// Close the page.
    Close,
}

/// Does what the card was asked for.
pub type HostCardHost = Rc<dyn Fn(HostAct, &mut Window, &mut App)>;

/// The card. See the [module docs](self).
pub struct HostCard {
    hosting: Hosting,
    host: HostCardHost,
    focus: FocusHandle,
}

impl Focusable for HostCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HostCard {
    /// The card, showing `hosting`, its acts handed to `host`.
    pub fn new(
        hosting: Hosting,
        host: HostCardHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this, window, cx| {
            this.act(HostAct::Close, window, cx);
            true
        });
        Self {
            hosting,
            host,
            focus: cx.focus_handle(),
        }
    }

    /// Shows `hosting` instead.
    pub fn set(&mut self, hosting: Hosting, cx: &mut Context<Self>) {
        if self.hosting != hosting {
            self.hosting = hosting;
            cx.notify();
        }
    }

    /// What it shows.
    pub fn hosting(&self) -> &Hosting {
        &self.hosting
    }

    fn act(&self, act: HostAct, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        window.defer(cx, move |window, cx| host(act, window, cx));
    }

    /// A row: its icon, its words with a muted line under them, and what is at its end.
    fn row(
        glyph: IconName,
        name: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        end: impl IntoElement,
        t: &glint_theme::Theme,
    ) -> AnyElement {
        let detail = detail.into();
        div()
            .flex()
            .items_center()
            .min_h(px(40.))
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .child(icon(glyph, px(16.), t.text.secondary)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_color(t.text.primary).child(name.into()))
                    .when(!detail.is_empty(), |words| {
                        words.child(
                            div()
                                .truncate()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(detail),
                        )
                    }),
            )
            .child(div().flex_none().child(end))
            .into_any_element()
    }

    /// A switch that does `act` with its new value.
    fn switch(
        id: &'static str,
        name: &'static str,
        on: bool,
        act: fn(bool) -> HostAct,
        cx: &mut Context<Self>,
    ) -> Switch {
        Switch::new(id)
            .checked(on)
            .accessibility_label(name)
            .on_change(cx.listener(move |this, on: &bool, window, cx| {
                this.act(act(*on), window, cx);
            }))
    }

    /// The code in large digits, where it goes and for how long; without one, the button that
    /// shows it.
    fn render_code(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let for_a_mac = self.hosting.for_a_mac;
        let place = div()
            .debug_selector(|| "host-code".into())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .py(px(24.))
            .rounded(t.radius.lg)
            .bg(t.surface.canvas);
        let Some((code, left)) = &self.hosting.code else {
            return place
                .child(div().text_color(t.text.secondary).child(match for_a_mac {
                    true => tr!(locale, "To pair a Mac, show a code and type it there"),
                    false => tr!(locale, "To pair a computer, show a code and type it there"),
                }))
                .child(
                    Button::new("host-show-code")
                        .outline()
                        .small()
                        .label(tr!(locale, "Show Code"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.act(HostAct::NewCode, window, cx)
                        })),
                )
                .into_any_element();
        };
        let spaced = match code.split_at_checked(3) {
            Some((first, second)) => format!("{first} {second}"),
            None => code.clone(),
        };
        place
            .child(
                div()
                    .text_size(px(48.))
                    .line_height(px(56.))
                    .font_family(t.font.code_family.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text.primary)
                    .child(spaced),
            )
            .child(div().text_color(t.text.primary).child(match for_a_mac {
                true => tr!(locale, "Type this code in Glint on your Mac"),
                false => tr!(locale, "Type this code in Glint on your other computer"),
            }))
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(tr!(
                        locale,
                        "Works for {time} more, once",
                        time = format!("{}:{:02}", left / 60, left % 60)
                    )),
            )
            .into_any_element()
    }

    /// The Glints paired with this computer, each with Disconnect.
    fn render_paired(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        if self.hosting.paired.is_empty() {
            return Vec::new();
        }
        let heading = div()
            .pt(px(4.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(tr!(locale, "Paired machines"))
            .into_any_element();
        let rows = self.hosting.paired.iter().enumerate().map(|(ix, paired)| {
            let key = paired.key.clone();
            let disconnect = Button::new(("host-disconnect", ix))
                .outline()
                .small()
                .label(tr!(locale, "Disconnect"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.act(HostAct::Disconnect(key.clone()), window, cx)
                }));
            Self::row(
                IconName::Laptop,
                paired.name.clone(),
                paired.detail.clone(),
                disconnect,
                &t,
            )
        });
        std::iter::once(heading).chain(rows).collect()
    }
}

impl Render for HostCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let on = self.hosting.on;
        let title = tr!(locale, "Let agents use this PC");
        let background = tr!(locale, "Keep running after Glint is closed");
        let idle = tr!(locale, "Only when nobody is using this PC");
        let folder = Button::new("host-folder")
            .outline()
            .small()
            .label(tr!(locale, "Change…"))
            .on_click(
                cx.listener(|this, _, window, cx| this.act(HostAct::ChooseFolder, window, cx)),
            );
        DialogCard::new("host-page", px(WIDTH))
            .keyboard(&self.focus)
            .track_focus(&self.focus)
            .on_close(cx.listener(|this, _, window, cx| this.act(HostAct::Close, window, cx)))
            .title(title)
            .title_icon(IconName::Server)
            .title_end(Self::switch("host-switch", title, on, HostAct::Host, cx))
            .description(match self.hosting.for_a_mac {
                true => tr!(locale, "Your Mac runs its tasks here"),
                false => tr!(locale, "Your other computer runs its tasks here"),
            })
            .children(on.then(|| self.render_code(cx)))
            .children(self.hosting.status.clone().map(|status| {
                div()
                    .debug_selector(|| "host-status".into())
                    .whitespace_normal()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.status.warning)
                    .child(status)
            }))
            .child(Self::row(
                IconName::FolderOpen,
                tr!(locale, "Folder for projects"),
                self.hosting.folder.clone(),
                folder,
                &t,
            ))
            .child(Self::row(
                IconName::Clock,
                background,
                tr!(locale, "Starts when you sign in, with no window"),
                Self::switch(
                    "host-background",
                    background,
                    self.hosting.background,
                    HostAct::Background,
                    cx,
                ),
                &t,
            ))
            .child(Self::row(
                IconName::User,
                idle,
                tr!(
                    locale,
                    "New tasks start after 10 minutes without keyboard or mouse"
                ),
                Self::switch("host-idle", idle, self.hosting.idle, HostAct::Idle, cx),
                &t,
            ))
            .children(self.render_paired(cx))
    }
}
