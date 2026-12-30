//! A pane: one island with a tab strip (shadcn tab triggers via glint-ui's
//! [`IslandTab`]) and the active tab's view. Editor-area panes and the three
//! panels are both panes; they differ only in where they live and which drop
//! zones they offer.
//!
//! Tabs drag between panes ([`DraggedTab`]). While a tab is dragged over a pane
//! body the pane highlights its drop zone — a half island (split) in the editor
//! area, the whole island elsewhere — and reports the drop to the workspace as a
//! [`PaneEvent::Drop`].

use std::collections::HashMap;
use std::rc::Rc;

use glint_kit::Icon;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_platform::num::step_round;
use glint_ui::Says as _;
use glint_ui::menu::{command_row, dimmed_row, fit_menu};
use glint_ui::{FileIcon, IconButton, IconName, IslandTab, icon};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, DragMoveEvent, EntityId,
    EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyContext, MouseButton,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::workspace::split::{Direction, PaneId};
use glint_base::actions::{PANE_CONTEXT, PANEL_CONTEXT};
use glint_base::item::{ItemEvent, ItemEventHandler, ItemHandle, TabIcon};
use glint_base::open_menu::{OpenMenu, room};
use glint_base::tools::{Dock, ToolId};

/// The size the caret beside "+" is drawn at: Lucide's chevron spans 12 of
/// its 24 units, the plus 14, so at 16px the chevron is as wide as the plus
/// at 14px.
const PLUS_CARET_ICON: f32 = 16.;

/// One tab.
pub struct Tab {
    /// The content.
    pub item: Box<dyn ItemHandle>,
    /// Italic preview tab (replaced by the next preview).
    pub preview: bool,
}

/// Where a pane lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaneKind {
    /// An editor-area island.
    Editor,
    /// A panel.
    Dock(Dock),
}

/// Where a dragged tab would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// Into the tab strip before tab `n` (`n == len` appends).
    Tab(usize),
    /// Into the pane (appended and activated).
    Center,
    /// Into a new split next to the pane.
    Split(Direction),
}

/// The value carried while a tab is dragged.
#[derive(Clone)]
pub struct DraggedTab {
    /// The item.
    pub item_id: EntityId,
    /// The pane it comes from.
    pub from: PaneId,
    /// Its title (for the drag chip).
    pub title: SharedString,
    /// Its icon.
    pub icon: TabIcon,
}

/// What a pane tells the workspace.
#[derive(Clone, Debug)]
pub enum PaneEvent {
    /// An item of this pane emitted an event.
    Item(EntityId, ItemEvent),
    /// The active tab changed (info bar, focus).
    Activated,
    /// The "+" button was clicked.
    AddClicked,
    /// A shell was picked from the menu beside "+": open a terminal that runs
    /// this profile, in this pane.
    NewTerminal(SharedString),
    /// A shell was picked as the default: new terminals start with this
    /// profile.
    DefaultTerminal(SharedString),
    /// A tab was dropped on this pane.
    Drop {
        /// The dragged tab's item.
        item_id: EntityId,
        /// Its source pane.
        from: PaneId,
        /// Where it goes.
        target: DropTarget,
    },
    /// The last tab was closed or moved out.
    Emptied,
    /// A command gave it the keyboard.
    GivenKeyboard,
    /// A tab was closed (not moved): who has the keyboard now, ⇧⌘T history, first-run
    /// bookkeeping.
    ItemClosed {
        /// The closed item's file, if any.
        path: Option<std::path::PathBuf>,
        /// The closed item (for downcasting).
        entity: gpui_kit::AnyEntity,
        /// It was the tab in front.
        in_front: bool,
    },
    /// Double-click on the empty tab-row area / restore button.
    ToggleMaximize,
    /// Close-tab request that needs a confirmation (dirty item).
    ConfirmClose(EntityId, SharedString),
    /// A tab context-menu command.
    TabAction(EntityId, TabAction),
    /// A row of the empty editor island was clicked: run this workspace command.
    RunCommand(SharedString),
    /// Entries of the Files tree were dropped on this editor island: open its
    /// files here.
    OpenFiles(Vec<std::path::PathBuf>),
}

/// The clickable rows of an empty editor island: label and command id. The
/// command id is also the row's element id.
pub const EMPTY_EDITOR_COMMANDS: [(&str, &str); 3] = [
    ("Go to file", "workbench.action.quickOpen"),
    ("Show all commands", "workbench.action.showCommands"),
    ("Find in files", "workbench.action.findInFiles"),
];

/// Tab context-menu commands (fleet-ux-spec §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    /// Close the tab.
    Close,
    /// Close every other tab of the pane.
    CloseOthers,
    /// Close every tab of the pane.
    CloseAll,
    /// Close the tabs without unsaved changes.
    CloseSaved,
    /// Open in a split to the right.
    SplitRight,
    /// Open in a split below.
    SplitDown,
    /// Move to a panel.
    MoveTo(Dock),
    /// Move to the editor area.
    MoveToEditor,
    /// Reveal the file in Files.
    RevealInFiles,
    /// The Git tool's History filtered to the file.
    OpenFileHistory,
    /// A panel tab of a tool shows only its icon while another tab is in front (`true`),
    /// or its name again (`glint.panelTabs.iconOnly`).
    IconOnly(bool),
}

/// Whether git tracks a file, as the window's project knows (a file's history is dimmed,
/// "Not in git", for one it does not).
/// The pane passes its own id: it is being updated while it asks, so the answer leaves
/// its tabs to it.
pub type InGit = Rc<dyn Fn(&std::path::Path, EntityId, &App) -> bool>;

/// A row of a tab menu: its label, the command whose key it shows, and what it does.
/// `None` is a separator.
type MenuEntry = Option<(&'static str, Option<&'static str>, TabAction)>;

/// What a host draws above the active item's view (the Agents window's project picker
/// over a new chat), as a view of its own.
pub type AboveBody = Rc<dyn Fn(&dyn ItemHandle, &App) -> Option<gpui_kit::AnyView>>;

/// What picking a row of a host's "+" menu does.
pub type AddPick = Rc<dyn Fn(&mut Window, &mut App)>;

/// The rows a host's "+" drops down in place of telling it a click (the Agents window's
/// tools): each row's label and what picking it does.
pub type AddMenu = Rc<dyn Fn(&App) -> Vec<(SharedString, AddPick)>>;

/// A tab strip + body island.
pub struct Pane {
    id: PaneId,
    kind: PaneKind,
    above_body: Option<AboveBody>,
    add_menu: Option<AddMenu>,
    tabs: Vec<Tab>,
    active: usize,
    focus: FocusHandle,
    maximized: bool,
    drop_zone: Option<DropTarget>,
    tab_scroll: gpui_kit::ScrollHandle,
    /// The tab last scrolled into view, the strip width it was revealed at, and
    /// whether the hidden-tabs button stood beside the strip then.
    revealed: Option<(usize, Pixels, bool)>,
    /// The strip's overflow (hidden tabs on the left, on the right) as the last frame
    /// drew it: the fades and the hidden-tabs button read the layout of the frame
    /// before, so a change is looked at again once the new frame is laid out.
    drawn_overflow: (bool, bool),
    /// The strip (tab count, active tab, width) last looked at after its frame.
    overflow_checked: Option<(usize, usize, Pixels)>,
    /// The tab whose menu is open, and where.
    context_menu: Option<(EntityId, Point<Pixels>)>,
    /// The menu itself, made when `context_menu` is first drawn.
    tab_menu: Option<TabMenu>,
    subscriptions: HashMap<EntityId, Subscription>,
    /// Whether git tracks a tab's file (its menu's Open File History).
    in_git: Option<InGit>,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Focusable for Pane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Every pane of the app, in any window.
#[derive(Default)]
struct Panes(Vec<gpui_kit::WeakEntity<Pane>>);

impl gpui_kit::Global for Panes {}

/// The tabs, in any window, that show `document` (editors and working-tree diffs), by
/// item. A tab just closed is not among them, whatever still holds it.
pub(crate) fn tabs_showing(
    document: &gpui_kit::Entity<glint_editor::Document>,
    cx: &App,
) -> Vec<EntityId> {
    let Some(panes) = cx.try_global::<Panes>() else {
        return Vec::new();
    };
    panes
        .0
        .iter()
        .filter_map(gpui_kit::WeakEntity::upgrade)
        .flat_map(|pane| {
            pane.read(cx)
                .tabs
                .iter()
                .filter(|tab| {
                    glint_tabs::items::editor::document_of(tab.item.as_ref(), cx).as_ref()
                        == Some(document)
                })
                .map(|tab| tab.item.item_id())
                .collect::<Vec<_>>()
        })
        .collect()
}

impl Pane {
    /// An empty pane.
    pub fn new(id: PaneId, kind: PaneKind, cx: &mut Context<Self>) -> Self {
        let this = cx.entity().downgrade();
        let panes = &mut cx.default_global::<Panes>().0;
        panes.retain(|pane| pane.upgrade().is_some());
        panes.push(this);
        Self {
            id,
            kind,
            above_body: None,
            add_menu: None,
            tabs: Vec::new(),
            active: 0,
            focus: cx.focus_handle(),
            maximized: false,
            drop_zone: None,
            tab_scroll: gpui_kit::ScrollHandle::new(),
            revealed: None,
            drawn_overflow: (false, false),
            overflow_checked: None,
            context_menu: None,
            tab_menu: None,
            subscriptions: HashMap::new(),
            in_git: None,
        }
    }

    /// How the tab menu tells whether git tracks a tab's file.
    pub fn set_in_git(&mut self, in_git: InGit) {
        self.in_git = Some(in_git);
    }

    /// Whether `item_id`'s Open File History is dimmed: git does not track its file.
    fn file_history_dimmed(&self, item_id: EntityId, own: EntityId, cx: &App) -> bool {
        let path = self
            .index_of(item_id)
            .and_then(|ix| self.tabs[ix].item.project_path(cx));
        match (path, &self.in_git) {
            (Some(path), Some(in_git)) => {
                // Files among this pane's own tabs knows the files git ignores.
                let ignored = self.tabs.iter().any(|t| {
                    t.item
                        .to_any_entity()
                        .downcast::<glint_tabs::items::tools::FilesItem>()
                        .is_ok_and(|files| {
                            crate::workspace::integration::files_ignore(&files, &path, cx)
                        })
                });
                ignored || !in_git(&path, own, cx)
            }
            _ => true,
        }
    }

    /// The pane id.
    pub fn id(&self) -> PaneId {
        self.id
    }

    /// What `above` returns for the active item is drawn above its view.
    pub fn set_above_body(&mut self, above: AboveBody) {
        self.above_body = Some(above);
    }

    /// "+" drops down `menu`'s rows instead of telling the host it was clicked.
    pub fn set_add_menu(&mut self, menu: AddMenu) {
        self.add_menu = Some(menu);
    }

    /// What "+" drops down, when the host gave it rows.
    pub fn add_menu(&self) -> Option<AddMenu> {
        self.add_menu.clone()
    }

    /// Editor or panel.
    pub fn kind(&self) -> PaneKind {
        self.kind
    }

    /// How far the tab strip overflows its island, as of the last frame: zero when every
    /// tab is in view.
    pub fn tab_overflow(&self) -> Pixels {
        self.tab_scroll.max_offset().x
    }

    /// The tabs.
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Number of tabs.
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// No tabs.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Active tab index.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The active item.
    pub fn active_item(&self) -> Option<&dyn ItemHandle> {
        self.tabs.get(self.active).map(|t| t.item.as_ref())
    }

    /// Index of an item.
    pub fn index_of(&self, item_id: EntityId) -> Option<usize> {
        self.tabs.iter().position(|t| t.item.item_id() == item_id)
    }

    /// Index of the preview tab.
    pub fn preview_index(&self) -> Option<usize> {
        self.tabs.iter().position(|t| t.preview)
    }

    /// Marks the pane as the maximized island (shows the restore button).
    pub fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// Adds an item at `index` (clamped) and optionally activates it.
    pub fn add_item(
        &mut self,
        item: Box<dyn ItemHandle>,
        preview: bool,
        index: Option<usize>,
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let item_id = item.item_id();
        if let Some(existing) = self.index_of(item_id) {
            if activate {
                self.activate(existing, cx);
            }
            return existing;
        }
        let weak = cx.entity().downgrade();
        let handler: ItemEventHandler = Rc::new(move |id, event, _window, cx| {
            let event = event.clone();
            weak.update(cx, |pane, cx| pane.on_item_event(id, event, cx))
                .ok();
        });
        let subscription = item.subscribe(window, cx, handler);
        self.subscriptions.insert(item_id, subscription);
        // Unsaved text is never a preview: the next preview would replace its only view
        // without asking.
        let preview = preview && !item.is_dirty(cx);
        let index = index.unwrap_or(self.tabs.len()).min(self.tabs.len());
        self.tabs.insert(index, Tab { item, preview });
        if activate || self.tabs.len() == 1 {
            self.active = index;
        } else if index <= self.active && self.tabs.len() > 1 {
            self.active += 1;
        }
        cx.emit(PaneEvent::Activated);
        cx.notify();
        index
    }

    fn on_item_event(&mut self, id: EntityId, event: ItemEvent, cx: &mut Context<Self>) {
        match &event {
            ItemEvent::Changed | ItemEvent::StatusChanged => cx.notify(),
            ItemEvent::Pin => {
                if let Some(ix) = self.index_of(id) {
                    self.tabs[ix].preview = false;
                    cx.notify();
                }
            }
            _ => {}
        }
        cx.emit(PaneEvent::Item(id, event));
    }

    /// Closes an item without asking (emits [`PaneEvent::ItemClosed`]). Returns it.
    /// Moves use [`Pane::take_item_quiet`].
    pub fn take_item(&mut self, item_id: EntityId, cx: &mut Context<Self>) -> Option<Tab> {
        let ix = self.index_of(item_id)?;
        let in_front = ix == self.active;
        let tab = self.tabs.remove(ix);
        self.subscriptions.remove(&item_id);
        if in_front {
            // The tab in front from now on takes the keyboard, and a menu without it hears no key.
            self.context_menu = None;
        }
        if self.active > ix || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        cx.emit(PaneEvent::ItemClosed {
            path: tab.item.project_path(cx),
            entity: tab.item.to_any_entity(),
            in_front,
        });
        if self.tabs.is_empty() {
            cx.emit(PaneEvent::Emptied);
        } else {
            cx.emit(PaneEvent::Activated);
        }
        cx.notify();
        Some(tab)
    }

    /// Puts `item` in the place of the tab at `index`, which stays in front if it was, and returns
    /// the tab's item (a tool tab shows the folder in front). Nothing is closed: the item taken out
    /// is the caller's to keep.
    pub fn replace_item(
        &mut self,
        index: usize,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Box<dyn ItemHandle>> {
        if index >= self.tabs.len() || self.index_of(item.item_id()).is_some() {
            return None;
        }
        let weak = cx.entity().downgrade();
        let handler: ItemEventHandler = Rc::new(move |id, event, _window, cx| {
            let event = event.clone();
            weak.update(cx, |pane, cx| pane.on_item_event(id, event, cx))
                .ok();
        });
        let subscription = item.subscribe(window, cx, handler);
        self.subscriptions.insert(item.item_id(), subscription);
        // As in `add_item`: unsaved text is never a preview.
        let preview = self.tabs[index].preview && !item.is_dirty(cx);
        let old = std::mem::replace(&mut self.tabs[index], Tab { item, preview });
        self.subscriptions.remove(&old.item.item_id());
        if self.context_menu.as_ref().map(|(id, _)| *id) == Some(old.item.item_id()) {
            self.context_menu = None;
        }
        if index == self.active {
            cx.emit(PaneEvent::Activated);
        }
        cx.notify();
        Some(old.item)
    }

    /// Removes an item without events (the caller handles an empty pane).
    pub fn take_item_quiet(&mut self, item_id: EntityId) -> Option<Tab> {
        let ix = self.index_of(item_id)?;
        let tab = self.tabs.remove(ix);
        self.subscriptions.remove(&item_id);
        if self.active > ix || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(tab)
    }

    /// Moves a tab within the strip to before position `to` (`len` = end).
    pub fn move_tab(&mut self, item_id: EntityId, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.index_of(item_id) else {
            return;
        };
        let to = if to > from { to - 1 } else { to }.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = to;
        cx.emit(PaneEvent::Activated);
        cx.notify();
    }

    /// Closes a tab, asking the workspace for confirmation when it has unsaved
    /// changes.
    pub fn close_item(&mut self, item_id: EntityId, cx: &mut Context<Self>) -> Option<Tab> {
        let ix = self.index_of(item_id)?;
        if let Some(question) = self.tabs[ix].item.close_confirmation(cx) {
            cx.emit(PaneEvent::ConfirmClose(item_id, question));
            return None;
        }
        self.take_item(item_id, cx)
    }

    /// Opens the tab context menu of `item_id` at `position` (window coordinates), and
    /// leaves the keyboard where it is; a right click gives it to the menu.
    pub fn open_context_menu(
        &mut self,
        item_id: EntityId,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.index_of(item_id).is_some() {
            self.context_menu = Some((item_id, position));
            cx.notify();
        }
    }

    /// Closes the tab context menu; whether one was open (Esc closes it).
    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.context_menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Whether a tab context menu is open.
    pub fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Activates tab `ix`.
    pub fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.active = ix;
            cx.emit(PaneEvent::Activated);
            cx.notify();
        }
    }

    /// Activates the next (`delta > 0`) or previous tab, wrapping.
    pub fn activate_relative(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(ix) = step_round(self.active, delta, self.tabs.len()) {
            self.activate(ix, cx);
        }
    }

    /// Turns the preview tab of `item_id` into a permanent tab.
    pub fn pin(&mut self, item_id: EntityId, cx: &mut Context<Self>) {
        if let Some(ix) = self.index_of(item_id) {
            self.tabs[ix].preview = false;
            cx.notify();
        }
    }

    /// The handle that should get focus: the active item's, or the pane's when
    /// empty.
    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match self.active_item() {
            Some(item) => item.focus_handle(cx),
            None => self.focus.clone(),
        }
    }

    /// Focuses the active item (or the pane itself when empty).
    pub fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let handle = self.focus_target(cx);
        window.focus(&handle, cx);
    }

    fn zone_for(&self, bounds: Bounds<Pixels>, position: Point<Pixels>) -> Option<DropTarget> {
        if !bounds.contains(&position) {
            return None;
        }
        if !matches!(self.kind, PaneKind::Editor) {
            return Some(DropTarget::Center);
        }
        let x = (position.x - bounds.origin.x) / bounds.size.width;
        let y = (position.y - bounds.origin.y) / bounds.size.height;
        Some(drop_zone_at(x, y))
    }

    fn render_tab(
        &self,
        ix: usize,
        focused: bool,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let tab = &self.tabs[ix];
        let item_id = tab.item.item_id();
        let title = tab.item.title(cx);
        let icon_kind = tab.item.icon(cx);
        let selected = ix == self.active;
        // A panel tab not in front shows its name, shortened when the panel is narrow, and the
        // strip scrolls past what still does not fit (the owner, 2026-12-18). Only the tools the
        // person picked show their icon alone there, the name in the tooltip
        // (`glint.panelTabs.iconOnly`).
        let icon_only = !selected && self.shows_icon_only(ix, cx);
        let mut pill = IslandTab::new(("tab", item_id.as_u64()), title.clone())
            .icon_only(icon_only)
            .selected(selected)
            .focused(focused && selected)
            .dirty(tab.item.is_dirty(cx))
            .preview(tab.preview)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(ix) = this.index_of(item_id) {
                    this.activate(ix, cx);
                    this.focus_active(window, cx);
                }
            }))
            .on_close(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_item(item_id, cx);
            }));
        let detail = tab.item.detail(cx).or(detail);
        if let Some(detail) = detail {
            pill = pill.detail(detail);
        }
        if let Some(badge) = tab.item.badge(cx) {
            pill = pill.badge(badge, tab.item.badge_tone(cx));
        }
        pill = match &icon_kind {
            TabIcon::File(name) => pill.icon(FileIcon::for_path(name)),
            TabIcon::Lucide(name) => pill.lucide(*name),
            TabIcon::LucideAs(name, file) => {
                let color = glint_ui::FileType::from_path(file).color(glint_theme::theme(cx));
                pill.icon(icon(*name, px(13.), color))
            }
            TabIcon::None => pill,
            TabIcon::Busy => pill.icon(busy_spinner(cx)),
        };
        // The slot shrinks exactly when its pill does: the pill decides, for every island.
        let shrinks = pill.shrinks();
        let tooltip = tab
            .item
            .tooltip(cx)
            .or_else(|| (icon_only && !matches!(icon_kind, TabIcon::None)).then(|| title.clone()));
        let dragged = DraggedTab {
            item_id,
            from: self.id,
            title,
            icon: icon_kind,
        };
        let accent = t.accent.primary;

        div()
            .id(("tab-slot", item_id.as_u64()))
            // The pill decides how far it shrinks (an inactive one to its minimum
            // width, the selected one not at all); the slot follows it.
            .when(!shrinks, |this| this.flex_none())
            .when(shrinks, |this| {
                this.flex()
                    .flex_shrink_1()
                    .min_w(glint_ui::style::sizes::TAB_MIN_WIDTH)
            })
            .border_l_2()
            .border_color(accent.alpha(0.))
            .on_drag(dragged, |tab, _, _, cx| {
                let tab = tab.clone();
                cx.new(|_| DraggedTabChip(tab))
            })
            .drag_over::<DraggedTab>(move |style, _, _, _| style.border_color(accent))
            .on_drop(cx.listener(move |this, tab: &DraggedTab, _, cx| {
                this.drop_zone = None;
                let target = this.index_of(item_id).unwrap_or(this.tabs.len());
                cx.emit(PaneEvent::Drop {
                    item_id: tab.item_id,
                    from: tab.from,
                    target: DropTarget::Tab(target),
                });
            }))
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    this.close_item(item_id, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    this.open_context_menu(item_id, event.position, cx);
                    this.sync_tab_menu(window, cx);
                    if let Some(open) = &this.tab_menu {
                        open.menu.take_keyboard(window, cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when_some(tooltip, |this, text| {
                this.tip(move |_, _| glint_ui::tooltip(text.clone()))
            })
            .child(pill)
            .test_support()
            .into_any_element()
    }

    /// Whether tab `ix` of a panel island shows only its icon while another tab is in front:
    /// its tool is in `glint.panelTabs.iconOnly`. A file, and any tab in the editor area,
    /// always shows its name.
    fn shows_icon_only(&self, ix: usize, cx: &App) -> bool {
        if matches!(self.kind, PaneKind::Editor) {
            return false;
        }
        self.tabs[ix].item.tool_id(cx).is_some_and(|tool| {
            glint_base::config::settings(cx)
                .workbench
                .panel_tab_icon_only(tool.as_str())
        })
    }

    /// (hidden tabs on the left, hidden tabs on the right) of the scrolling strip, as
    /// the last laid-out frame left it. A side counts as hiding something only when more
    /// than a fade's width is past it: shrunk tabs have fractional widths and the strip
    /// ends in padding, so a tab scrolled fully into view can still leave a few pixels of
    /// scroll range, and a fade drawn for them would lie on the shown tab's edge.
    fn hidden_sides(&self) -> (bool, bool) {
        let offset = f32::from(self.tab_scroll.offset().x).abs();
        let max = f32::from(self.tab_scroll.max_offset().x).abs();
        let past = f32::from(glint_ui::style::sizes::TAB_PADDING);
        (offset > past, max - offset > past)
    }

    /// After a frame that changed the strip (its first, a resize, a tab opened or
    /// closed, another one activated), looks at its layout once more and redraws when
    /// the overflow it drew is out of date. Without it, a window that stays still after
    /// opening keeps a strip with tabs past its edge and no fade or button to say so.
    fn recheck_tab_overflow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shape = (
            self.tabs.len(),
            self.active,
            self.tab_scroll.bounds().size.width,
        );
        if self.overflow_checked == Some(shape) {
            return;
        }
        self.overflow_checked = Some(shape);
        cx.on_next_frame(window, |this, _, cx| {
            let width = this.tab_scroll.bounds().size.width;
            if this.hidden_sides() != this.drawn_overflow
                || this
                    .overflow_checked
                    .is_some_and(|(_, _, drawn)| drawn != width)
            {
                cx.notify();
            }
        });
    }

    /// The button that lists every tab when some are scrolled out of the strip, as VS
    /// Code's "Show Opened Editors": a fade alone does not say what is hidden, and a
    /// tab scrolled out whole leaves no trace at all (UX audit 9-H2).
    fn render_hidden_tabs(
        &self,
        details: &[Option<SharedString>],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let pane = cx.entity().downgrade();
        let rows: Rc<Vec<(EntityId, SharedString, bool)>> = Rc::new(
            self.tabs
                .iter()
                .enumerate()
                .map(|(ix, tab)| {
                    // Two tabs of one name are told apart by their folder, as on the tabs.
                    let title = tab.item.title(cx);
                    let label = match tab
                        .item
                        .detail(cx)
                        .or_else(|| details.get(ix).cloned().flatten())
                    {
                        Some(detail) => SharedString::from(format!("{title}  {detail}")),
                        None => title,
                    };
                    (tab.item.item_id(), label, ix == self.active)
                })
                .collect(),
        );
        let button = Button::new("pane-hidden-tabs")
            .ghost()
            .size(ButtonSize::IconSm)
            .w(px(26.))
            .h(px(26.))
            .text_color(t.text.faint)
            .icon(Icon::new(IconName::ChevronDown).size(px(14.)))
            .says(tr!(locale, "Show All Tabs"))
            .dropdown_menu(move |mut menu, _, _| {
                for (item_id, title, active) in rows.iter() {
                    let (pane, item_id) = (pane.clone(), *item_id);
                    menu = menu.item(PopupMenuItem::new(title.clone()).checked(*active).on_click(
                        move |_, window, cx| {
                            pane.update(cx, |this, cx| {
                                if let Some(ix) = this.index_of(item_id) {
                                    this.activate(ix, cx);
                                    this.focus_active(window, cx);
                                }
                            })
                            .ok();
                        },
                    ));
                }
                menu.min_w(px(200.))
            });
        div()
            .debug_selector(|| "pane-hidden-tabs".into())
            .flex_none()
            .child(button)
            .into_any_element()
    }

    fn render_header(&mut self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        const FADE: Pixels = glint_ui::style::sizes::TAB_PADDING;
        let overflow = self.hidden_sides();
        self.drawn_overflow = overflow;
        let listed = overflow.0 || overflow.1;
        // Keep the active tab visible in an overflowing strip, also after the strip
        // was resized (a split, a panel opening) or narrowed by the hidden-tabs button
        // appearing beside it (the scroll is applied to this frame's layout).
        let width = self.tab_scroll.bounds().size.width;
        if self.revealed != Some((self.active, width, listed)) && !self.tabs.is_empty() {
            self.tab_scroll.scroll_to_item(self.active);
            self.revealed = Some((self.active, width, listed));
        }
        let t = glint_theme::theme(cx).clone();
        let details = tab_details(&self.tabs, cx);
        let hidden_tabs = listed.then(|| self.render_hidden_tabs(&details, cx));
        let tabs: SmallVec<[AnyElement; 8]> = (0..self.tabs.len())
            .map(|ix| self.render_tab(ix, focused, details[ix].clone(), cx))
            .collect();
        let accent = t.accent.primary;
        // "+" is the kit's button, the same square
        // whether it drops down the host's rows or adds a tab at once.
        let plus_button = Button::new("pane-add")
            .ghost()
            .size(ButtonSize::IconSm)
            .w(px(26.))
            .h(px(26.))
            .text_color(t.text.faint)
            .icon(Icon::new(IconName::Plus).size(px(14.)));
        let plus = match self.add_menu.clone() {
            // The host's rows, dropped down from "+" (the Agents window's tools).
            Some(menu) => plus_button
                .dropdown_menu(move |mut dropdown, _, cx| {
                    for (label, pick) in menu(cx) {
                        dropdown = dropdown.item(
                            PopupMenuItem::new(label)
                                .on_click(move |_, window, cx| pick(window, cx)),
                        );
                    }
                    dropdown.min_w(px(160.))
                })
                .into_any_element(),
            None => plus_button
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::AddClicked)))
                .into_any_element(),
        };
        // Where a terminal lives, a caret beside "+" drops down the shells a new
        // one can run, as the terminal panel of VS Code and Cursor does.
        let shells = self
            .tabs
            .iter()
            .any(|tab| tab.item.tool_id(cx) == Some(ToolId::Terminal))
            .then(|| {
                let pane = cx.entity().downgrade();
                // Two halves of one control: the same 26px square as "+",
                // its corners, its icon color, its hover fill (also while the
                // menu is open), and a glyph as wide as the plus (see
                // [`PLUS_CARET_ICON`]).
                Button::new("pane-add-terminal")
                    .ghost()
                    .size(ButtonSize::IconSm)
                    .w(px(26.))
                    .h(px(26.))
                    .text_color(t.text.faint)
                    .icon(Icon::new(IconName::ChevronDown).size(px(PLUS_CARET_ICON)))
                    .says("New Terminal With…")
                    .dropdown_menu(move |mut menu, window, cx| {
                        let locale = glint_ui::locale(cx);
                        let settings = glint_base::config::settings(cx);
                        let profiles = glint_pickers::terminal_profiles::profiles(&settings);
                        let default =
                            glint_pickers::terminal_profiles::default_name(&settings, &profiles);
                        let is_default = |name: &str| default.as_deref() == Some(name);
                        for profile in &profiles {
                            let name: SharedString = profile.name.clone().into();
                            let label = if is_default(&profile.name) {
                                tr!(locale, "{name} (Default)", name = name)
                            } else {
                                name.to_string()
                            };
                            let pane = pane.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    pane.update(cx, |_, cx| {
                                        cx.emit(PaneEvent::NewTerminal(name.clone()))
                                    })
                                    .ok();
                                }));
                        }
                        let choices: Vec<(SharedString, bool)> = profiles
                            .iter()
                            .map(|profile| (profile.name.clone().into(), is_default(&profile.name)))
                            .collect();
                        let pane = pane.clone();
                        menu.separator()
                            .submenu(
                                tr!(locale, "Select Default Profile"),
                                window,
                                cx,
                                move |mut sub, _, _| {
                                    for (name, chosen) in &choices {
                                        let (pane, name) = (pane.clone(), name.clone());
                                        sub = sub.item(
                                            PopupMenuItem::new(name.clone())
                                                .checked(*chosen)
                                                .on_click(move |_, _, cx| {
                                                    pane.update(cx, |_, cx| {
                                                        cx.emit(PaneEvent::DefaultTerminal(
                                                            name.clone(),
                                                        ))
                                                    })
                                                    .ok();
                                                }),
                                        );
                                    }
                                    sub.min_w(px(160.))
                                },
                            )
                            .min_w(px(200.))
                    })
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(t.metrics.island_header_height)
            .px(px(6.))
            .gap(px(2.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("pane-tabs")
                            .flex()
                            .min_w_0()
                            .h_full()
                            .items_center()
                            .gap(px(2.))
                            .overflow_x_scroll()
                            .track_scroll(&self.tab_scroll)
                            .children(tabs),
                    )
                    // More tabs than fit: the strip fades out at the ends that hide
                    // tabs. The fade is no wider than a tab's padding, so it never
                    // covers the shown tab's name or × when the strip is scrolled to
                    // it; the hidden-tabs button says what is past the end.
                    .when(overflow.0, |this| {
                        this.child(
                            div()
                                .debug_selector(|| "pane-fade-left".into())
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(FADE)
                                .bg(gpui_kit::linear_gradient(
                                    90.,
                                    gpui_kit::linear_color_stop(t.surface.panel, 0.),
                                    gpui_kit::linear_color_stop(t.surface.panel.alpha(0.), 1.),
                                )),
                        )
                    })
                    .when(overflow.1, |this| {
                        this.child(
                            div()
                                .debug_selector(|| "pane-fade-right".into())
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w(FADE)
                                .bg(gpui_kit::linear_gradient(
                                    90.,
                                    gpui_kit::linear_color_stop(t.surface.panel.alpha(0.), 0.),
                                    gpui_kit::linear_color_stop(t.surface.panel, 1.),
                                )),
                        )
                    }),
            )
            // Tabs past either end: a list of them all, beside the strip.
            .children(hidden_tabs)
            // Outside the scrolling strip: "+" stays reachable when tabs overflow.
            .child(plus)
            .children(shells)
            .child(
                div()
                    .id("pane-tab-row-empty")
                    .flex_1()
                    .h_full()
                    .border_l_2()
                    .border_color(accent.alpha(0.))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.border_color(accent))
                    .on_drop(cx.listener(|this, tab: &DraggedTab, _, cx| {
                        this.drop_zone = None;
                        cx.emit(PaneEvent::Drop {
                            item_id: tab.item_id,
                            from: tab.from,
                            target: DropTarget::Tab(this.tabs.len()),
                        });
                    }))
                    .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            cx.emit(PaneEvent::ToggleMaximize);
                        }
                    })),
            )
            .children(self.render_header_actions(cx))
            .when(self.maximized, |this| {
                this.child(
                    div().pr(px(2.)).child(
                        IconButton::new("pane-restore", IconName::Minimize2)
                            .tooltip(glint_base::config::label_with_key(
                                "Restore",
                                "glint.maximizeIsland",
                                cx,
                            ))
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(PaneEvent::ToggleMaximize)),
                            ),
                    ),
                )
            })
            .into_any_element()
    }

    /// The active item's icon buttons (VS Code's editor title actions), before the
    /// island's own controls.
    fn render_header_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let actions = self.active_item()?.header_actions(cx);
        if actions.is_empty() {
            return None;
        }
        let buttons: Vec<AnyElement> = actions
            .into_iter()
            .map(|action| {
                let command = action.command;
                IconButton::new(
                    SharedString::from(format!("pane-action-{command}")),
                    action.icon,
                )
                .tooltip(glint_base::config::label_with_key(
                    &action.label,
                    command,
                    cx,
                ))
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(PaneEvent::RunCommand(command.into()))),
                )
                .into_any_element()
            })
            .collect();
        Some(
            glint_ui::action_group()
                .pr(px(2.))
                .children(buttons)
                .into_any_element(),
        )
    }

    fn render_drop_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let zone = self.drop_zone;
        let highlight = zone.map(|zone| {
            // Neutral, like shadcn's focus ring: emerald is not a background.
            let fill = t.surface.hover;
            let border = t.border.focus;
            let base = div()
                .absolute()
                .rounded(t.radius.lg)
                .bg(fill)
                .border_1()
                .border_color(border);
            match zone {
                DropTarget::Split(Direction::Left) => base.top_0().left_0().bottom_0().w_1_2(),
                DropTarget::Split(Direction::Right) => base.top_0().right_0().bottom_0().w_1_2(),
                DropTarget::Split(Direction::Up) => base.top_0().left_0().right_0().h_1_2(),
                DropTarget::Split(Direction::Down) => base.bottom_0().left_0().right_0().h_1_2(),
                _ => base.top_0().left_0().right_0().bottom_0(),
            }
        });
        Some(
            div()
                .id("pane-drop-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p(px(4.))
                .on_drag_move::<DraggedTab>(cx.listener(
                    |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                        let zone = this.zone_for(event.bounds, event.event.position);
                        if zone != this.drop_zone {
                            this.drop_zone = zone;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(|this, tab: &DraggedTab, _, cx| {
                    let target = this.drop_zone.take().unwrap_or(DropTarget::Center);
                    cx.emit(PaneEvent::Drop {
                        item_id: tab.item_id,
                        from: tab.from,
                        target,
                    });
                    cx.notify();
                }))
                .child(div().relative().size_full().children(highlight))
                .into_any_element(),
        )
    }

    /// The placeholder of a pane without tabs. An editor island lists commands as
    /// buttons with the keys of the current keymap (a JetBrains preset shows its
    /// own; config changes refresh every window, so a rebind shows on the next
    /// frame).
    fn render_empty(&self, cx: &mut Context<Self>) -> glint_ui::EmptyState {
        if let PaneKind::Dock(_) = self.kind {
            return glint_ui::EmptyState::new("Empty panel").description("Add a tool with +.");
        }
        EMPTY_EDITOR_COMMANDS.into_iter().fold(
            glint_ui::EmptyState::new("No open editors")
                .description("Open a file from the tree or jump anywhere."),
            |state, (label, command)| {
                state.action_hint(
                    command,
                    label,
                    glint_base::config::key_for_command(command, cx),
                    // The workspace runs it on its own root, whatever has focus.
                    cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(PaneEvent::RunCommand(command.into()))
                    }),
                )
            },
        )
    }
}

impl Pane {
    /// Closes the tab menu now and gives the keyboard back, if the menu has it.
    pub(super) fn close_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_context_menu(cx) {
            self.sync_tab_menu(window, cx);
        }
    }

    /// Makes the open menu follow `context_menu`: builds it, or closes the one that is no
    /// longer open (its tab may be gone).
    fn sync_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let same = match (&self.tab_menu, self.context_menu) {
            (Some(open), Some((item_id, position))) => {
                open.item_id == item_id
                    && open.position == position
                    && self.index_of(item_id).is_some()
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(open) = self.tab_menu.take() {
            open.menu.close(window, cx);
        }
        let Some((item_id, position)) = self.context_menu else {
            return;
        };
        let Some(entries) = self.menu_entries(item_id, cx) else {
            self.context_menu = None;
            return;
        };
        // As git has it when the menu opens.
        let history_dimmed = self.file_history_dimmed(item_id, cx.entity_id(), cx);
        let pane = cx.entity().downgrade();
        let menu = OpenMenu::new(
            window,
            cx,
            |menu, before, window, cx| {
                let menu = fit_menu(menu.min_w(px(240.)), room(window));
                entries
                    .into_iter()
                    .enumerate()
                    .fold(menu, |menu, (ix, entry)| match entry {
                        None => menu.separator(),
                        Some((label, _, TabAction::OpenFileHistory)) if history_dimmed => {
                            let reason = tr!(glint_ui::locale(cx), "Not in git");
                            menu.item(dimmed_row(("tab-menu", ix), label, reason))
                        }
                        Some((label, command, action)) => {
                            menu.item(command_row(("tab-menu", ix), label, command, cx).on_click(
                                before.then(&pane, move |this, _, cx| {
                                    this.context_menu = None;
                                    cx.emit(PaneEvent::TabAction(item_id, action));
                                    cx.notify();
                                }),
                            ))
                        }
                    })
            },
            |this: &mut Self, _| this.context_menu = None,
        );
        self.tab_menu = Some(TabMenu {
            item_id,
            position,
            menu,
        });
    }

    /// The rows of `item_id`'s tab menu; `None` when it has no tab here.
    fn menu_entries(&self, item_id: EntityId, cx: &App) -> Option<Vec<MenuEntry>> {
        let index = self.index_of(item_id)?;
        let locale = glint_ui::locale(cx);
        let has_path = self.tabs[index].item.project_path(cx).is_some();
        let in_editor = self.kind == PaneKind::Editor;
        let mut entries = self.project_window_menu(has_path, in_editor, locale);
        // A panel tab of a tool may show only its icon while another tab is in front.
        if !in_editor && self.tabs[index].item.tool_id(cx).is_some() {
            let icon_only = self.shows_icon_only(index, cx);
            entries.push(None);
            entries.push(Some(if icon_only {
                (tr!(locale, "Show Name"), None, TabAction::IconOnly(false))
            } else {
                (
                    tr!(locale, "Show Icon Only"),
                    None,
                    TabAction::IconOnly(true),
                )
            }));
        }
        Some(entries)
    }

    /// The labels of `item_id`'s tab menu (tests).
    pub fn tab_menu_labels(&self, item_id: EntityId, cx: &App) -> Vec<&'static str> {
        self.menu_entries(item_id, cx)
            .into_iter()
            .flatten()
            .flatten()
            .map(|(label, _, _)| label)
            .collect()
    }

    /// A project window's tab menu.
    fn project_window_menu(
        &self,
        has_path: bool,
        in_editor: bool,
        locale: glint_l10n::Locale,
    ) -> Vec<MenuEntry> {
        // (label, command id whose key the keymap shows, action)
        let mut entries: Vec<MenuEntry> = vec![
            Some((
                tr!(locale, "Close"),
                Some("workbench.action.closeActiveEditor"),
                TabAction::Close,
            )),
            Some((tr!(locale, "Close Others"), None, TabAction::CloseOthers)),
            Some((tr!(locale, "Close Saved"), None, TabAction::CloseSaved)),
            Some((
                tr!(locale, "Close All"),
                in_editor.then_some("workbench.action.closeAllEditors"),
                TabAction::CloseAll,
            )),
            None,
        ];
        if has_path {
            entries.push(Some((
                tr!(locale, "Split Right"),
                Some("workbench.action.splitEditor"),
                TabAction::SplitRight,
            )));
            entries.push(Some((
                tr!(locale, "Split Down"),
                Some("glint.splitDown"),
                TabAction::SplitDown,
            )));
            entries.push(None);
        }
        for (label, dock) in [
            (tr!(locale, "Move to Left Panel"), Dock::Left),
            (tr!(locale, "Move to Bottom Panel"), Dock::Bottom),
            (tr!(locale, "Move to Right Panel"), Dock::Right),
        ] {
            if self.kind != PaneKind::Dock(dock) {
                entries.push(Some((label, None, TabAction::MoveTo(dock))));
            }
        }
        if !in_editor {
            entries.push(Some((
                tr!(locale, "Move to Editor Area"),
                None,
                TabAction::MoveToEditor,
            )));
        }
        if has_path {
            entries.push(None);
            entries.push(Some((
                tr!(locale, "Reveal in Files"),
                None,
                TabAction::RevealInFiles,
            )));
            entries.push(Some((
                tr!(locale, "Open File History"),
                Some("git.viewFileHistory"),
                TabAction::OpenFileHistory,
            )));
        }
        entries
    }
}

/// A tab's open menu.
struct TabMenu {
    item_id: EntityId,
    position: Point<Pixels>,
    menu: OpenMenu,
}

/// Focuses the active item of `pane`.
pub fn focus(pane: &gpui_kit::Entity<Pane>, window: &mut Window, cx: &mut App) {
    let handle = pane.read(cx).focus_target(cx);
    window.focus(&handle, cx);
    pane.update(cx, |_, cx| cx.emit(PaneEvent::GivenKeyboard));
}

/// The drop zone for a relative position (0..1, 0..1) inside an editor island:
/// outer quarters split, the middle moves into the island.
pub fn drop_zone_at(x: f32, y: f32) -> DropTarget {
    let edge = 0.25;
    let distances = [
        (x, Direction::Left),
        (1. - x, Direction::Right),
        (y, Direction::Up),
        (1. - y, Direction::Down),
    ];
    let (distance, direction) = distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((1., Direction::Right));
    if distance < edge {
        DropTarget::Split(direction)
    } else {
        DropTarget::Center
    }
}

/// The parent folders that tell tabs with the same title apart, per tab: the
/// shortest trailing run of folders that differs from every namesake in the strip
/// (`lib.rs  glint-editor/src`). `None` for unique titles and non-file tabs.
pub fn tab_details(tabs: &[Tab], cx: &App) -> Vec<Option<SharedString>> {
    let titles: Vec<SharedString> = tabs.iter().map(|t| t.item.title(cx)).collect();
    let paths: Vec<Option<std::path::PathBuf>> =
        tabs.iter().map(|t| t.item.project_path(cx)).collect();
    let dirs: Vec<Vec<String>> = paths
        .iter()
        .map(|p| {
            p.as_deref()
                .and_then(std::path::Path::parent)
                .map(|parent| {
                    parent
                        .components()
                        .rev()
                        .filter_map(|c| match c {
                            std::path::Component::Normal(name) => {
                                Some(name.to_string_lossy().into_owned())
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    (0..tabs.len())
        .map(|i| {
            paths[i].as_ref()?;
            let namesakes: Vec<usize> = (0..tabs.len())
                .filter(|&j| j != i && paths[j].is_some() && titles[j] == titles[i])
                .filter(|&j| paths[j] != paths[i])
                .collect();
            if namesakes.is_empty() {
                return None;
            }
            let mine = &dirs[i];
            let k = (1..=mine.len()).find(|&k| {
                namesakes
                    .iter()
                    .all(|&j| dirs[j].iter().take(k).ne(mine.iter().take(k)))
            })?;
            let parts: Vec<&str> = mine.iter().take(k).rev().map(String::as_str).collect();
            Some(parts.join("/").into())
        })
        .collect()
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drop_zone = None;
        }
        let t = glint_theme::theme(cx).clone();
        let focused = self.focus.contains_focused(window, cx);
        let mut context = KeyContext::default();
        context.add(match self.kind {
            PaneKind::Editor => PANE_CONTEXT,
            PaneKind::Dock(_) => PANEL_CONTEXT,
        });
        // Cached: a tab-strip change (hover, drag) does not rebuild the item, and an item frame
        // (caret blink) does not rebuild the others. Measured by the performance log while it
        // records.
        let body = self.active_item().map(|item| {
            crate::perf_log::view(
                item.view_name(),
                item.to_any_view()
                    .cached(gpui_kit::StyleRefinement::default().size_full()),
            )
        });
        let above = self
            .above_body
            .as_ref()
            .zip(self.active_item())
            .and_then(|(above, item)| above(item, cx));
        let overlay = self.render_drop_overlay(cx);
        self.sync_tab_menu(window, cx);
        let menu = self
            .tab_menu
            .as_ref()
            .map(|open| open.menu.at(open.position));
        let header = self.render_header(focused, cx);
        self.recheck_tab_overflow(window, cx);
        let empty = self.tabs.is_empty().then(|| self.render_empty(cx));
        div()
            .id(("pane", self.id))
            .key_context(context)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(t.surface.panel)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.panel)
            .shadow(t.shadow.panel.clone())
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary)
            // Entries dragged from the Files tree open in an editor island.
            .when(matches!(self.kind, PaneKind::Editor), |this| {
                let accent = t.accent.primary;
                this.drag_over::<glint_tools::files::DraggedFiles>(move |style, _, _, _| {
                    style.border_color(accent)
                })
                .on_drop(cx.listener(
                    |_, dragged: &glint_tools::files::DraggedFiles, _, cx| {
                        cx.emit(PaneEvent::OpenFiles(dragged.paths.clone()));
                    },
                ))
            })
            .child(header)
            .children(above.map(|above| div().flex_none().child(above)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when_some(body, |this, body| this.child(body))
                    .children(empty)
                    .children(overlay),
            )
            .children(menu)
            .test_support()
    }
}

/// The icon of a tab at work: a small spinner in the muted text color.
fn busy_spinner(cx: &App) -> impl IntoElement {
    glint_ui::spinner(px(12.), glint_theme::theme(cx).text.muted, cx)
}

/// The floating chip shown while a tab is dragged.
struct DraggedTabChip(DraggedTab);

impl Render for DraggedTabChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let leading = match &self.0.icon {
            TabIcon::File(name) => Some(FileIcon::for_path(name).into_any_element()),
            TabIcon::Lucide(name) => Some(icon(*name, px(13.), t.text.primary).into_any_element()),
            TabIcon::LucideAs(name, file) => {
                let color = glint_ui::FileType::from_path(file).color(glint_theme::theme(cx));
                Some(icon(*name, px(13.), color).into_any_element())
            }
            TabIcon::None => None,
            TabIcon::Busy => Some(busy_spinner(cx).into_any_element()),
        };
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .h(t.metrics.tab_height)
            .px(px(10.))
            .rounded(t.radius.md)
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.focus)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.primary)
            .children(leading)
            .child(self.0.title.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_zones_split_on_the_outer_quarters() {
        assert_eq!(drop_zone_at(0.1, 0.5), DropTarget::Split(Direction::Left));
        assert_eq!(drop_zone_at(0.9, 0.5), DropTarget::Split(Direction::Right));
        assert_eq!(drop_zone_at(0.5, 0.05), DropTarget::Split(Direction::Up));
        assert_eq!(drop_zone_at(0.5, 0.95), DropTarget::Split(Direction::Down));
        assert_eq!(drop_zone_at(0.5, 0.5), DropTarget::Center);
        assert_eq!(drop_zone_at(0.3, 0.3), DropTarget::Center);
        // Corners go to the closer edge.
        assert_eq!(drop_zone_at(0.05, 0.2), DropTarget::Split(Direction::Left));
    }
}
