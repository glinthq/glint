//! New Chat's project picker (as the Agents window had it): above a new chat in a window with no
//! folder of its own, "Project ▾" picks the folder the chat starts in, among the open windows'
//! folders, the recent ones and No Folder (the home folder).

use std::path::PathBuf;
use std::rc::Rc;

use glint_agent_ui::agent::AgentView;
use glint_l10n::tr;
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px,
};

/// Finds the chat in front of the editor island the picker is drawn in.
pub type ChatInFront = Rc<dyn Fn(&App) -> Option<Entity<AgentView>>>;

/// Starts a new chat in the picked folder instead (`None`: in no project).
pub type PickProject = Rc<dyn Fn(&Entity<AgentView>, Option<PathBuf>, &mut Window, &mut App)>;

/// The picker of one editor island, drawn above the new chat in front there.
pub struct ProjectPicker {
    chat: ChatInFront,
    pick: PickProject,
}

impl ProjectPicker {
    /// The picker for the new chat that `chat` finds, its choice done by `pick`.
    pub fn new(chat: ChatInFront, pick: PickProject) -> Self {
        Self { chat, pick }
    }

    /// Whether the picker is drawn above `chat` in a window whose own folder is `own`: a new
    /// chat, with nothing said yet, in a window with no folder of its own.
    pub fn is_for(chat: &Entity<AgentView>, own: Option<&std::path::Path>, cx: &App) -> bool {
        own.is_none() && chat.read(cx).takes_a_chat()
    }
}

/// A folder's name as the picker shows it; no folder is "No Folder".
fn folder_name(folder: &Option<PathBuf>, locale: glint_l10n::Locale) -> String {
    match folder {
        Some(folder) => folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.display().to_string()),
        None => tr!(locale, "No Folder").to_string(),
    }
}

/// The folders New Chat can start in: the open windows' and the recent ones, each once.
pub fn choices(cx: &mut App) -> Vec<PathBuf> {
    let mut known: Vec<PathBuf> = Vec::new();
    let recent = glint_base::persistence::load_recent()
        .into_iter()
        .map(|recent| recent.path)
        .filter(|path| path.is_dir());
    for folder in glint_base::windows::open_roots(cx)
        .into_iter()
        .chain(recent)
    {
        if !known.contains(&folder) {
            known.push(folder);
        }
    }
    known
}

impl Render for ProjectPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use glint_kit::button::Button;
        use glint_kit::dropdown_menu::DropdownMenu as _;
        use glint_kit::menu::PopupMenuItem;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        // The chat in front of this island, not of the island in focus.
        let Some(chat) = (self.chat)(cx) else {
            return div();
        };
        let current = chat.read(cx).root().map(std::path::Path::to_path_buf);
        let label = folder_name(&current, locale);
        let pick = self.pick.clone();
        let target = chat.downgrade();
        let button = Button::new("new-chat-project")
            .ghost()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, cx| {
                let locale = glint_ui::locale(cx);
                // Read as the menu opens, not on every frame: the recent list is a file.
                let options: Vec<Option<PathBuf>> = choices(cx)
                    .into_iter()
                    .map(Some)
                    .chain(std::iter::once(None))
                    .collect();
                for choice in &options {
                    let (pick, picked, target) = (pick.clone(), choice.clone(), target.clone());
                    menu = menu.item(
                        PopupMenuItem::new(folder_name(choice, locale))
                            .checked(*choice == current)
                            .on_click(move |_, window, cx| {
                                let Some(chat) = target.upgrade() else {
                                    return;
                                };
                                pick(&chat, picked.clone(), window, cx);
                            }),
                    );
                }
                menu.min_w(px(200.))
            });
        div()
            .debug_selector(|| "new-chat-project-picker".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(10.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(tr!(locale, "Project").to_string())
            .child(button)
    }
}
