//! The application's menus, mirroring the main commands.
//!
//! On macOS they are the native menu bar: key equivalents come from the installed
//! GPUI keymap, so they follow `keymap.json`; [`install`] runs again after every
//! rebind. Windows and Linux have no menu bar of the system's: there the same
//! tree, without what only macOS has (the application menu, Services, Hide), opens
//! from the ☰ button of the title bar (the workspace draws it from [`menus`]).

use glint_l10n::{Locale, tr};
use glint_theme::Platform;
use gpui_kit::{App, Menu, MenuItem, OsAction, SystemMenuType};

use glint_base::actions::*;

gpui_kit::actions!(
    app,
    [
        /// Hide Glint.
        Hide,
        /// Hide other applications.
        HideOthers,
        /// Show all applications.
        ShowAll,
    ]
);

/// The menus as `platform` has them, in `locale` (pure description; also used by
/// tests). Names stay as they are: the Glint menu, Git.
///
/// macOS has the application menu first (About, Settings, Services, Hide, Quit)
/// and a Window menu. Elsewhere those items live where Windows and Linux
/// applications keep them: Settings and Exit at the end of File, the window's
/// notifications in View, About and Check for Updates in Help.
pub fn menus(platform: Platform, locale: Locale) -> Vec<Menu> {
    let mac = platform.is_mac();
    let mut menus = Vec::new();
    if mac {
        menus.push(Menu::new("Glint").items([
            MenuItem::action(tr!(locale, "About Glint"), About),
            MenuItem::action(tr!(locale, "Check for Updates…"), CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action(tr!(locale, "Settings…"), OpenSettings),
            MenuItem::action(tr!(locale, "Settings (JSON)"), OpenSettingsJson),
            MenuItem::action(tr!(locale, "Keyboard Shortcuts (JSON)"), OpenKeymap),
            MenuItem::action(tr!(locale, "Import from Another Editor…"), ImportSettings),
            MenuItem::action(tr!(locale, "Color Theme…"), SelectColorTheme),
            MenuItem::action(tr!(locale, "File Icon Theme…"), SelectIconTheme),
            MenuItem::action(tr!(locale, "Toggle Light/Dark Theme"), ToggleLightDark),
            MenuItem::separator(),
            MenuItem::os_submenu(tr!(locale, "Services"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(tr!(locale, "Hide Glint"), Hide),
            MenuItem::action(tr!(locale, "Hide Others"), HideOthers),
            MenuItem::action(tr!(locale, "Show All"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(
                glint_l10n::platform_word(locale, platform.quit_label()),
                Quit,
            ),
        ]));
    }

    let mut file = vec![
        MenuItem::action(tr!(locale, "New File"), NewUntitledFile),
        MenuItem::action(tr!(locale, "New Window"), NewWindow),
        MenuItem::action(tr!(locale, "Open…"), OpenFolder),
        MenuItem::action(tr!(locale, "Open Recent…"), OpenRecent),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Save"), Save),
        MenuItem::action(tr!(locale, "Save As…"), SaveAs),
        MenuItem::action(tr!(locale, "Save All"), SaveAll),
        MenuItem::action(tr!(locale, "Revert File"), RevertFile),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Close Tab"), CloseActiveItem),
        MenuItem::action(tr!(locale, "Reopen Closed Tab"), ReopenClosedItem),
        MenuItem::action(tr!(locale, "Close Window"), CloseWindow),
    ];
    if !mac {
        file.extend([
            MenuItem::separator(),
            MenuItem::action(tr!(locale, "Settings…"), OpenSettings),
            MenuItem::action(tr!(locale, "Keyboard Shortcuts (JSON)"), OpenKeymap),
            MenuItem::action(tr!(locale, "Color Theme…"), SelectColorTheme),
            MenuItem::action(tr!(locale, "File Icon Theme…"), SelectIconTheme),
            MenuItem::action(tr!(locale, "Import from Another Editor…"), ImportSettings),
            MenuItem::separator(),
            MenuItem::action(
                glint_l10n::platform_word(locale, platform.quit_label()),
                Quit,
            ),
        ]);
    }
    menus.push(Menu::new(tr!(locale, "File")).items(file));

    menus.push(Menu::new(tr!(locale, "Edit")).items([
        MenuItem::os_action(tr!(locale, "Undo"), Undo, OsAction::Undo),
        MenuItem::os_action(tr!(locale, "Redo"), Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action(tr!(locale, "Cut"), Cut, OsAction::Cut),
        MenuItem::os_action(tr!(locale, "Copy"), Copy, OsAction::Copy),
        MenuItem::os_action(tr!(locale, "Paste"), Paste, OsAction::Paste),
        MenuItem::os_action(tr!(locale, "Select All"), SelectAll, OsAction::SelectAll),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Find in Files"), FindInFiles),
    ]));
    menus.push(Menu::new(tr!(locale, "Selection")).items([
        MenuItem::action(
            tr!(locale, "Expand Selection"),
            glint_editor::actions::ExpandSelection,
        ),
        MenuItem::action(
            tr!(locale, "Shrink Selection"),
            glint_editor::actions::ShrinkSelection,
        ),
        MenuItem::separator(),
        MenuItem::action(
            tr!(locale, "Add Cursor Above"),
            glint_editor::actions::AddCursorAbove,
        ),
        MenuItem::action(
            tr!(locale, "Add Cursor Below"),
            glint_editor::actions::AddCursorBelow,
        ),
        MenuItem::action(
            tr!(locale, "Add Next Occurrence"),
            glint_editor::actions::SelectNextOccurrence,
        ),
        MenuItem::action(
            tr!(locale, "Select All Occurrences"),
            glint_editor::actions::SelectAllOccurrences,
        ),
        MenuItem::separator(),
        MenuItem::action(
            tr!(locale, "Move Line Up"),
            glint_editor::actions::MoveLinesUp,
        ),
        MenuItem::action(
            tr!(locale, "Move Line Down"),
            glint_editor::actions::MoveLinesDown,
        ),
        MenuItem::action(
            tr!(locale, "Copy Line Down"),
            glint_editor::actions::CopyLinesDown,
        ),
        MenuItem::action(
            tr!(locale, "Toggle Line Comment"),
            glint_editor::actions::ToggleLineComment,
        ),
    ]));

    let mut view = vec![
        MenuItem::action(tr!(locale, "Command Palette…"), ShowCommands),
        MenuItem::action(tr!(locale, "Tools…"), ShowTools),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Left Panel"), ToggleLeftPanel),
        MenuItem::action(tr!(locale, "Bottom Panel"), ToggleBottomPanel),
        MenuItem::action(tr!(locale, "Right Panel"), ToggleRightPanel),
        MenuItem::action(tr!(locale, "Terminal"), ToggleTerminal),
        MenuItem::action(tr!(locale, "New Terminal"), NewTerminal),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Files"), FocusFiles),
        MenuItem::action("Git", FocusGit),
        MenuItem::action(tr!(locale, "Problems"), FocusProblems),
        MenuItem::action(
            tr!(locale, "Machines"),
            crate::workspace::machines_page::MachinesShow,
        ),
    ];
    if !mac {
        // macOS keeps it in the Window menu.
        view.push(MenuItem::action(
            tr!(locale, "Notifications"),
            ToggleNotifications,
        ));
    }
    view.extend([
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Split Right"), SplitRight),
        MenuItem::action(tr!(locale, "Split Down"), SplitDown),
        MenuItem::action(tr!(locale, "Maximize Island"), ToggleMaximize),
        MenuItem::action(
            if mac {
                tr!(locale, "Enter Full Screen")
            } else {
                tr!(locale, "Full Screen")
            },
            ToggleFullScreen,
        ),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Zoom In"), ZoomIn),
        MenuItem::action(tr!(locale, "Zoom Out"), ZoomOut),
        MenuItem::action(tr!(locale, "Reset Zoom"), ZoomReset),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Word Wrap"), ToggleWordWrap),
    ]);
    menus.push(Menu::new(tr!(locale, "View")).items(view));

    menus.push(Menu::new(tr!(locale, "Go")).items([
        MenuItem::action(tr!(locale, "Go to File…"), QuickOpen),
        MenuItem::action(tr!(locale, "Go to Line…"), GoToLine),
        MenuItem::action(tr!(locale, "Go to Symbol in File…"), GoToSymbolInFile),
        MenuItem::action(
            tr!(locale, "Go to Symbol in Workspace…"),
            GoToSymbolInWorkspace,
        ),
        MenuItem::separator(),
        MenuItem::action(tr!(locale, "Next Tab"), ActivateNextItem),
        MenuItem::action(tr!(locale, "Previous Tab"), ActivatePreviousItem),
        MenuItem::action(tr!(locale, "Focus Editor"), FocusEditor),
        MenuItem::action(tr!(locale, "Reveal in Files"), RevealInFiles),
    ]));
    if mac {
        menus.push(Menu::new(tr!(locale, "Window")).items([
            MenuItem::action(tr!(locale, "Minimize"), MinimizeWindow),
            MenuItem::action(tr!(locale, "Zoom"), ZoomWindow),
            MenuItem::separator(),
            MenuItem::action(tr!(locale, "Notifications"), ToggleNotifications),
        ]));
    }

    let mut help = vec![
        MenuItem::action(tr!(locale, "Welcome"), ShowWelcome),
        MenuItem::action(tr!(locale, "Get Started"), ShowOnboarding),
    ];
    if !mac {
        help.extend([
            MenuItem::separator(),
            MenuItem::action(tr!(locale, "Check for Updates…"), CheckForUpdates),
            MenuItem::action(tr!(locale, "About Glint"), About),
        ]);
    }
    menus.push(Menu::new(tr!(locale, "Help")).items(help));
    menus
}

/// Installs (or refreshes) the menu bar. Only macOS has one; elsewhere this
/// records that the menus are current and the title bar's ☰ shows them.
pub fn install(cx: &mut App) {
    INSTALLED.store(true, std::sync::atomic::Ordering::SeqCst);
    let platform = glint_theme::platform(cx);
    if platform.is_mac() {
        let locale = glint_ui::locale(cx);
        cx.set_menus(menus(platform, locale));
        // GPUI hands AppKit its Window menu only when the menu is named "Window" in English, and
        // never names a Help menu: a translated one is handed over here, so the list of open
        // windows and Help's search stay.
        #[cfg(target_os = "macos")]
        if locale != Locale::En {
            let (window, help) = system_menu_titles(locale);
            appkit::hand_over(window, help);
        }
    }
}

/// The titles of the menus AppKit keeps items of its own in, in `locale`: the
/// Window menu (the list of open windows) and the Help menu (its search field).
pub fn system_menu_titles(locale: Locale) -> (&'static str, &'static str) {
    (tr!(locale, "Window"), tr!(locale, "Help"))
}

#[cfg(target_os = "macos")]
mod appkit {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    /// Makes the menu bar's menu titled `window` AppKit's Window menu and the one
    /// titled `help` its Help menu.
    pub(super) fn hand_over(window: &str, help: &str) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(bar) = app.mainMenu() else {
            return;
        };
        for ix in 0..bar.numberOfItems() {
            let Some(item) = bar.itemAtIndex(ix) else {
                continue;
            };
            let Some(menu) = item.submenu() else {
                continue;
            };
            let title = item.title().to_string();
            if title == window {
                app.setWindowsMenu(Some(&menu));
            } else if title == help {
                app.setHelpMenu(Some(&menu));
            }
        }
    }
}

static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Installs the menu bar unless it already is (called after the first frame so
/// startup does not wait for AppKit's menu construction).
pub fn install_once(cx: &mut App) {
    if !INSTALLED.load(std::sync::atomic::Ordering::SeqCst) {
        install(cx);
    }
}

/// Registers handlers for the app menu's own actions (once). They are macOS's:
/// GPUI's Windows backend has no "hide other applications" at all.
pub fn register_handlers(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(menus: &[Menu]) -> Vec<&str> {
        menus.iter().map(|m| m.name.as_ref()).collect()
    }

    fn items(menu: &Menu) -> Vec<&str> {
        menu.items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                _ => None,
            })
            .collect()
    }

    /// Windows and Linux: no application menu, no Services or Hide; what was in
    /// it has a home in File and Help.
    #[test]
    fn windows_and_linux_menus_have_no_macos_items() {
        for platform in [Platform::Windows, Platform::Linux] {
            let menus = menus(platform, Locale::En);
            assert_eq!(
                names(&menus),
                ["File", "Edit", "Selection", "View", "Go", "Help"],
                "{platform}"
            );
            for menu in &menus {
                assert!(
                    !menu
                        .items
                        .iter()
                        .any(|item| matches!(item, MenuItem::SystemMenu(_))),
                    "{platform}: {} has a system menu",
                    menu.name
                );
                for name in items(menu) {
                    assert!(!name.starts_with("Hide"), "{platform}: {name}");
                    assert_ne!(name, "Show All", "{platform}");
                }
            }
            let file = items(&menus[0]);
            assert!(file.contains(&"Settings…"), "{platform}: {file:?}");
            assert_eq!(file.last(), Some(&platform.quit_label()), "{platform}");
            let help = items(menus.last().expect("help"));
            assert!(help.contains(&"About Glint") && help.contains(&"Check for Updates…"));
            let view = items(&menus[3]);
            assert!(view.contains(&"Notifications") && view.contains(&"Full Screen"));
        }
        assert_eq!(
            items(&menus(Platform::Windows, Locale::En)[0]).last(),
            Some(&"Exit"),
            "Windows says Exit"
        );
        assert_eq!(
            items(&menus(Platform::Linux, Locale::En)[0]).last(),
            Some(&"Quit")
        );
    }

    /// In Russian, no menu and no item keeps its English words on any platform, except names; the
    /// platform words keep their system.
    #[test]
    fn russian_menus() {
        // Names, the same in every language.
        const NAMES: [&str; 2] = ["Glint", "Git"];
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let english = menus(platform, Locale::En);
            let russian = menus(platform, Locale::Ru);
            assert_eq!(english.len(), russian.len(), "{platform}");
            for (en, ru) in english.iter().zip(&russian) {
                if !NAMES.contains(&en.name.as_ref()) {
                    assert_ne!(en.name, ru.name, "{platform}: the menu {}", en.name);
                }
                let (en_items, ru_items) = (items(en), items(ru));
                assert_eq!(en_items.len(), ru_items.len(), "{platform}: {}", en.name);
                for (en_item, ru_item) in en_items.iter().zip(&ru_items) {
                    if NAMES.contains(en_item) {
                        assert_eq!(en_item, ru_item);
                        continue;
                    }
                    assert_ne!(en_item, ru_item, "{platform}: {} › {en_item}", en.name);
                    assert!(
                        ru_item
                            .chars()
                            .any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap_or(c))),
                        "{platform}: {} › {ru_item} has no Russian word",
                        en.name
                    );
                }
            }
        }
        let quit = |platform| {
            items(
                menus(platform, Locale::Ru)
                    .iter()
                    .find(|m| {
                        m.name.as_ref()
                            == match platform {
                                Platform::Mac => "Glint",
                                _ => "Файл",
                            }
                    })
                    .expect("the menu with Quit"),
            )
            .last()
            .map(|s| s.to_string())
        };
        assert_eq!(quit(Platform::Mac).as_deref(), Some("Завершить Glint"));
        assert_eq!(quit(Platform::Windows).as_deref(), Some("Выход"));
        assert_eq!(quit(Platform::Linux).as_deref(), Some("Завершить"));

        // AppKit is handed two of them by their names.
        for locale in [Locale::En, Locale::Ru] {
            let menus = menus(Platform::Mac, locale);
            let (window, help) = system_menu_titles(locale);
            assert_eq!(names(&menus)[menus.len() - 2..], [window, help]);
        }
    }
}
