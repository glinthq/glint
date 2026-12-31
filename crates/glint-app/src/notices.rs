//! What a window says, drawn alike in a project window and the Agents window (amendment of
//! 2026-12-09): the toasts at the top right (docs/design/fleet-ux-spec.md §5), which are the kit's,
//! the title bar's bell with its count, and the bell's list. One function draws each for both
//! windows, so the Agents window's notice is a project window's toast and the two cannot drift
//! apart.

use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};

use glint_kit::button::Button;
use glint_kit::popover::popover_surface;
use glint_kit::toast::{TOAST_WIDTH, ToastClosed, ToastOptions, ToastType, Toaster, toast_action};
use glint_l10n::tr;
use glint_ui::{IconButton, IconButtonSize, IconName, icon};

use crate::layout::GAP;
use glint_base::notifications::{
    DISMISS_COMMAND, Level, Notification, NotificationAction, Notifications,
};

/// A window that shows its notifications as toasts and in the bell's list.
pub(crate) trait ShowsNotifications: Sized + 'static {
    /// Its notifications.
    fn notification_list(&mut self) -> &mut Notifications;

    /// Its toasts on screen.
    fn toasts(&mut self) -> &mut Toasts;

    /// The button `action` of the notification `id` was clicked, in its toast or its row.
    fn notification_button(
        &mut self,
        id: u64,
        action: &NotificationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

/// A notification's level, as its icon.
pub(crate) fn level_icon(level: Level, cx: &App) -> impl IntoElement {
    let t = glint_theme::theme(cx);
    let (glyph, color) = match level {
        Level::Info => (IconName::Info, t.text.muted),
        Level::Success => (IconName::CircleCheck, t.accent.primary),
        Level::Warning => (IconName::TriangleAlert, t.status.warning),
        Level::Error => (IconName::CircleAlert, t.status.error),
    };
    icon(glyph, px(15.), color)
}

/// A popover under the title bar, `width` wide (the bell's list), with room for its rows' own
/// padding.
pub(crate) fn popover(width: f32, cx: &App) -> Div {
    let t = glint_theme::theme(cx);
    popover_surface(
        div()
            .absolute()
            .top(t.metrics.titlebar_height + px(2.))
            .w(px(width))
            .flex()
            .flex_col()
            .p(px(4.))
            .font_family(t.font.ui_family.clone())
            .occlude(),
        cx,
    )
}

/// The line between a popover's groups.
fn rule() -> glint_kit::separator::Separator {
    glint_ui::separator().mx(px(-4.)).my(px(4.))
}

/// The title bar's bell: a toggle while its list is open, with the number of unread
/// notifications (up to "9+") at its corner while there are any.
pub(crate) fn bell(
    id: &'static str,
    unread: usize,
    open: bool,
    tooltip: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = glint_theme::theme(cx);
    let button = IconButton::new(id, IconName::Bell)
        .size(IconButtonSize::TitleBar)
        .toggled(open)
        .tooltip(tooltip)
        .on_click(on_click);
    div()
        .debug_selector(move || id.into())
        .child(glint_ui::count_badge(unread, t.accent.fill, button))
        .into_any_element()
}

/// The buttons of a toast, by which one it is.
const TOAST_KEYS: [&str; 3] = ["toast-action", "toast-secondary", "toast-tertiary"];
/// The buttons of a row of the bell's list.
const ROW_KEYS: [&str; 3] = [
    "notification-action",
    "notification-secondary",
    "notification-tertiary",
];

/// The buttons that `n` has, each with its key of `keys`.
fn actions(n: &Notification, keys: [&'static str; 3]) -> Vec<(&'static str, NotificationAction)> {
    let actions = [
        n.action.as_ref(),
        n.secondary.as_ref(),
        n.tertiary.as_deref(),
    ];
    keys.into_iter()
        .zip(actions)
        .filter_map(|(key, action)| Some((key, action?.clone())))
        .collect()
}

/// A notification's button, as its toast and its row draw it; a click runs `action` and, with
/// `dismiss`, hides the toast.
fn button<T: ShowsNotifications>(
    id: u64,
    key: &'static str,
    action: &NotificationAction,
    dismiss: bool,
    view: &WeakEntity<T>,
) -> Button {
    let view = view.clone();
    let action = action.clone();
    toast_action((key, id))
        .debug_selector(move || key.into())
        .label(action.label.clone())
        .on_click(move |_, window, cx| {
            view.update(cx, |this, cx| {
                if dismiss {
                    this.notification_list().dismiss_toast(id);
                }
                // Dismiss removes the notification, from the bell's list too.
                if action.command.as_ref() == DISMISS_COMMAND {
                    this.notification_list().remove(id);
                } else {
                    this.notification_button(id, &action, window, cx);
                }
                cx.notify();
            })
            .ok();
        })
}

/// The toasts of a window, kept as its [`Notifications`] say. The record decides which toasts
/// there are; the kit draws them, moves them and counts their time.
///
/// They are drawn inside the window's own view, over its islands: menus and pickers open above
/// them, and with the keyboard in a toast Esc and the window's other keys work as anywhere else.
pub(crate) struct Toasts {
    toaster: Entity<Toaster>,
    /// What each toast on screen says.
    shown: Vec<(u64, Notification)>,
    _closed: Subscription,
}

/// Between the title bar and the first toast.
const TOAST_TOP: Pixels = px(8.);
/// Between a toast and the window's right edge.
const TOAST_RIGHT: Pixels = px(16.);

impl Toasts {
    /// A window's, with none on screen.
    pub(crate) fn new<T: ShowsNotifications>(cx: &mut Context<T>) -> Self {
        let toaster = cx.new(Toaster::new);
        let closed = cx.subscribe(&toaster, |this, _, event: &ToastClosed, cx| {
            this.toasts().shown.retain(|(id, _)| *id != event.0);
            this.notification_list().dismiss_toast(event.0);
            cx.notify();
        });
        Self {
            toaster,
            shown: Vec::new(),
            _closed: closed,
        }
    }

    /// The toasts, for the window's root to draw. They come from under the title bar, which hides
    /// what is above its lower edge. Nothing but a toast itself is covered.
    pub(crate) fn element(&self, cx: &App) -> impl IntoElement {
        let titlebar = glint_theme::theme(cx).metrics.titlebar_height;
        div()
            .absolute()
            .top(titlebar)
            .right_0()
            .bottom_0()
            // Wide enough for the shadows.
            .w(TOAST_WIDTH + TOAST_RIGHT * 3.)
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top(TOAST_TOP)
                    .right(TOAST_RIGHT)
                    .size_0()
                    .child(self.toaster.clone()),
            )
    }

    /// Whether the keyboard, lost now, was in a toast. For a focus-lost listener.
    pub(crate) fn had_the_keyboard(&self, window: &Window, cx: &App) -> bool {
        window.focus_lost_restore_target(cx).is_some_and(|target| {
            self.toaster
                .read(cx)
                .focus_handle()
                .contains(&target, window)
        })
    }

    /// Brings the toasts on screen to what `record` says: closes those it no longer has,
    /// changes in place the words of those it kept, and shows the new ones.
    pub(crate) fn sync<T: ShowsNotifications>(
        &mut self,
        record: &Notifications,
        cx: &mut Context<T>,
    ) {
        let wanted: Vec<(u64, &Notification)> = record
            .toasts()
            .iter()
            .rev()
            .filter_map(|toast| Some((toast.id, &record.get(toast.id)?.notification)))
            .collect();
        let view = cx.entity().downgrade();
        let close = tr!(glint_ui::locale(cx), "Close Toast");
        let shown = &mut self.shown;
        self.toaster.update(cx, |toaster, cx| {
            toaster.set_close_label(close.to_string());
            shown.retain(|(id, _)| {
                let kept = wanted.iter().any(|(wanted, _)| wanted == id);
                if !kept {
                    // One that nobody closed made room for a newer.
                    match record.get(*id) {
                        Some(entry) if !entry.closed => toaster.make_room(*id, cx),
                        _ => toaster.close(*id, cx),
                    }
                }
                kept
            });
            for (id, n) in wanted {
                match shown.iter_mut().find(|(shown, _)| *shown == id) {
                    Some((_, said)) if said == n => continue,
                    Some((_, said)) => *said = n.clone(),
                    None => shown.push((id, n.clone())),
                }
                toaster.show(id, toast(id, n, &view), cx);
            }
        });
    }
}

/// What the toast of the notification `id` says. With a button it stays until it is answered.
fn toast<T: ShowsNotifications>(id: u64, n: &Notification, view: &WeakEntity<T>) -> ToastOptions {
    let mut toast = ToastOptions::new(n.title.clone()).kind(match n.level {
        Level::Info => ToastType::Info,
        Level::Success => ToastType::Success,
        Level::Warning => ToastType::Warning,
        Level::Error => ToastType::Error,
    });
    if let Some(message) = &n.message {
        toast = toast.description(message.clone());
    }
    if n.action.is_some() {
        toast = toast.timeout(None);
    }
    if n.changes {
        toast = toast.changing();
    }
    for (key, action) in actions(n, TOAST_KEYS) {
        let view = view.clone();
        toast = toast.action(move |_, _| button(id, key, &action, true, &view));
    }
    toast
}

/// The bell's list under the title bar at the right: its heading and Clear all, then the
/// notifications, the newest first, each with its icon, title, message, age and those of its
/// buttons that it `offers`.
///
/// The same button in several notifications is only at the newest. Some commands act on what came
/// last ("Retry"), and at an older one they would do something else than its words say.
pub(crate) fn list<T: ShowsNotifications>(
    notifications: &Notifications,
    offers: impl Fn(&NotificationAction, &App) -> bool,
    cx: &mut Context<T>,
) -> Div {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    let view = cx.entity().downgrade();
    let entries = notifications.entries().to_vec();
    let now = glint_base::persistence::now_secs();
    let hover = t.surface.hover;
    let mut rows = div()
        .id("notification-list")
        .flex()
        .flex_col()
        .max_h(px(440.))
        .overflow_y_scroll();
    if entries.is_empty() {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .py(px(28.))
                .child(icon(IconName::Bell, px(18.), t.text.faint))
                .child(
                    div()
                        .text_color(t.text.muted)
                        .child(tr!(locale, "No notifications").to_string()),
                ),
        );
    }
    let mut offered: Vec<NotificationAction> = Vec::new();
    for entry in entries.iter().take(50) {
        let n = &entry.notification;
        let id = entry.id;
        let mut actions = actions(n, ROW_KEYS);
        actions.retain(|(_, action)| {
            // Dismiss is about its own row.
            action.command.as_ref() == DISMISS_COMMAND
                || (offers(action, cx) && !offered.iter().any(|newer| newer.does_as(action)))
        });
        offered.extend(actions.iter().map(|(_, action)| action.clone()));
        rows = rows.child(
            div()
                .id(("notification", id))
                .debug_selector(move || format!("notification-{id}"))
                .flex()
                .gap(px(10.))
                .px(px(8.))
                .py(px(8.))
                .rounded(t.radius.md)
                .hover(move |s| s.bg(hover))
                .child(level_icon(n.level, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_color(t.text.primary).child(n.title.clone()))
                        .when_some(n.message.clone(), |this, m| {
                            this.child(
                                div()
                                    .text_size(t.font.ui_size_sm)
                                    .text_color(t.text.muted)
                                    .child(m),
                            )
                        })
                        .when(!actions.is_empty(), |words| {
                            words.child(
                                div().flex().flex_wrap().gap(px(6.)).pt(px(4.)).children(
                                    actions
                                        .iter()
                                        .map(|(key, action)| button(id, key, action, false, &view)),
                                ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(glint_base::persistence::relative_time(
                            entry.created,
                            now,
                            locale,
                        )),
                ),
        );
    }
    popover(380., cx)
        .right(px(GAP))
        .child(
            div()
                .flex()
                .items_center()
                .px(px(8.))
                .h(px(34.))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text.primary)
                        .child(tr!(locale, "Notifications").to_string()),
                )
                .when(!entries.is_empty(), |this| {
                    this.child(
                        div().debug_selector(|| "notifications-clear".into()).child(
                            Button::new("notifications-clear")
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Clear all").to_string())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notification_list().clear();
                                    cx.notify();
                                })),
                        ),
                    )
                }),
        )
        .child(rule())
        .child(rows)
}
