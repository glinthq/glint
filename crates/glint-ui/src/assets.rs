//! Asset source for Glint: GPUI Kit's default icon bundle plus the extra Lucide
//! icons Glint's chrome uses (zap, git-branch, terminal, layout grid, …), the
//! logo's artwork (`brand/…`, see [`crate::Logo`]) and the agents' marks
//! (`agents/…`, see [`crate::AgentMark`]).
//!
//! Kit's [`gpui_kit::assets::Assets`] embeds only ~100 default icons. Glint
//! components reference a few more; [`Assets`] serves both, so pass it to the
//! application (or to a headless context) instead of the Kit bundle:
//!
//! ```ignore
//! gpui_kit::application().with_assets(glint_ui::Assets).run(|cx| { /* … */ });
//! ```
//!
//! Any other Lucide icon can be named through [`IconName`], but it only renders
//! when the asset source provides it; add it to the list below first.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

pub use gpui_kit::assets::{IconName, IconNamed};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Zap,
        GitBranch,
        GitCommitHorizontal,
        GitCompare,
        Grid3x3,
        LayoutGrid,
        Terminal,
        X,
        OctagonX,
        Files,
        FileCode,
        ListTree,
        CornerDownLeft,
        TextSearch,
        Command,
        Braces,
        Hash,
        Bug,
        Package,
        Wrench,
        Code,
        CircleDot,
        Dot,
        ArrowUpDown,
        Maximize2,
        PanelBottomDashed,
        PanelLeftDashed,
        PanelRightDashed,
        FolderTree,
        Clock,
        RefreshCw,
        Keyboard,
        Sparkles,
        Lock,
        List,
        GitPullRequest,
        FileDiff,
        // The Markdown preview: its tab, a missing image, GitHub's alerts.
        BookOpenText,
        ImageOff,
        Lightbulb,
        MessageSquareWarning,
        OctagonAlert,
        Blocks,
        ListFilter,
        // MCP servers: the window, the project card, a server's question.
        Server,
        MessageCircle,
        // Following the agent through its files.
        Crosshair,
        // A chat's goal.
        Target,
        // New Chat, at the top of Chats.
        SquarePen,
        // A question in an extension's panel, and what can be done with its row.
        Archive,
        Circle,
        SquareCheck,
        // An editable view's tools.
        Hand,
        Frame,
        StickyNote,
        PaintBucket,
        MousePointer2,
        Diamond,
        MoveUpRight,
        Pencil,
        Type,
        Eraser,
        Trash,
        RotateCcw,
    ]
);

/// Kit's default icons plus the ones above, the logo's artwork, the agents' marks and the files'
/// icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = crate::logo::file(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = crate::agent_mark::file(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = crate::file_icon::file(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        for extra in ExtraIcons.list(path)? {
            if !all.contains(&extra) {
                all.push(extra);
            }
        }
        for (brand, _) in crate::logo::FILES {
            if brand.starts_with(path) {
                all.push(SharedString::new_static(brand));
            }
        }
        for (mark, _) in crate::agent_mark::FILES {
            if mark.starts_with(path) {
                all.push(SharedString::new_static(mark));
            }
        }
        all.extend(
            crate::file_icon::files()
                .filter(|file| file.starts_with(path))
                .map(SharedString::from),
        );
        Ok(all)
    }
}
