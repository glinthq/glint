//! Tools and the tool registry.
//!
//! A tool is anything that lives in an island tab and is not an editor: Files, Git,
//! Search, Structure, Problems, Terminal, Run, Agent. Each has a stable [`ToolId`] and a
//! constructor in the [`ToolRegistry`] (a GPUI global). The shell creates tool
//! instances only through the registry (`glint_tabs::items::default_tools` registers
//! the glint-tools adapters); anything can replace a tool by id:
//!
//! ```ignore
//! glint_base::tools::register(ToolDescriptor::new(ToolId::Git, |ctx, window, cx| {
//!     let ctx = ctx.clone();
//!     Box::new(cx.new(|cx| GitItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
//! }), cx);
//! ```

use std::rc::Rc;
use std::sync::Arc;

use glint_settings::Settings;
use glint_ui::IconName;
use gpui_kit::{App, Entity, Global, SharedString, Window};

use crate::item::ItemHandle;
use crate::project::ProjectState;
pub use crate::tool_id::{Dock, ToolId};

/// What a tool constructor gets.
#[derive(Clone)]
pub struct ToolContext {
    /// The open project (shared state: tree options, index, git status, watcher events).
    pub project: Option<Entity<ProjectState>>,
    /// Effective settings at creation time.
    pub settings: Arc<Settings>,
    /// The window's GitHub Actions (the repository's runs), for the Actions tool.
    pub github: Option<Entity<crate::github::GitHubActions>>,
}

/// Builds a tool instance.
pub type ToolBuilder = Rc<dyn Fn(&ToolContext, &mut Window, &mut App) -> Box<dyn ItemHandle>>;

/// A registered tool.
#[derive(Clone)]
pub struct ToolDescriptor {
    /// Id.
    pub id: ToolId,
    /// Title in the Tools popup.
    pub title: SharedString,
    /// Icon.
    pub icon: IconName,
    /// Where new instances open.
    pub dock: Dock,
    /// Constructor.
    pub build: ToolBuilder,
}

impl ToolDescriptor {
    /// A descriptor with the tool's default title, icon and dock.
    pub fn new(
        id: ToolId,
        build: impl Fn(&ToolContext, &mut Window, &mut App) -> Box<dyn ItemHandle> + 'static,
    ) -> Self {
        Self {
            id,
            title: id.title().into(),
            icon: id.icon(),
            dock: id.default_dock(),
            build: Rc::new(build),
        }
    }
}

/// Tool id → constructor (a GPUI global).
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: Vec<ToolDescriptor>,
}

impl Global for ToolRegistry {}

impl ToolRegistry {
    /// Adds or replaces a tool.
    pub fn register(&mut self, descriptor: ToolDescriptor) {
        match self.tools.iter_mut().find(|t| t.id == descriptor.id) {
            Some(existing) => *existing = descriptor,
            None => self.tools.push(descriptor),
        }
        self.tools.sort_by_key(|t| t.id);
    }

    /// A tool's descriptor.
    pub fn get(&self, id: ToolId) -> Option<&ToolDescriptor> {
        self.tools.iter().find(|t| t.id == id)
    }

    /// Every registered tool, in catalogue order.
    pub fn iter(&self) -> impl Iterator<Item = &ToolDescriptor> {
        self.tools.iter()
    }

    /// Builds an instance of `id`.
    pub fn build(
        &self,
        id: ToolId,
        ctx: &ToolContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Box<dyn ItemHandle>> {
        let build = self.get(id)?.build.clone();
        Some(build(ctx, window, cx))
    }
}

/// Installs the built-in tools (`glint_tabs::items::default_tools`: the glint-tools views (Files,
/// Git, Search, Structure, Problems), the terminal and a Run placeholder) (idempotent; keeps tools
/// registered earlier, e.g. a display-only terminal in screenshots).
pub fn init(defaults: Vec<ToolDescriptor>, cx: &mut App) {
    if !cx.has_global::<ToolRegistry>() {
        cx.set_global(ToolRegistry::default());
    }
    let registry = cx.global_mut::<ToolRegistry>();
    for tool in defaults {
        if registry.get(tool.id).is_none() {
            registry.register(tool);
        }
    }
}

/// Registers (or replaces) a tool constructor.
pub fn register(descriptor: ToolDescriptor, cx: &mut App) {
    if !cx.has_global::<ToolRegistry>() {
        cx.set_global(ToolRegistry::default());
    }
    cx.global_mut::<ToolRegistry>().register(descriptor);
}
