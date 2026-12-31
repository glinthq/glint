//! Tab contents: editor tabs ([`editor`]), the glint-tools views behind the tab seam
//! ([`tools`]: Files, Git, Search, Structure, Problems, diffs, welcome, onboarding,
//! settings), the terminal, the Run placeholder, and the Extensions tab
//! ([`extensions`]).

pub mod compare;
mod drawing;
pub mod editor;
pub mod extension_page;
pub mod extension_panel;
pub mod extension_view;
pub mod extensions;
pub mod log;
pub mod markdown_preview;
pub mod media;
pub mod placeholder;
pub mod release_notes;
pub mod remote_file;
pub mod revision;
pub mod terminal;
pub mod tools;
mod viewer;
pub mod work;

use gpui_kit::AppContext as _;

use glint_base::item::ItemHandle;
use glint_base::tools::{ToolDescriptor, ToolId};

/// The tool constructors: the real glint-tools views, the terminal and a Run
/// placeholder.
pub fn default_tools() -> Vec<ToolDescriptor> {
    vec![
        ToolDescriptor::new(ToolId::Files, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::FilesItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Git, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::GitItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Search, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::SearchItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Structure, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::StructureItem::new(&ctx, window, cx)))
                as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Problems, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::ProblemsItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
            let cwd = ctx
                .project
                .as_ref()
                .map(|p| p.read(cx).root().to_path_buf());
            let settings = ctx.settings.clone();
            Box::new(cx.new(|cx| terminal::TerminalTool::spawn(cwd, &settings, window, cx)))
                as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Agent, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::AgentItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Changes, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::ChangesItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Actions, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| tools::ActionsItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        // Listed with the tools; a project window builds it itself, with what
        // it knows (`Workspace::build_tool`).
        ToolDescriptor::new(ToolId::Extensions, |ctx, _window, cx| {
            let project = ctx.project.clone();
            Box::new(
                cx.new(|cx| placeholder::PlaceholderTool::new(ToolId::Extensions, project, cx)),
            ) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Work, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| work::WorkItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Task, |ctx, window, cx| {
            let ctx = ctx.clone();
            Box::new(cx.new(|cx| work::TaskItem::new(&ctx, window, cx))) as Box<dyn ItemHandle>
        }),
        // Every project's chats.
        ToolDescriptor::new(ToolId::Chats, |_, window, cx| {
            Box::new(cx.new(|cx| crate::chats::ChatsList::new(window, cx))) as Box<dyn ItemHandle>
        }),
        ToolDescriptor::new(ToolId::Run, |ctx, _window, cx| {
            let project = ctx.project.clone();
            Box::new(cx.new(|cx| placeholder::PlaceholderTool::new(ToolId::Run, project, cx)))
                as Box<dyn ItemHandle>
        }),
    ]
}
