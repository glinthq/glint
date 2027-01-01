//! Tools and style choices of an editable view. The extension owns the
//! selection, so a switch of tool by key and a click paint the same bar.

use glint_extensions::glint::manifest::ViewAction;
use glint_kit::Icon;
use glint_kit::popover::{Popover, PopoverContent, popover_surface};
use glint_kit::toggle::{ToggleSize, ToggleVariant};
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem};
use glint_l10n::{Locale, tr};
use glint_ui::{IconButton, IconMenuButton, IconName, Says as _};
use gpui_kit::{
    Anchor, AnyElement, App, Context, CursorStyle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, black,
    div, prelude::FluentBuilder as _, px, white,
};

use super::{ExtensionView, keys};

impl ExtensionView {
    fn show_style(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.editing {
            edit.canvas.style_open = open;
            cx.notify();
        }
    }

    pub(super) fn action_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let actions = self.view.actions.as_deref()?;
        let styles = actions.iter().any(|a| a.group.is_some());
        let tools = actions.iter().filter(|a| a.toolbar && a.group.is_none());
        if !styles && tools.clone().next().is_none() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let mut row = glint_ui::action_group()
            .debug_selector(|| "view-tools".into())
            .occlude()
            .cursor(CursorStyle::Arrow)
            .p_1();
        for action in tools {
            let Some(icon) = action.icon.as_deref().and_then(icon) else {
                continue;
            };
            let id = action.id.clone();
            row = row.child(
                IconButton::new(SharedString::from(id.clone()), icon)
                    .icon_selector(format!("view-tool-{id}"))
                    .accent(self.action_on(&id))
                    .disabled(!self.action_enabled(&id, cx))
                    .tooltip(tooltip(action, locale, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.end_typing(cx);
                        this.focus_handle.focus(window, cx);
                        this.run_view_action(&id, cx);
                    })),
            );
        }
        if styles {
            let open = self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.canvas.style_open);
            let choices = open.then(|| self.style_choices(actions, locale, cx));
            let palette = Popover::new("view-style")
                .anchor(Anchor::TopRight)
                .open(open)
                .on_open_change(cx.listener(|this, &open, _, cx| this.show_style(open, cx)))
                .trigger(
                    IconMenuButton::new("view-style-trigger", IconName::Palette)
                        .debug_selector(|| "view-style-trigger".into())
                        .tooltip(format!(
                            "{}  {}",
                            tr!(locale, "Drawing style"),
                            glint_ui::key_text("s", cx)
                        )),
                )
                .content(move |_, window, _| {
                    let viewport = window.viewport_size();
                    PopoverContent::new()
                        .mt_1p5()
                        .w(px(268.).min((viewport.width - px(24.)).max(px(80.))))
                        .child(
                            div()
                                .id("view-style-scroll")
                                .debug_selector(|| "view-style-choices".into())
                                .max_h((viewport.height - px(124.)).max(px(72.)))
                                .overflow_y_scroll()
                                .children(choices),
                        )
                });
            row = row
                .when(actions.iter().any(|a| a.toolbar), |row| {
                    row.child(
                        glint_ui::vertical_separator()
                            .h(px(16.))
                            .self_center()
                            .mx_1(),
                    )
                })
                .child(palette);
        }
        Some(
            div()
                .absolute()
                .top(glint_theme::theme(cx).space.md)
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(popover_surface(row, cx))
                .into_any_element(),
        )
    }

    fn style_choices(
        &self,
        actions: &[ViewAction],
        locale: Locale,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = glint_theme::theme(cx);
        let mut choices = div().flex().flex_col().gap(theme.space.sm);
        for (name, entries) in groups(
            actions
                .iter()
                .filter_map(|a| Some((a.group.as_deref()?, a))),
        ) {
            let ru = entries.iter().find_map(|a| a.group_ru.as_deref());
            let label = localized(name, ru, locale);
            let colors = entries.iter().all(|a| a.swatch.is_some());
            let pending = self.pending_style(|id| entries.iter().any(|a| a.id == id));
            let chosen =
                |id: &str| pending.map_or_else(|| self.action_on(id), |requested| requested == id);
            let toggles = ToggleGroup::new(SharedString::from(format!("style-{name}")))
                .size(ToggleSize::Sm)
                .w_full()
                .flex_wrap()
                .map(|group| {
                    if colors {
                        group.spacing(1.)
                    } else {
                        group.variant(ToggleVariant::Outline).spacing(0.)
                    }
                })
                .value(
                    entries
                        .iter()
                        .filter(|a| chosen(&a.id))
                        .map(|a| a.id.clone()),
                )
                .on_value_change(cx.listener(|this, ids: &[SharedString], _, cx| {
                    if let Some(id) = ids.first() {
                        this.run_view_action(id, cx);
                    }
                }))
                .children(entries.into_iter().map(|action| {
                    let title = localized(&action.title, action.ru.as_deref(), locale);
                    let on = chosen(&action.id);
                    let item = ToggleGroupItem::new(action.id.clone())
                        .accessibility_label(title.clone())
                        .disabled(!self.action_enabled(&action.id, cx));
                    let item = if on {
                        item.bg(theme.accent.soft).text_color(theme.accent.primary)
                    } else {
                        item
                    };
                    if let Some(color) = action.swatch.as_deref() {
                        item.flex_1()
                            .p_0p5()
                            .child(swatch(action, title, color, on, cx))
                    } else {
                        item.flex_1().px_1().child(title)
                    }
                }));
            choices = choices.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(theme.space.xxs)
                    .child(
                        div()
                            .text_size(theme.font.ui_size_sm)
                            .text_color(theme.text.muted)
                            .child(label),
                    )
                    .child(toggles),
            );
        }
        choices.into_any_element()
    }
}

fn swatch(action: &ViewAction, title: SharedString, value: &str, on: bool, cx: &App) -> AnyElement {
    let t = glint_theme::theme(cx);
    let chip = div()
        .id(SharedString::from(format!("swatch-{}", action.id)))
        .says(title)
        .w_full()
        .h(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(t.border.strong);
    let check = Icon::new(IconName::Check).size(px(14.));
    if let Ok(color) = Rgba::try_from(value) {
        // A drawing can supply both very dark and very light colors in
        // either theme. The tick must contrast with the paint itself.
        let ink = if 0.299 * color.r + 0.587 * color.g + 0.114 * color.b > 0.55 {
            black()
        } else {
            white()
        };
        chip.bg(color)
            .when(on, |chip| chip.child(check.color(ink)))
            .into_any_element()
    } else {
        chip.gap_1()
            .child(Icon::new(IconName::Ban).size(px(12.)).color(t.text.muted))
            .when(on, |chip| chip.child(check.color(t.accent.primary)))
            .into_any_element()
    }
}

fn localized(english: &str, russian: Option<&str>, locale: Locale) -> SharedString {
    match locale {
        Locale::Ru => russian.unwrap_or(english),
        Locale::En => english,
    }
    .to_owned()
    .into()
}

pub(super) fn claims_key(action: &ViewAction, key: &str) -> bool {
    action.toolbar && keys::defaults(action).any(|wanted| wanted == key)
}

fn tooltip(action: &ViewAction, locale: Locale, cx: &App) -> SharedString {
    let label = localized(&action.title, action.ru.as_deref(), locale);
    let keys = glint_base::config::key_text_for_command(&action.id, cx).unwrap_or_else(|| {
        let mac = glint_theme::platform(cx).is_mac();
        keys::defaults(action)
            .filter_map(|key| keys::local(key, mac))
            .map(|keys| glint_ui::key_text(&keys.to_gpui(), cx))
            .collect::<Vec<_>>()
            .join(", ")
    });
    if keys.is_empty() {
        label
    } else {
        format!("{label}  {keys}").into()
    }
}

fn icon(name: &str) -> Option<IconName> {
    Some(match name {
        "mouse-pointer-2" => IconName::MousePointer2,
        "square" => IconName::Square,
        "diamond" => IconName::Diamond,
        "circle" => IconName::Circle,
        "move-up-right" => IconName::MoveUpRight,
        "minus" => IconName::Minus,
        "pencil" => IconName::Pencil,
        "type" => IconName::Type,
        "eraser" => IconName::Eraser,
        "palette" => IconName::Palette,
        "hand" => IconName::Hand,
        "lock" => IconName::Lock,
        "frame" => IconName::Frame,
        "sticky-note" => IconName::StickyNote,
        "paint-bucket" => IconName::PaintBucket,
        "trash" => IconName::Trash,
        "copy" => IconName::Copy,
        "arrow-right" => IconName::ArrowRight,
        "rotate-cw" => IconName::RotateCw,
        "rotate-ccw" => IconName::RotateCcw,
        "file-text" => IconName::FileText,
        "square-pen" => IconName::SquarePen,
        "plus" => IconName::Plus,
        _ => return None,
    })
}

// The order of the manifest is the order of the controls, even when two
// actions in one group have other actions between them.
fn groups<'a, T>(choices: impl IntoIterator<Item = (&'a str, T)>) -> Vec<(&'a str, Vec<T>)> {
    let mut groups: Vec<(&str, Vec<T>)> = Vec::new();
    for (name, choice) in choices {
        if let Some((_, entries)) = groups.iter_mut().find(|(label, _)| *label == name) {
            entries.push(choice);
        } else {
            groups.push((name, vec![choice]));
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::{ViewAction, claims_key, groups};

    #[test]
    fn primary_and_alternate_tool_keys_take_precedence_over_zoom() {
        let mut action = ViewAction {
            id: "draw.select".into(),
            title: "Select".into(),
            icon: Some("mouse-pointer-2".into()),
            toolbar: true,
            key: Some("1".into()),
            alternate_keys: vec!["v".into(), "0".into()],
            group: None,
            group_ru: None,
            swatch: None,
            ru: None,
        };
        assert!(claims_key(&action, "1"));
        assert!(claims_key(&action, "0"));
        action.alternate_keys.clear();
        assert!(!claims_key(&action, "0"));
        action.toolbar = false;
        assert!(!claims_key(&action, "1"));
    }

    #[test]
    fn drawing_choices_keep_the_order_of_both_groups_and_actions() {
        let choices = [("Stroke", "Blue"), ("Fill", "None"), ("Stroke", "Red")];
        assert_eq!(
            groups(choices),
            [("Stroke", vec!["Blue", "Red"]), ("Fill", vec!["None"])]
        );
    }
}
