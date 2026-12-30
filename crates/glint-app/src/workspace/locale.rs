//! The workspace's side of the interface language: Configure Display Language opens its picker
//! here, and a pick is written into the user settings, which switch the interface at once
//! (`crate::locale`).

use glint_settings::settings::DisplayLanguage;
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement,
    Subscription, Window,
};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::locale_picker::{ConfigureLocale, LocalePicker};

/// The open Configure Display Language picker.
pub(super) struct LocalePickerState {
    picker: Entity<Picker<LocalePicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

impl Workspace {
    /// Opens Configure Display Language, or closes it when it is open.
    pub fn open_locale_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.locale_picker.is_some() {
            self.close_locale_picker(window, cx);
            return;
        }
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
        let current = config::settings(cx).workbench.locale;
        // What "auto" gives here: the system's languages with no setting.
        let system = crate::locale::auto_locale(cx);
        let delegate = LocalePicker::new(
            Some(Self::taking(Self::apply_locale_choice, cx)),
            current,
            system,
            glint_ui::locale(cx),
        );
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_locale_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.locale_picker = Some(LocalePickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes Configure Display Language, giving the focus back.
    pub fn close_locale_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.locale_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open Configure Display Language picker (tests).
    pub fn locale_picker(&self) -> Option<&Entity<Picker<LocalePicker>>> {
        self.popups.locale_picker.as_ref().map(|s| &s.picker)
    }

    /// Writes the picked language into the user settings; the interface follows
    /// at once.
    pub fn apply_locale_choice(
        &mut self,
        choice: DisplayLanguage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) =
            config::write_user_setting("locale", serde_json::json!(choice.setting()), cx)
        {
            self.notify(
                Notification::error(format!("Could not write the setting: {error:#}")),
                cx,
            );
        }
    }

    /// The interface language may have changed (a settings change): an open ⇧⌘P
    /// takes it at once, its rows, tabs and placeholder in the new language.
    pub(super) fn locale_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let Some(picker) = self.popup().cloned() else {
            return;
        };
        if picker.read(cx).delegate.locale() == locale {
            return;
        }
        let sources = self.popup_sources(cx);
        picker.update(cx, |picker, cx| {
            picker.delegate.replace_sources(sources);
            let query = picker.query(cx);
            picker.set_query(query, window, cx);
        });
    }

    pub(super) fn render_locale_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.locale_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_locale_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    pub(super) fn locale_listeners(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::InteractiveElement as _;
        root.on_action(
            cx.listener(|this, _: &ConfigureLocale, window, cx| {
                this.open_locale_picker(window, cx)
            }),
        )
    }
}
