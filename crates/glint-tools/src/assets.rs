//! Asset source for the tool views: [`glint_ui::Assets`] plus the extra Lucide
//! icons the tools use (trash, file-plus, archive, regex, …).
//!
//! `glint_ui::Assets` embeds GPUI Kit's default icons and the icons of Glint's
//! chrome. The tools need a few more; [`Assets`] serves all three sets, so an
//! application that hosts the tools passes it instead of `glint_ui::Assets`:
//!
//! ```ignore
//! gpui_kit::application().with_assets(glint_tools::Assets).run(|cx| { /* … */ });
//! ```

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

pub use glint_ui::IconName;

gpui_kit::assets::icon_assets!(
    ToolIcons,
    [
        Trash,
        FilePlus,
        FolderPlus,
        Archive,
        ArchiveRestore,
        CloudUpload,
        ChevronsDownUp,
        FileDiff,
        Columns2,
        Rows2,
        Regex,
        WholeWord,
        Lightbulb,
        Download,
        FolderGit2,
        CircleMinus,
        CirclePlus,
        Pencil,
        RotateCcw,
        Monitor,
        ArrowUpFromLine,
        ArrowDownToLine,
        GitMerge,
        ListFilter,
        ReplaceAll,
        Brain,
        FilePen,
        Globe,
        Bot,
        ListTodo,
        ArrowUp,
        Square,
        FolderSearch,
        CircleCheck,
        CircleDashed,
        Circle,
        ShieldCheck,
        Paperclip,
        SquareSlash,
        Layers,
        Mic,
        Check,
        Copy,
        Play,
        Cloud,
        Tag,
        Target,
        ArrowDownToDot,
        Workflow,
        CircleSlash,
        // Ultracode and a Workflow run.
        Network,
        Unplug,
        ScrollText,
        KeyRound,
        ListRestart,
        CircleStop,
        Lock,
        SquareKanban,
        Contrast,
        // A chat that goes on in another agent.
        ArrowRightLeft,
        // A task's roles.
        FlaskConical,
        Hammer,
        ShieldCheck,
    ]
);

/// [`glint_ui::Assets`] plus the tools' icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ToolIcons.load(path)? {
            return Ok(Some(bytes));
        }
        glint_ui::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = glint_ui::Assets.list(path)?;
        for extra in ToolIcons.list(path)? {
            if !all.contains(&extra) {
                all.push(extra);
            }
        }
        Ok(all)
    }
}
