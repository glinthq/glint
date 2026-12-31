//! Application bootstrap: frameworks, theme, live configuration, commands, tools,
//! keymap, menus, app-level actions and windows.

use std::path::PathBuf;

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Task};

pub use crate::workspace::windows::{
    LaunchTarget, Opened, open_target, open_window, open_windows, open_workspaces, track_workspace,
    trust_folder, window_options, window_with_root, workspace_root_for,
};
use crate::workspace::windows::{bring_chat_to_front, front_window};
use crate::workspace::{Workspace, WorkspaceOptions};
use glint_base::actions::{
    About, CheckForUpdates, NewWindow, OpenFolder, Quit, RestartToUpdate, ShowReleaseNotes,
};
use glint_base::windows;
use glint_tabs::working_agents::Leaving;

/// Parses command-line arguments (`glint [dir|file]`); flags are ignored.
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> LaunchTarget {
    let Some(arg) = args.into_iter().find(|a| !a.starts_with('-')) else {
        return LaunchTarget::default();
    };
    let path = std::path::absolute(&arg).unwrap_or_else(|_| PathBuf::from(&arg));
    if path.is_file() {
        LaunchTarget {
            root: Some(workspace_root_for(&path)),
            file: Some(path),
        }
    } else if path.is_dir() {
        LaunchTarget {
            root: Some(path),
            file: None,
        }
    } else {
        log::warn!("{} does not exist", path.display());
        LaunchTarget::default()
    }
}

/// Marks that [`init`] gave the Git tools their settings for commit messages.
struct MessageWritingSet;

impl gpui_kit::Global for MessageWritingSet {}

/// The settings that say who writes a commit message for `folder`'s changes: the project's for its
/// own folder (its agent or command and its style), the person's otherwise.
fn message_settings(
    folder: Option<&std::path::Path>,
    cx: &App,
) -> glint_git_ui::git::write_message::Settings {
    let settings = match folder {
        Some(folder) => glint_base::config::settings_for_project(folder, cx),
        None => glint_base::config::settings(cx),
    };
    let glint = &settings.glint;
    glint_git_ui::git::write_message::Settings {
        agent: glint.git_message_agent.clone(),
        command: glint.git_message_command.clone(),
        claude_path: glint.agent_claude_path.clone().unwrap_or_default(),
        codex_path: glint.agent_codex_path.clone().unwrap_or_default(),
        cursor_path: glint.agent_cursor_path.clone().unwrap_or_default(),
        instructions: glint.git_message_instructions.clone(),
    }
}

/// Starts the performance log for the whole run, and the timer that writes its counts
/// each minute.
fn start_perf_log(cx: &mut App) {
    let Some(data) = glint_base::persistence::data_dir() else {
        return;
    };
    let folder = crate::perf_log::folder(&data);
    let started = crate::perf_log::start(&folder, crate::perf_log::Trigger::Environment);
    if let Err(crate::perf_log::NotStarted::Failed(error)) = &started {
        eprintln!("[glint] no performance log: {error}");
    }
    if let Ok(running) = started {
        eprintln!("[glint] performance log: {}", running.path.display());
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(crate::perf_log::TICK).await;
                if !crate::perf_log::is_on() {
                    break;
                }
                crate::perf_log::tick();
            }
        })
        .detach();
    }
}

/// Initializes everything a window needs (idempotent pieces are safe to repeat):
/// GPUI Kit, the theme, the interface's kit, the live configuration, the command hub,
/// the tool registry, key bindings and the menu bar.
pub fn init(cx: &mut App) {
    crate::timing::mark("app running");
    // File icons fall back to the file's language (`main.rs` → Rust).
    glint_ui::set_language_detector(|path| {
        glint_syntax::detect(std::path::Path::new(path)).map(glint_syntax::LanguageId::as_str)
    });
    // Shortcut hints in every UI crate come from the keymap.
    glint_ui::set_command_key_lookup(glint_base::config::key_for_command);
    gpui_kit::init(cx);
    crate::timing::mark("gpui-kit init");
    if !cx.has_global::<glint_base::config::AppConfig>() {
        glint_base::config::init(cx);
    }
    cx.set_global(glint_base::config::Hooks {
        theme: glint_extensions_ui::themes::apply_theme,
        applied: settings_applied,
        keys_changed: glint_project_host::extension_host::settings_changed,
    });
    cx.set_global(glint_base::followers::Followers {
        language: language_changed,
        extensions: |cx| {
            glint_extensions_ui::snippets::reload(cx);
            glint_extensions_ui::mcp_servers::sync(cx);
            crate::workspace::extension_panels::sync(cx);
        },
        extension_code: crate::workspace::extension_panels::sync,
        extensions_read: glint_extensions_ui::extension_updates::schedule,
        store_index: |cx| {
            glint_extensions_ui::extension_updates::index_changed(cx);
        },
        sign_ins: glint_extensions_ui::mcp_servers::sync,
    });
    cx.set_global(glint_project_host::project_host::lsp::ServerHooks(
        glint_project_host::extension_host::hooks,
    ));
    cx.set_global(glint_project_host::extension_host::FrontWindow(|cx| {
        use crate::workspace::windows::{WorkspaceWindow, front_window};
        let (window, workspace) = front_window(cx)?;
        Some((
            window,
            std::rc::Rc::new(WorkspaceWindow(workspace.downgrade())),
        ))
    }));
    crate::timing::mark("config loaded");
    // `GLINT_TIMING=1`: the performance log records until Glint quits.
    if crate::timing::enabled() {
        start_perf_log(cx);
    }
    // The interface language, before anything draws a word.
    crate::locale::init(cx);
    // The agents a chat can talk to, from the settings.
    crate::agents::sync(cx);
    // The person's MCP servers, for every chat.
    glint_extensions_ui::mcp_servers::sync(cx);
    // Who writes commit messages, with a folder's settings.
    if !cx.has_global::<MessageWritingSet>() {
        cx.set_global(MessageWritingSet);
        glint_git_ui::git::write_message::use_settings(message_settings, cx);
    }
    // The dev servers chats start: a worktree's stop before it is removed.
    glint_tabs::preview::init(cx);
    // What the person answered about project servers, and the last reports, kept in the
    // data folder; in memory only when the settings are (tests).
    let kept = cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .and_then(|_| glint_base::persistence::data_dir())
        .map(|dir| dir.join("mcp-servers.json"));
    glint_agent_ui::agent::mcp::load_kept(kept, cx);
    // Comments on changed lines stay until sent or discarded, in the data folder; in memory only
    // when the settings are (tests). A Send names the chat it reaches.
    if cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .and_then(|_| glint_base::persistence::data_dir())
        .is_some()
    {
        glint_git_ui::diff::comments::set_keeper(glint_base::persistence::CommentsKeeper, cx);
        // So do Find Issues' findings, with what became of them.
        glint_git_ui::diff::findings::set_keeper(glint_base::persistence::FindingsKeeper, cx);
    }
    glint_git_ui::diff::set_send_target(review_send_target, cx);
    // The text of chats the lists search, kept in the data folder; in memory only when the settings
    // are (tests). Off, nothing is read and what was kept is deleted.
    let kept = cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .and_then(|_| glint_base::persistence::data_dir())
        .map(|dir| dir.join("chat-search"));
    glint_agent_ui::agent::chat_search::keep_text_in(kept, cx);
    glint_agent_ui::agent::chat_search::set_enabled(
        glint_base::config::settings(cx)
            .glint
            .agent_search_chat_text,
        cx,
    );
    // Forks keep their title and the chat they came from across a restart.
    let forks = cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .and_then(|_| glint_base::persistence::data_dir())
        .map(|dir| dir.join("forks.json"));
    glint_agent_ui::agent::rewind::keep_forks_in(forks, cx);
    glint_agent_ui::agent::rewind::set_worktree_snapshots(
        glint_base::config::settings(cx)
            .glint
            .agent_worktree_snapshots,
        cx,
    );
    // Skills in every agent's chat.
    glint_agent_ui::agent::skills::set_skills(
        glint_base::config::settings(cx).glint.agent_skills,
        cx,
    );
    // What Enter does while a turn runs, and how wide a chat is at most.
    sync_follow_up(cx);
    sync_chat_width(cx);
    // Chats start other chats, and hear what came of them.
    crate::child_chats::init(cx);
    // Chats on machines paired by code.
    crate::machine_chats::init(cx);
    // Every project's main chat, beside the record of those it started.
    glint_tabs::main_chat::init(cx);
    // JetBrains Mono for a Mac without it, before the theme picks its fonts.
    if crate::fonts::install(cx) {
        crate::timing::mark("bundled font");
    }
    // Builds and installs the theme (instead of `glint_theme::init`, which would
    // enumerate all fonts once more).
    glint_extensions_ui::themes::apply_theme(cx);
    crate::timing::mark("theme");
    glint_ui::init(cx);
    // Enter / Escape in the editor; every other key (editor, terminal, tools) comes
    // from the keymap through the command hub.
    glint_editor::init(cx);
    crate::command_lists::init(cx);
    glint_base::tools::init(glint_tabs::items::default_tools(), cx);
    crate::timing::mark("ui + editor keys");
    crate::keymap_bridge::capture_base(cx);
    let report = crate::keymap_bridge::install(cx);
    crate::timing::mark("keymap installed");
    log::debug!(
        "keymap: {} bindings, {} skipped",
        report.installed,
        report.skipped.len()
    );
    crate::menus::register_handlers(cx);
    crate::zoom::init(cx);
    // `https://` images of a Markdown preview and an extension's page.
    cx.set_http_client(std::sync::Arc::new(crate::http::Client::new()));
    // The menu bar (~15 ms of AppKit work) is installed after the first frame;
    // see `menus::install_once`.
    register_app_actions(cx);
    crate::timing::mark("app actions");
}

/// What follows a new interface language: the menu bar is built again, once there is one.
fn language_changed(cx: &mut App) {
    if cx.has_global::<crate::keymap_bridge::InstallReport>() {
        crate::menus::install(cx);
    }
}

/// Makes the application follow `platform` (its keys, labels and window buttons)
/// from now on, and rebinds the keymap when it is already installed. For a pin before
/// start-up, `glint_theme::set_platform` is enough.
pub fn set_platform(platform: glint_theme::Platform, cx: &mut App) {
    glint_theme::set_platform(platform, cx);
    glint_base::config::ensure(cx);
    if glint_base::config::sync_platform(cx)
        && cx.has_global::<crate::keymap_bridge::InstallReport>()
    {
        crate::keymap_bridge::install(cx);
        crate::menus::install(cx);
    }
    cx.refresh_windows();
}

/// Hands the chats what Enter does with a message typed while a turn runs (`glint.agent.followUp`).
fn sync_follow_up(cx: &mut App) {
    use glint_settings::settings::AgentFollowUp;
    let how = match glint_base::config::settings(cx).glint.agent_follow_up {
        AgentFollowUp::Queue => glint_agent::FollowUp::Queue,
        AgentFollowUp::Steer => glint_agent::FollowUp::Steer,
    };
    glint_agent_ui::agent::queue::set_follow_up(how, cx);
}

/// Hands the chats how wide they are at most (`glint.agent.maxWidth`).
fn sync_chat_width(cx: &mut App) {
    let width = glint_base::config::settings(cx).glint.agent_max_width;
    glint_agent_ui::agent::width::set_max_width(width, cx);
}

/// What a change to the settings does to the rest of the application
/// ([`glint_base::config::Hooks::applied`]).
fn settings_applied(effects: glint_base::config::Effects, settings_changed: bool, cx: &mut App) {
    if effects.theme {
        glint_extensions_ui::themes::apply_theme(cx);
    }
    if effects.keymap {
        crate::keymap_bridge::install(cx);
        crate::menus::install(cx);
    }
    // A new interface language re-installs the menus itself.
    if effects.locale {
        crate::locale::apply(cx);
    }
    // An agent added or removed, a registry address changed: the list again. The same for the MCP
    // servers, and for searching chats by their text.
    if settings_changed {
        crate::agents::sync(cx);
        glint_extensions_ui::mcp_servers::sync(cx);
        glint_base::mcp_oauth::settings_changed(cx);
        glint_agent_ui::agent::chat_search::set_enabled(
            glint_base::config::settings(cx)
                .glint
                .agent_search_chat_text,
            cx,
        );
        // Worktree chats' snapshots before each message.
        glint_agent_ui::agent::rewind::set_worktree_snapshots(
            glint_base::config::settings(cx)
                .glint
                .agent_worktree_snapshots,
            cx,
        );
        // Skills in every agent's chat.
        glint_agent_ui::agent::skills::set_skills(
            glint_base::config::settings(cx).glint.agent_skills,
            cx,
        );
        // What Enter does while a turn runs, and how wide a chat is at most.
        sync_follow_up(cx);
        sync_chat_width(cx);
        // Whether agents start chats, and how many.
        crate::child_chats::sync(cx);
        // Whether projects have main chats.
        glint_tabs::main_chat::windows_changed(cx);
        // The app icon's badge, on or off at once.
        crate::attention::sync(cx);
        // An agent's new path: who can write commit messages, looked up again.
        glint_git_ui::git::write_message::settings_changed(cx);
        // Keeping the computer awake, on or off at once.
        crate::awake::sync(cx);
        // The host starts, stops or moves.
        crate::hosting::sync(cx);
    }
}

fn register_app_actions(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &NewWindow, cx| {
        open_window(None, cx).detach();
    });
    // A chat that waits for the person, or finishes, out of sight: a system notification.
    crate::os_notifications::init(bring_chat_to_front, cx);
    // The computer stays awake while an agent works; tests hold nothing.
    crate::awake::init(cx);
    // Git blame's two toggles write the user's settings.
    glint_project_host::blame::init(cx);
    glint_base::updater::use_windows(
        glint_base::updater::Windows {
            open_notes,
            restart,
        },
        cx,
    );
    cx.on_action(|_: &About, cx| crate::brand::show_about(cx));
    cx.on_action(|_: &CheckForUpdates, cx| glint_base::updater::check_now(true, cx));
    cx.on_action(|_: &RestartToUpdate, cx| glint_base::updater::restart_to_update(cx));
    cx.on_action(|_: &ShowReleaseNotes, cx| glint_base::updater::show_release_notes(cx));
    // ⌘O with no window open (or focus outside a workspace).
    cx.on_action(|_: &OpenFolder, cx| {
        let paths = crate::open_panel::prompt_for_paths(
            gpui_kit::PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some("Open".into()),
            },
            cx,
        );
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            cx.update(|cx| {
                let target = parse_args([path.display().to_string()]);
                open_target(target, cx).detach();
            });
        })
        .detach();
    });
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// The product name of the agent whose chat would get `folder`'s comments on changed lines from
/// `window` ("Claude Code"), if a chat is there to get them.
fn review_send_target(
    window: AnyWindowHandle,
    folder: &std::path::Path,
    cx: &App,
) -> Option<gpui_kit::SharedString> {
    let agent = open_windows(cx)
        .into_iter()
        .find(|(handle, _)| *handle == window)
        .and_then(|(_, workspace)| workspace.read(cx).review_target(folder, cx))?;
    Some(agent.product().into())
}

/// ⌘Q: asks each window about its unsaved changes (Cancel keeps the app running),
/// then saves every layout and quits.
fn quit(cx: &mut App) {
    close_everything(None, cx);
}

/// "Restart to Update": closes as quitting does, then starts the app at `app`
/// (the version an update just put there: the bundle on macOS, the executable
/// elsewhere) with the folders that are open now.
pub fn restart(app: PathBuf, cx: &mut App) {
    close_everything(Some(app), cx);
}

/// Asks git's or ssh's question in the window the user is in (the first one
/// otherwise). With no window to ask in, it is cancelled.
fn ask_in_front(request: glint_base::askpass::Request, cx: &mut App) {
    let Some((handle, workspace)) = front_window(cx) else {
        request.answer(None);
        return;
    };
    // A window that is gone drops the question: it is cancelled.
    handle
        .update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.ask_git(request, window, cx))
        })
        .ok();
}

/// Opens the Release Notes tab on `page` in the window the person is in. Deferred, so
/// it also works from inside that window's own event (its palette, a notice's button).
fn open_notes(page: glint_tabs::items::release_notes::NotesPage, cx: &mut App) {
    cx.defer(move |cx| {
        let Some((handle, workspace)) = front_window(cx) else {
            log::info!("release notes: no window");
            return;
        };
        let done = handle.update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.open_release_notes(page, window, cx));
        });
        if done.is_err() {
            log::warn!("release notes: the window closed before they could open");
        }
    });
}

/// The folders to open again after "Restart to Update" (read once: the list is
/// cleared).
fn take_reopen() -> Vec<PathBuf> {
    let mut reopen = Vec::new();
    let taken =
        glint_base::persistence::update_flags(|flags| reopen = std::mem::take(&mut flags.reopen));
    if let Err(error) = taken {
        log::warn!("state.json: {error}");
    }
    reopen.retain(|root| root.is_dir());
    reopen
}

fn close_everything(restart: Option<PathBuf>, cx: &mut App) {
    if windows::is_quitting(cx) {
        return;
    }
    windows::set_quitting(true, cx);
    cx.spawn(async move |cx| {
        // The agents at work, then one question for every unsaved document, whichever window shows
        // it.
        let ask = cx.update(|cx| {
            if restart.is_some() {
                ask_before_restart(cx)
            } else {
                ask_before_quit(cx)
            }
        });
        if !ask.await {
            cx.update(|cx| windows::set_quitting(false, cx));
            return;
        }
        cx.update(|cx| {
            let mut roots = Vec::new();
            for workspace in open_workspaces(cx) {
                workspace.update(cx, |ws, cx| {
                    ws.save_now(cx);
                    roots.extend(ws.root(cx));
                });
            }
            match restart {
                Some(app) => {
                    let saved = glint_base::persistence::update_flags(|flags| flags.reopen = roots);
                    if let Err(error) = saved {
                        log::warn!("state.json: {error}");
                    }
                    cx.set_restart_path(app);
                    cx.restart();
                }
                None => cx.quit(),
            }
        });
    })
    .detach();
}

/// Asks before the app quits: first about the agents still at work ([`working_agents`]),
/// then about unsaved documents. Resolves to whether the app may quit.
///
/// [`working_agents`]: glint_tabs::working_agents
pub fn ask_before_quit(cx: &mut App) -> gpui_kit::Task<bool> {
    ask_before(Leaving::Quit, cx)
}

/// As [`ask_before_quit`], before "Restart to Update".
pub fn ask_before_restart(cx: &mut App) -> gpui_kit::Task<bool> {
    ask_before(Leaving::Restart, cx)
}

fn ask_before(leaving: Leaving, cx: &mut App) -> gpui_kit::Task<bool> {
    // Agents first: Cancel there leaves every document as it was.
    let agents = glint_tabs::working_agents::ask(leaving, cx);
    cx.spawn(async move |cx| {
        if !agents.await {
            return false;
        }
        let inputs = cx.update(|cx| {
            let mut inputs = Vec::new();
            for (_, workspace) in open_windows(cx) {
                workspace.update(cx, |ws, cx| inputs.extend(ws.finish_view_inputs(cx)));
            }
            inputs
        });
        for input in inputs {
            if input.await.is_err() {
                return false;
            }
        }
        cx.update(ask_about_unsaved).await
    })
}

/// Asks once about every unsaved document of every window: every window's, each document once
/// however many tabs show it. Save All saves them (Save As for an untitled one) and stops on a
/// failed or cancelled save; Don't Save goes on; Cancel stops. Resolves to whether the app may
/// quit.
fn ask_about_unsaved(cx: &mut App) -> gpui_kit::Task<bool> {
    let mut seen = std::collections::HashSet::new();
    let mut dirty: Vec<(AnyWindowHandle, Box<dyn glint_base::item::ItemHandle>)> = Vec::new();
    let mut keep =
        |handle: AnyWindowHandle, items: Vec<Box<dyn glint_base::item::ItemHandle>>, cx: &App| {
            for item in items {
                let key = glint_tabs::items::editor::document_of(item.as_ref(), cx)
                    .map(|document| document.entity_id())
                    .unwrap_or_else(|| item.item_id());
                if seen.insert(key) {
                    dirty.push((handle, item));
                }
            }
        };
    for (handle, workspace) in open_windows(cx) {
        let items = workspace.read(cx).dirty_items(cx);
        keep(handle, items, cx);
    }
    if dirty.is_empty() {
        return gpui_kit::Task::ready(true);
    }
    // Asked in the window in front, if it is one of these; else in the first that shows one.
    let active = cx.active_window();
    let ask_in = dirty
        .iter()
        .map(|(handle, _)| *handle)
        .find(|handle| Some(*handle) == active)
        .unwrap_or(dirty[0].0);
    let names: Vec<String> = dirty
        .iter()
        .map(|(_, item)| item.title(cx).to_string())
        .collect();
    let (message, detail, save) = match names.as_slice() {
        [name] => (
            format!("Do you want to save the changes you made to {name}?"),
            "Your changes will be lost if you don't save them.".to_string(),
            "Save",
        ),
        _ => (
            format!(
                "Do you want to save the changes to the following {} files?",
                names.len()
            ),
            format!(
                "{}\n\nYour changes will be lost if you don't save them.",
                names.join("\n")
            ),
            "Save All",
        ),
    };
    let answer = ask_in.update(cx, |_, window, cx| {
        window.prompt(
            gpui_kit::PromptLevel::Warning,
            &message,
            Some(&detail),
            &[save, "Don't Save", "Cancel"],
            cx,
        )
    });
    let Ok(answer) = answer else {
        return gpui_kit::Task::ready(false);
    };
    cx.spawn(async move |cx| {
        match answer.await {
            Ok(0) => {}
            Ok(1) => return true,
            _ => return false,
        }
        // One at a time: an untitled file asks for its path, a conflict whether to
        // overwrite.
        for (handle, item) in dirty {
            let Ok(save) = handle.update(cx, |_, window, cx| item.save(window, cx)) else {
                return false;
            };
            if save.await.is_err() {
                return false;
            }
        }
        true
    })
}

/// The windows of a start: after "Restart to Update" the folders that were open come back,
/// otherwise `target` opens. An Agents window open at the last quit of an older Glint comes
/// back after them once, as a window ([`migrate_agents_window`]). The task gives false when
/// no window could be opened.
pub fn start(target: LaunchTarget, cx: &mut App) -> Task<bool> {
    let reopen = take_reopen();
    let openings: Vec<Task<Opened>> = if target == LaunchTarget::default() && !reopen.is_empty() {
        reopen
            .into_iter()
            .map(|root| open_window(Some(root), cx))
            .collect()
    } else {
        vec![open_target(target, cx)]
    };
    cx.spawn(async move |cx| {
        let mut opened = false;
        for opening in openings {
            opened |= opening.await.is_some();
        }
        if opened {
            let migrated = cx
                .update(|cx| migrate_agents_window(WorkspaceOptions::default(), cx))
                .await;
            if migrated.is_none() {
                cx.update(|cx| restore_no_folder_window(WorkspaceOptions::default(), cx))
                    .await;
            }
        }
        opened
    })
}

/// The window with no folder of its own that was open at the last quit comes back with its tabs,
/// chats and islands, as the Agents window did. The task gives the window, when one was opened (it
/// opens on a later turn of the event loop).
pub fn restore_no_folder_window(
    options: WorkspaceOptions,
    cx: &mut App,
) -> Task<Option<(AnyWindowHandle, Entity<Workspace>)>> {
    match glint_base::persistence::load_no_folder_layout() {
        Some(layout) => open_no_folder_window(layout, options, cx),
        None => Task::ready(None),
    }
}

/// A window with no folder of its own, holding `layout`.
fn open_no_folder_window(
    layout: glint_base::persistence::WorkspaceLayout,
    options: WorkspaceOptions,
    cx: &mut App,
) -> Task<Option<(AnyWindowHandle, Entity<Workspace>)>> {
    let window_options = window_options(cx);
    let opening = gpui_kit::open_window(window_options, cx, move |window, cx| {
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::new(None, options, window, cx);
            workspace.take_layout(&layout, window, cx);
            workspace
        });
        track_workspace(&workspace, window, cx);
        workspace
    });
    cx.spawn(async move |_| match opening.await {
        Ok(opened) => Some(opened),
        Err(error) => {
            log::warn!("a window with no folder: {error}");
            None
        }
    })
}

/// The Agents window open at the last quit of a Glint that still had one comes back once, as a
/// window with no folder of its own holding its islands and tabs; its file is deleted, so the next
/// start does not repeat it (from then on the window is kept as any window with no folder is). The
/// task gives the window, when one was opened.
pub fn migrate_agents_window(
    options: WorkspaceOptions,
    cx: &mut App,
) -> Task<Option<(AnyWindowHandle, Entity<Workspace>)>> {
    let Some(kept) = glint_base::persistence::saved_agents_window() else {
        return Task::ready(None);
    };
    let layout = glint_base::persistence::agents_window_layout(&kept);
    let opening = open_no_folder_window(layout, options, cx);
    cx.spawn(async move |_| {
        let opened = opening.await?;
        // Only once the window is open: the file stays when it could not be, and the next
        // start tries again.
        glint_base::persistence::forget_agents_window();
        Some(opened)
    })
}

/// Runs the application (the `glint` binary).
pub fn run(target: LaunchTarget) {
    // The real app: Chats has Codex's and Cursor's chats of a folder the first time it lists
    // them (tests and screenshots do not start those CLIs unasked).
    glint_agent_ui::agent::read_chats_ahead(true);
    // Changes shows the branch's pull request (the GitHub CLI's).
    glint_agent_ui::changes::ask_github(true);
    // Git's hooks and agents' CLIs find `npm`, `node` and the rest as a terminal does: the
    // login shell's `PATH`, asked now in the background, before any folder opens.
    glint_base::project::use_login_path();
    gpui_kit::application()
        .with_assets(crate::assets::AppAssets)
        .run(move |cx| {
            crate::brand::install_app_icon();
            init(cx);
            // A sound and the app icon's badge for chats that need the person; tests and
            // screenshots play and show nothing.
            crate::attention::use_system(cx);
            // Every window of the app is a workspace's (one kind of window).
            cx.observe_new::<Workspace>(|_, _, cx| cx.defer(crate::attention::window_opened))
                .detach();
            // The system's idle-sleep hold while an agent works.
            crate::awake::use_system(cx);
            // This computer as a host for another Glint, as glint.host.* say.
            crate::hosting::use_system(cx);
            crate::machine_chats::use_system(cx);
            // Before any folder opens: its git asks for passwords here.
            glint_base::askpass::init(ask_in_front, cx);
            // Glint's own MCP sign-ins, kept fresh.
            glint_base::mcp_oauth::init(cx);
            glint_base::config::start_watching(cx);
            // The crash hook writes as glint.crashReports.write says.
            crate::crash_notice::init(cx);
            // Extensions' and the user's snippets, read in the background.
            glint_extensions_ui::snippets::reload(cx);
            // Glint's own extensions, read in the background; the windows' servers, themes and
            // snippets follow when they are.
            glint_base::extensions::load_glint_extensions(cx);
            // Open VSX's most downloaded themes kept from the last run, read in
            // the background: the Extensions view shows them at once.
            glint_extensions_ui::open_vsx::load(glint_extensions_ui::open_vsx::cache_dir(), cx);
            let starting = start(target, cx);
            cx.spawn(async move |cx| {
                if !starting.await {
                    cx.update(|cx| cx.quit());
                } else {
                    // Once a window is open: the report a panic left last time.
                    cx.update(crate::crash_notice::offer_on_start);
                }
            })
            .detach();
            glint_base::updater::init(cx);
            // Open… shows a panel made ahead of time (tests keep GPUI's own).
            crate::open_panel::keep_ready(cx);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_targets() {
        let dir = glint_platform::temp::run_dir("glint-app-launch");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("repo/.git")).expect("dirs");
        std::fs::create_dir_all(dir.join("repo/src")).expect("dirs");
        std::fs::write(dir.join("repo/src/main.rs"), "fn main() {}\n").expect("file");
        std::fs::write(dir.join("loose.txt"), "x").expect("file");

        let target = parse_args([
            "--flag".to_string(),
            dir.join("repo/src/main.rs").display().to_string(),
        ]);
        assert_eq!(target.root.as_deref(), Some(dir.join("repo").as_path()));
        assert_eq!(
            target.file.as_deref(),
            Some(dir.join("repo/src/main.rs").as_path())
        );

        let target = parse_args([dir.join("repo").display().to_string()]);
        assert_eq!(target.root.as_deref(), Some(dir.join("repo").as_path()));
        assert_eq!(target.file, None);

        assert_eq!(workspace_root_for(&dir.join("loose.txt")), dir);
        assert_eq!(parse_args(Vec::<String>::new()), LaunchTarget::default());
        assert_eq!(
            parse_args([dir.join("missing").display().to_string()]),
            LaunchTarget::default()
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
