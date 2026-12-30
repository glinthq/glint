//! The Structure tool: the outline of the current file (from
//! `glint_syntax::SyntaxTree::outline`) as a collapsible tree with kind badges,
//! a filter field and a highlight that follows the caret.
//!
//! ```ignore
//! use glint_tools::structure::{StructureEvent, StructureTool};
//! let structure = cx.new(|cx| StructureTool::new(window, cx));
//! // On every reparse / caret move:
//! structure.update(cx, |s, cx| s.set_outline(syntax.outline(&rope), Some(caret..caret), cx));
//! structure.update(cx, |s, cx| s.set_active(Some(caret..caret), cx));
//! cx.subscribe(&structure, |_, _, StructureEvent::RevealRange { name_range, .. }, cx| {
//!     /* select name_range in the editor */
//! }).detach();
//! ```

use glint_theme::Platform;
use std::collections::HashSet;
use std::ops::Range;

use glint_kit::input::Input;
use glint_syntax::{Symbol, SymbolKind as SyntaxKind};
use glint_ui::{EmptyState, HighlightedLabel, IconName, KindBadge, SymbolKind, TreeRow, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent,
    ParentElement, Render, ScrollStrategy, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::list::{self, PAGE};
use crate::ui::{row_action, tool_root};

/// Key context of the Structure tool.
pub const KEY_CONTEXT: &str = "Structure";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "Structure && !Input";

gpui_kit::actions!(
    glint_structure,
    [
        /// Toggle following the caret (`outline.followCursor`).
        ToggleFollowCursor,
        /// Collapse every symbol (`outline.collapse`).
        CollapseAllSymbols,
        /// Expand every symbol (`outline.expand`).
        ExpandAllSymbols,
        /// Focus the filter field (`outline.focusFilter`).
        FocusFilter,
    ]
);

/// Command ids handled by the Structure tool (plus the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("outline.followCursor", Box::new(ToggleFollowCursor)),
        ("outline.collapse", Box::new(CollapseAllSymbols)),
        ("outline.expand", Box::new(ExpandAllSymbols)),
        ("outline.focusFilter", Box::new(FocusFilter)),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of the Structure tool.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let mut out = list::key_bindings(BINDING_CONTEXT, platform);
    out.push(KeyBinding::new(
        platform.pick("cmd-f", "ctrl-f"),
        FocusFilter,
        Some(KEY_CONTEXT),
    ));
    out
}

/// Events emitted by [`StructureTool`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StructureEvent {
    /// Reveal a symbol in the editor: scroll to `range` and select `name_range`
    /// (byte offsets of the current buffer).
    RevealRange {
        /// The whole declaration.
        range: Range<usize>,
        /// The symbol's name.
        name_range: Range<usize>,
    },
}

/// The glint-ui badge for an outline symbol kind.
pub fn badge_kind(kind: SyntaxKind) -> Option<SymbolKind> {
    Some(match kind {
        SyntaxKind::Module => SymbolKind::Module,
        SyntaxKind::Class => SymbolKind::Class,
        SyntaxKind::Struct => SymbolKind::Struct,
        SyntaxKind::Enum => SymbolKind::Enum,
        SyntaxKind::EnumMember => SymbolKind::EnumMember,
        SyntaxKind::Interface => SymbolKind::Interface,
        SyntaxKind::Trait => SymbolKind::Trait,
        SyntaxKind::Impl => SymbolKind::Impl,
        SyntaxKind::Function => SymbolKind::Function,
        SyntaxKind::Method => SymbolKind::Method,
        SyntaxKind::Field => SymbolKind::Field,
        SyntaxKind::Constant => SymbolKind::Constant,
        SyntaxKind::Variable => SymbolKind::Variable,
        SyntaxKind::TypeAlias => SymbolKind::TypeAlias,
        SyntaxKind::Macro => SymbolKind::Macro,
        SyntaxKind::Heading => return None,
    })
}

/// Case-insensitive match of `query` in `name`: a substring match if there is
/// one, else a subsequence. Returns the matched char indices.
pub fn filter_match(name: &str, query: &str) -> Option<Vec<usize>> {
    if query.is_empty() {
        return Some(Vec::new());
    }
    let lower: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    // Lower-casing can change the char count (rare); fall back to no highlight.
    let same_len = lower.len() == name.chars().count();
    if let Some(start) = lower
        .windows(needle.len())
        .position(|window| window == needle.as_slice())
    {
        return Some(if same_len {
            (start..start + needle.len()).collect()
        } else {
            Vec::new()
        });
    }
    let mut indices = Vec::with_capacity(needle.len());
    let mut wanted = needle.iter().peekable();
    for (ix, ch) in lower.iter().enumerate() {
        if wanted.peek() == Some(&ch) {
            indices.push(ix);
            wanted.next();
        }
    }
    (wanted.peek().is_none()).then_some(if same_len { indices } else { Vec::new() })
}

#[derive(Clone, Debug)]
struct Item {
    /// Index into `symbols`.
    symbol: usize,
    has_children: bool,
    /// Matched char indices (filtering), empty otherwise.
    matches: Vec<usize>,
    /// Shown only as the ancestor of a match.
    context_only: bool,
}

/// The Structure tool view. See the [module docs](self).
pub struct StructureTool {
    focus_handle: FocusHandle,
    symbols: Vec<Symbol>,
    /// Per symbol: its parent's index (computed once per outline).
    parents: Vec<Option<usize>>,
    /// Per symbol: its ancestor-name key (survives reparses).
    keys: Vec<String>,
    active: Option<Range<usize>>,
    filter: Entity<InputState>,
    follow_cursor: bool,
    collapsed: HashSet<String>,
    items: Vec<Item>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StructureEvent> for StructureTool {}

impl Focusable for StructureTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StructureTool {
    /// An empty Structure tool.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Filter symbols"))
        });
        let subscription =
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.rebuild(cx);
                }
            });
        Self {
            focus_handle: cx.focus_handle(),
            symbols: Vec::new(),
            parents: Vec::new(),
            keys: Vec::new(),
            active: None,
            filter,
            follow_cursor: true,
            collapsed: HashSet::new(),
            items: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![subscription],
        }
    }

    /// Replaces the outline (document order, parents before children, as
    /// `SyntaxTree::outline` returns it) and the caret / selection range.
    pub fn set_outline(
        &mut self,
        symbols: Vec<Symbol>,
        active: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.symbols = symbols;
        self.index_symbols();
        self.active = active;
        self.selected = None;
        self.rebuild(cx);
        self.follow(cx);
    }

    /// Moves the caret highlight (call on every caret move).
    pub fn set_active(&mut self, active: Option<Range<usize>>, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            self.follow(cx);
            cx.notify();
        }
    }

    /// Whether the highlight follows the caret.
    pub fn set_follow_cursor(&mut self, follow: bool, cx: &mut Context<Self>) {
        self.follow_cursor = follow;
        self.follow(cx);
        cx.notify();
    }

    /// Replaces the filter text.
    pub fn set_filter(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.filter
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.rebuild(cx);
    }

    /// The visible symbol names, indented by depth (tests, debugging).
    pub fn visible_names(&self) -> Vec<String> {
        self.items
            .iter()
            .filter_map(|item| self.symbols.get(item.symbol))
            .map(|s| format!("{}{}", "  ".repeat(s.depth), s.name))
            .collect()
    }

    /// The innermost symbol containing the caret.
    pub fn active_symbol(&self) -> Option<&Symbol> {
        self.active_index().and_then(|ix| self.symbols.get(ix))
    }

    fn active_index(&self) -> Option<usize> {
        let caret = self.active.as_ref()?.start;
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.range.start <= caret && caret <= s.range.end)
            .max_by_key(|(_, s)| (s.depth, s.range.start))
            .map(|(ix, _)| ix)
    }

    /// Parents and keys of every symbol in one pass (a stack of open
    /// ancestors), so rebuilds stay linear on outlines with thousands of symbols.
    fn index_symbols(&mut self) {
        let mut stack: Vec<usize> = Vec::new();
        self.parents = Vec::with_capacity(self.symbols.len());
        self.keys = Vec::with_capacity(self.symbols.len());
        for (ix, symbol) in self.symbols.iter().enumerate() {
            while stack
                .last()
                .is_some_and(|&top| self.symbols[top].depth >= symbol.depth)
            {
                stack.pop();
            }
            let parent = stack.last().copied();
            let key = match parent {
                Some(p) => format!("{}\u{1f}{}", self.keys[p], symbol.name),
                None => symbol.name.clone(),
            };
            self.parents.push(parent);
            self.keys.push(key);
            stack.push(ix);
        }
    }

    /// The key that identifies a symbol across reparses: its ancestor names.
    fn key(&self, ix: usize) -> &str {
        self.keys.get(ix).map_or("", String::as_str)
    }

    fn has_children(&self, ix: usize) -> bool {
        self.symbols
            .get(ix + 1)
            .is_some_and(|next| next.depth > self.symbols[ix].depth)
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().trim().to_string();
        let selected_symbol = self
            .selected
            .and_then(|ix| self.items.get(ix))
            .map(|i| i.symbol);
        self.items.clear();
        if query.is_empty() {
            let mut hidden_below: Option<usize> = None;
            for ix in 0..self.symbols.len() {
                let depth = self.symbols[ix].depth;
                if let Some(limit) = hidden_below {
                    if depth > limit {
                        continue;
                    }
                    hidden_below = None;
                }
                let has_children = self.has_children(ix);
                if has_children && self.collapsed.contains(self.key(ix)) {
                    hidden_below = Some(depth);
                }
                self.items.push(Item {
                    symbol: ix,
                    has_children,
                    matches: Vec::new(),
                    context_only: false,
                });
            }
        } else {
            let matches: Vec<Option<Vec<usize>>> = self
                .symbols
                .iter()
                .map(|s| filter_match(&s.name, &query))
                .collect();
            // Keep ancestors of matches as context.
            let mut keep = vec![false; self.symbols.len()];
            for ix in 0..self.symbols.len() {
                if matches[ix].is_none() {
                    continue;
                }
                keep[ix] = true;
                let mut parent = self.parents.get(ix).copied().flatten();
                while let Some(p) = parent {
                    if keep[p] {
                        break; // its ancestors are marked already
                    }
                    keep[p] = true;
                    parent = self.parents.get(p).copied().flatten();
                }
            }
            for ix in 0..self.symbols.len() {
                if keep[ix] {
                    self.items.push(Item {
                        symbol: ix,
                        has_children: false,
                        matches: matches[ix].clone().unwrap_or_default(),
                        context_only: matches[ix].is_none(),
                    });
                }
            }
        }
        self.selected = selected_symbol
            .and_then(|s| self.items.iter().position(|i| i.symbol == s))
            .or_else(|| {
                self.items
                    .iter()
                    .position(|i| !i.context_only)
                    .filter(|_| !query.is_empty())
            });
        cx.notify();
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        if !self.follow_cursor {
            return;
        }
        let Some(active) = self.active_index() else {
            return;
        };
        if let Some(ix) = self.items.iter().position(|i| i.symbol == active) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(ix) = list::step(self.selected, delta, self.items.len()) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn reveal(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(symbol) = self.items.get(ix).and_then(|i| self.symbols.get(i.symbol)) {
            cx.emit(StructureEvent::RevealRange {
                range: symbol.range.clone(),
                name_range: symbol.name_range.clone(),
            });
        }
    }

    fn set_collapsed(&mut self, ix: usize, collapsed: bool, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix) else {
            return;
        };
        if !item.has_children {
            return;
        }
        let key = self.key(item.symbol).to_string();
        if collapsed {
            self.collapsed.insert(key);
        } else {
            self.collapsed.remove(&key);
        }
        self.rebuild(cx);
    }

    fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.collapsed.clear();
        if collapsed {
            for ix in 0..self.symbols.len() {
                if self.has_children(ix) {
                    let key = self.key(ix).to_string();
                    self.collapsed.insert(key);
                }
            }
        }
        self.selected = None;
        self.rebuild(cx);
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(item) = self.items.get(ix) else {
            return div().into_any_element();
        };
        let Some(symbol) = self.symbols.get(item.symbol) else {
            return div().into_any_element();
        };
        let selected = self.selected == Some(ix);
        let collapsed = item.has_children && self.collapsed.contains(self.key(item.symbol));
        let badge = match badge_kind(symbol.kind) {
            Some(kind) => KindBadge::new(kind),
            None => KindBadge::custom("#", t.syntax.title),
        };
        let hover = t.surface.hover;
        let label_color = if item.context_only {
            t.text.faint
        } else if selected {
            t.text.primary
        } else {
            t.text.secondary
        };
        let depth = symbol.depth;
        div()
            .id(("structure-row", ix))
            .flex()
            .items_center()
            .gap(px(6.))
            .h(t.metrics.row_height)
            .w_full()
            .pl(TreeRow::indent(depth))
            .pr(px(10.))
            .rounded(t.radius.sm)
            .whitespace_nowrap()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    crate::ui::selected_row(this, &t)
                } else {
                    this.hover(move |s| s.bg(hover))
                }
            })
            .child(
                div()
                    .id(("structure-chevron", ix))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(glint_ui::style::sizes::TREE_CHEVRON)
                    .when(item.has_children, |this| {
                        this.child(icon(
                            if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                            px(12.),
                            t.text.faint,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_collapsed(ix, !collapsed, cx);
                        }))
                    }),
            )
            .child(badge)
            .child(
                HighlightedLabel::from_char_indices(symbol.name.clone(), &item.matches)
                    .color(label_color),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(ix);
                this.reveal(ix, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

impl Render for StructureTool {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t)
            .id("structure-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle);
        if self.symbols.is_empty() {
            return root
                .child(
                    EmptyState::new("No symbols")
                        .icon(IconName::ListTree)
                        .description("Open a file to see its structure."),
                )
                .into_any_element();
        }
        let toolbar = glint_ui::filter_row()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.filter).prefix(icon(
                        IconName::Search,
                        px(14.),
                        t.text.faint,
                    ))),
            )
            .child(
                row_action(
                    "structure-follow",
                    IconName::CircleDot,
                    "Follow Cursor",
                    cx.listener(|this, _, _, cx| {
                        let follow = !this.follow_cursor;
                        this.set_follow_cursor(follow, cx)
                    }),
                )
                .toggled(self.follow_cursor),
            )
            .child(row_action(
                "structure-collapse",
                IconName::ChevronsDownUp,
                "Collapse All",
                cx.listener(|this, _, _, cx| this.set_all_collapsed(true, cx)),
            ));
        let count = self.items.len();
        let body = if count == 0 {
            div()
                .px(px(18.))
                .py(px(8.))
                .text_color(t.text.faint)
                .child("No matching symbols")
                .into_any_element()
        } else {
            uniform_list(
                "structure-rows",
                count,
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    range
                        .map(|ix| div().w_full().px(px(6.)).child(this.render_row(ix, cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .pb(px(8.))
            .size_full()
            .into_any_element()
        };
        root.on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageDown, _, cx| this.move_selection(PAGE, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageUp, _, cx| this.move_selection(-PAGE, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectFirst, _, cx| {
                this.selected = None;
                this.move_selection(1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                this.selected = None;
                this.move_selection(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::ExpandSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.set_collapsed(ix, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.set_collapsed(ix, true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.reveal(ix, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.reveal(ix, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleFollowCursor, _, cx| {
                let follow = !this.follow_cursor;
                this.set_follow_cursor(follow, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CollapseAllSymbols, _, cx| this.set_all_collapsed(true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ExpandAllSymbols, _, cx| this.set_all_collapsed(false, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
                this.filter.update(cx, |state, cx| state.focus(window, cx));
            }))
            // Type to filter: a printable key on the tree starts the filter with it
            // (the tree keeps ↑ ↓ ← → for navigation).
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.focus_handle.is_focused(window) {
                    return;
                }
                let m = &event.keystroke.modifiers;
                if m.platform || m.control || m.alt || m.function {
                    return;
                }
                let Some(text) = event.keystroke.key_char.clone() else {
                    return;
                };
                if text.chars().any(char::is_control) || text.trim().is_empty() {
                    return;
                }
                this.filter.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.insert(text, window, cx);
                });
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveDown, _, cx| {
                this.move_selection(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveUp, _, cx| {
                this.move_selection(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::Enter, _, cx| {
                if let Some(ix) = this.selected {
                    this.reveal(ix, cx);
                }
                cx.stop_propagation();
            }))
            // esc in the filter clears it first.
            .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                if !this.filter.read(cx).value().is_empty() {
                    this.set_filter("", window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, window, cx| {
                if this.filter.read(cx).value().is_empty() {
                    // Nothing to clear: Esc goes on to the shell (back to the editor).
                    cx.propagate();
                } else {
                    this.set_filter("", window, cx);
                }
            }))
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_prefers_substrings_then_subsequences() {
        assert_eq!(filter_match("paint_carets", "car"), Some(vec![6, 7, 8]));
        assert_eq!(filter_match("paint_carets", "pcs"), Some(vec![0, 6, 11]));
        assert_eq!(filter_match("PaintCarets", "pc"), Some(vec![0, 5]));
        assert_eq!(filter_match("new", "xyz"), None);
        assert_eq!(filter_match("new", ""), Some(vec![]));
    }
}
