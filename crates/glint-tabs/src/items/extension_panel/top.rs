//! What stands above the rows of an extension's panel: its header with the shortcuts, and its
//! filters.

use super::question::Press;
use super::{PanelItem, has_key, pressed};
use glint_base::config::key_for_command;
use glint_extensions::glint::panel::{Action, Filter, View};
use glint_kit::popover::{Popover, PopoverContent, PopoverTitle};
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem};
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_ui::{IconButton, IconMenuButton, IconName, Kbd, Says as _, ToolHeader};
use gpui_kit::{
    Anchor, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use serde_json::json;

/// How far past an agent's mark its number goes.
const OUT: Pixels = px(3.);

/// One line of the shortcuts: the keys, any of which does it, and what they do.
struct Shortcut {
    keys: Vec<Kbd>,
    does: SharedString,
}

impl Shortcut {
    fn new<'a>(keys: impl IntoIterator<Item = &'a str>, does: impl Into<SharedString>) -> Self {
        Self {
            keys: keys.into_iter().map(Kbd::keystroke).collect(),
            does: does.into(),
        }
    }

    /// The letter an extension gave to something.
    fn letter(letter: char, does: impl Into<SharedString>) -> Self {
        Self {
            keys: vec![Kbd::new(letter.to_ascii_uppercase().to_string())],
            does: does.into(),
        }
    }

    fn draw(self) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(self.does))
            .child(div().flex().flex_none().gap(px(4.)).children(self.keys))
            .into_any_element()
    }
}

/// The keys an extension gave to `actions` and to the choices of their menus, without those that
/// `first` has: they do something else.
fn keys_of<'a>(actions: &'a [Action], first: &'a [Action]) -> impl Iterator<Item = Shortcut> + 'a {
    let free = |key: &char| pressed(first, "", key.encode_utf8(&mut [0; 4])).is_none();
    actions.iter().flat_map(move |action| {
        let own = action.key.filter(|_| action.options.is_empty());
        let own = own.filter(free);
        let own = own.map(|key| Shortcut::letter(key, action.label.clone()));
        let options = action.options.iter().filter_map(move |option| {
            let does = format!("{}: {}", action.label, option.label);
            Some(Shortcut::letter(option.key.filter(free)?, does))
        });
        own.into_iter().chain(options)
    })
}

impl PanelItem {
    /// The panel's own line: what it shows, and two icons. `name` is on its tab already.
    pub(super) fn header(
        &self,
        view: Option<&View>,
        name: &str,
        cx: &mut Context<Self>,
    ) -> ToolHeader {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let line = |text: &str| {
            let text = SharedString::from(text.to_owned());
            div().min_w_0().truncate().child(text)
        };
        let title = view
            .map(|view| view.title.as_str())
            .filter(|title| !title.is_empty() && *title != name);
        let about = view
            .map(|view| view.description.as_str())
            .filter(|about| !about.is_empty());
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .children(title.map(|title| line(title).line_height(px(16.))))
            .children(about.map(|about| {
                line(about)
                    .id("extension-panel-about")
                    .says(about.to_owned())
                    .line_height(px(14.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
            }));
        let refresh =
            IconButton::new("extension-panel-refresh", IconName::RefreshCw)
                .tooltip(tr!(locale, "Refresh"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.event(json!({"type":"refresh"}), window, cx)
                }));
        ToolHeader::top("extension-panel-top").child(words).when(
            !self.content.read(cx).stopped,
            |bar| {
                bar.when_some(view, |bar, view| bar.action(self.shortcuts(view, cx)))
                    .action(refresh)
            },
        )
    }

    /// Opens or closes the list of shortcuts. The popover gives the keyboard back by itself.
    pub(super) fn show_shortcuts(&mut self, open: bool, cx: &mut Context<Self>) {
        self.shortcuts_open = open;
        cx.notify();
    }

    fn shortcuts(&self, view: &View, cx: &Context<Self>) -> Popover {
        let locale = glint_ui::locale(cx);
        let title = tr!(locale, "Keyboard shortcuts");
        let this = cx.weak_entity();
        let (own, theirs) = if self.shortcuts_open {
            (self.own_keys(view, cx), self.extension_keys(view))
        } else {
            Default::default()
        };
        // The key of this very list stands beside its title, unless the extension has it.
        let key = (!has_key(view, "?")).then(|| Shortcut::new(["?"], title));
        Popover::new("extension-panel-shortcuts-popover")
            .anchor(Anchor::TopRight)
            .open(self.shortcuts_open)
            .on_open_change(move |open, _, cx| {
                this.update(cx, |this, cx| this.show_shortcuts(*open, cx))
                    .ok();
            })
            .trigger(
                IconMenuButton::new("extension-panel-shortcuts", IconName::Keyboard).tooltip(title),
            )
            .content(move |_, _, cx| {
                let t = glint_theme::theme(cx);
                PopoverContent::new()
                    .w(px(260.))
                    .gap(px(6.))
                    .debug_selector(|| "extension-panel-keys".into())
                    .text_size(t.font.ui_size)
                    .child(match key {
                        Some(key) => PopoverTitle::new().child(key.draw()),
                        None => PopoverTitle::new().child(title),
                    })
                    .children(own.into_iter().map(Shortcut::draw))
                    .when(!theirs.is_empty(), |it| {
                        it.child(glint_ui::separator())
                            .children(theirs.into_iter().map(Shortcut::draw))
                    })
            })
    }

    /// Glint's own keys, those that do something now.
    fn own_keys(&self, view: &View, cx: &App) -> Vec<Shortcut> {
        let locale = glint_ui::locale(cx);
        let mut keys = Vec::new();
        if !self.visible_rows(view).is_empty() {
            keys.push(Shortcut::new(
                ["j", "k"],
                tr!(locale, "Next and previous row"),
            ));
        }
        let open = self.expanded.is_some();
        if let Some(row) = self.current_row(view) {
            let here = self.expanded.as_ref() == Some(&row.id);
            let form = self.drawn_form(cx).filter(|_| here);
            let recommended = tr!(locale, "Send the recommended answer");
            let enter = if let Some(form) = form.as_ref().and_then(|id| self.forms.get(id)) {
                form.enter(cx).map(|press| match press {
                    Press::Write => tr!(locale, "Go on writing"),
                    press if form.is_recommended(press) => match form.only_marks() {
                        true => tr!(locale, "Mark the recommended answer"),
                        false => recommended,
                    },
                    _ => tr!(locale, "Send your answer"),
                })
            } else {
                let quick = self.quick_reply(row, cx).filter(|_| !here);
                quick.map(|_| recommended)
            };
            keys.extend(enter.map(|does| Shortcut::new(["enter"], does)));
            keys.push(Shortcut::new(
                ["space"],
                tr!(locale, "Open or close the row"),
            ));
            if form.is_some() {
                let does = tr!(locale, "Answer by its number");
                keys.push(Shortcut {
                    keys: vec![Kbd::new("1–9")],
                    does: does.into(),
                });
            }
            let agent = row
                .target
                .as_ref()
                .and_then(|target| self.content.read(cx).targets.get(target))
                .map(|target| target.agent.is_some());
            if let Some(chat) = agent.filter(|_| !has_key(view, "c")) {
                let does = if chat {
                    tr!(locale, "Open Chat")
                } else {
                    tr!(locale, "Open Task")
                };
                keys.push(Shortcut::new(["c"], does));
            }
        }
        if open {
            keys.push(Shortcut::new(["escape"], tr!(locale, "Close the row")));
        }
        // The person can give the command another key, or none.
        let undo = key_for_command("glint.extensions.undoPanelReply", cx);
        if let Some(undo) = undo.filter(|_| self.content.read(cx).can_undo()) {
            keys.push(Shortcut::new([undo.as_str()], tr!(locale, "Undo")));
        }
        keys
    }

    /// The extension's keys: of the row under the cursor, then of the panel.
    fn extension_keys(&self, view: &View) -> Vec<Shortcut> {
        let row = self.current_row(view).map_or(&[][..], |row| &row.actions);
        keys_of(row, &[])
            .chain(keys_of(&view.actions, row))
            .collect()
    }

    pub(super) fn filters(&self, filters: &[Filter], cx: &mut Context<Self>) -> AnyElement {
        let here = cx.weak_entity();
        let content = self.content.read(cx);
        let first = filters.first().filter(|filter| !filter.selected);
        let first = first.map(|filter| filter.id.clone());
        let chosen = filters.iter().filter(|filter| filter.selected);
        let group = ToggleGroup::new("panel-filters")
            .spacing(1.)
            .value(chosen.map(|filter| filter.id.clone()))
            .on_value_change(move |value, window, cx| {
                // A press on the chosen filter leaves none: back to the first one.
                let id = value.first().map(|id| id.to_string());
                if let Some(id) = id.or_else(|| first.clone()) {
                    here.update(cx, |this, cx| {
                        this.event(json!({"type":"filter","id":id}), window, cx)
                    })
                    .ok();
                }
            })
            .children(filters.iter().map(|filter| {
                let agent = filter
                    .target
                    .as_ref()
                    .and_then(|id| content.targets.get(id))
                    .and_then(|target| target.agent);
                let count = filter.count.filter(|count| *count > 0);
                let name = match count {
                    Some(count) => format!("{}, {count}", filter.label),
                    None => filter.label.clone(),
                };
                let item = ToggleGroupItem::new(filter.id.clone()).accessibility_label(name);
                let t = glint_theme::theme(cx);
                match agent {
                    Some(agent) => {
                        // The number goes to the corner of a box around the mark: on the mark's own
                        // corner it covers half of a mark this small. The button does not grow.
                        let mark = glint_tools::agents::mark(agent, px(20.), cx);
                        let mark = div().p(OUT).child(mark);
                        let count = count.map_or(0, saturate);
                        item.child(
                            glint_ui::count_badge(count, t.status.warning, mark)
                                .m(-OUT)
                                .id(SharedString::from(format!("panel-filter-{}", filter.id)))
                                .says(filter.label.clone()),
                        )
                    }
                    None => item.child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(SharedString::from(filter.label.clone()))
                            .children(filter.count.map(|count| {
                                div().text_color(t.text.muted).child(count_text(count))
                            })),
                    ),
                }
            }));
        div()
            .id("panel-filters-scroll")
            .flex_none()
            .overflow_x_scroll()
            .py(px(6.))
            .child(group)
            .into_any_element()
    }
}

/// A count in the room of a filter.
fn count_text(count: u32) -> SharedString {
    if count > 99 {
        SharedString::new_static("99+")
    } else {
        count.to_string().into()
    }
}
