//! The interface in Russian. The command palette and the menus, the `locale` setting applied at
//! once, Configure Display Language. A test chooses its language through the settings, as a person
//! does, so none depends on the machine's.

extern crate gpui_kit as gpui;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_l10n::Locale;
use glint_pickers::popup::{CommandEntry, PopupMode};
use glint_ui::picker::PickerDelegate as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::common::*;

/// Opens the popup and types into it.
fn popup(mode: PopupMode, text: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.toggle_popup(mode, "", window, cx)));
    cx.run_until_parked();
    typed(text, cx);
}

/// The rows of the open popup.
fn rows(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let popup = workspace.read(cx).popup().expect("the popup").read(cx);
        popup.delegate.row_labels()
    })
}

/// Every command that the open palette has.
fn commands(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<CommandEntry> {
    cx.update(|_, cx| {
        let popup = workspace.read(cx).popup().expect("the popup").read(cx);
        popup.delegate.commands().to_vec()
    })
}

fn locale(cx: &mut VisualTestContext) -> Locale {
    cx.update(|_, cx| glint_ui::locale(cx))
}

/// A command is «Категория: Название», with its English beside it and the key it has in English;
/// either language counts in the other tabs; the popup's own words are Russian. What the person
/// brought stays as it is.
#[gpui_kit::test]
fn the_popup_speaks_russian(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let main = project.path("src/main.rs");
    open(&main, OpenMode::Permanent, &workspace, cx);
    popup(PopupMode::Actions, "", &workspace, cx);
    let english = commands(&workspace, cx);
    assert!(english.iter().all(|command| command.alias.is_none()));
    keys("escape", cx);

    settings(r#"{ "locale": "ru" }"#, cx);
    popup(PopupMode::Actions, "", &workspace, cx);
    let russian = commands(&workspace, cx);
    keys("escape", cx);
    assert_eq!(english.len(), russian.len());
    for (en, ru) in english.iter().zip(&russian) {
        assert_eq!(
            (&en.id, &en.key, en.available),
            (&ru.id, &ru.key, ru.available)
        );
        // One of names alone is the same in both.
        assert_eq!(ru.alias.as_ref().unwrap_or(&ru.label), &en.label);
    }

    for (mode, text, drawn) in [
        (PopupMode::Actions, "", &["Файл: Сохранить"][..]),
        (
            PopupMode::Actions,
            "zzqx",
            &["Нет действий по запросу «zzqx»"],
        ),
        (PopupMode::Tools, "", &["АКТИВНЫЕ", "НОВЫЕ", "Структура"]),
        (PopupMode::Tools, "сохран", &["В ДРУГИХ ВКЛАДКАХ"]),
        (PopupMode::Tools, "save all", &["В ДРУГИХ ВКЛАДКАХ"]),
        (PopupMode::GoTo, "", &["НЕДАВНИЕ", "src/main.rs", "ФАЙЛЫ"]),
        (PopupMode::GoTo, ":", &["Введите номер строки в main.rs"]),
    ] {
        popup(mode, text, &workspace, cx);
        let shown = rows(&workspace, cx);
        for row in drawn {
            assert!(shown.iter().any(|shown| shown == row), "{row}: {shown:?}");
        }
        if mode == PopupMode::Tools && !text.is_empty() {
            let found = shown.iter().find(|row| row.starts_with("in Действия: "));
            assert!(found.is_some_and(|row| row != "in Действия: 0"));
        }
        keys("escape", cx);
    }

    // With a project open the field asks for its files.
    for (mode, asks) in [
        (
            PopupMode::All,
            "Искать файлы, действия, инструменты и текст",
        ),
        (
            PopupMode::GoTo,
            "Перейти к файлу, :строке, @символу, #символу рабочей области",
        ),
    ] {
        popup(mode, "", &workspace, cx);
        let shown = cx.update(|_, cx| {
            let popup = workspace.read(cx).popup().expect("the popup").read(cx);
            popup.delegate.placeholder()
        });
        assert_eq!(shown, asks);
        keys("escape", cx);
    }

    // The agents' commands come first.
    popup(PopupMode::Actions, "Агент:", &workspace, cx);
    let shown = rows(&workspace, cx);
    let mut first = shown.iter().take(3);
    assert!(first.all(|row| row.starts_with("Агент: ")), "{shown:?}");
    let (modes, hints) = cx.update(|_, cx| {
        let popup = workspace.read(cx).popup().expect("the popup").read(cx);
        (popup.delegate.modes(), popup.delegate.key_hints())
    });
    assert_eq!(
        modes,
        ["Все", "Переход", "Действия", "Инструменты", "Поиск"]
    );
    assert!(hints.iter().any(|hint| hint.label == "режим"));
}

/// `locale` applies at once, to the open palette, the menu bar, the tools' tabs and the kit's own
/// words (a text field's Cut, Copy, Paste), and back.
#[gpui_kit::test]
fn locale_switches_live(cx: &mut TestAppContext) {
    let (workspace, cx) = window(None, options(), cx);
    cx.update(|window, cx| {
        glint_app::menus::install(cx);
        workspace.update(cx, |ws, cx| {
            // A tool that is there, one that Glint has the place for alone, and a program that set
            // no title.
            ws.new_tool(ToolId::Files, Some(Dock::Bottom), window, cx);
            ws.new_tool(ToolId::Run, Some(Dock::Bottom), window, cx);
            ws.new_tool(ToolId::Terminal, Some(Dock::Bottom), window, cx);
        })
    });
    popup(PopupMode::Actions, "save", &workspace, cx);
    for (language, placeholder, save, file, tools) in [
        (
            "ru",
            "Выполнить действие",
            "Файл: Сохранить",
            "Файл",
            ["Файлы", "Запуск", "Терминал"],
        ),
        (
            "en",
            "Run an action",
            "File: Save",
            "File",
            ["Files", "Run", "Terminal"],
        ),
    ] {
        settings(&format!(r#"{{ "locale": "{language}" }}"#), cx);
        assert!(rows(&workspace, cx).iter().any(|row| row == save), "{save}");
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            let popup = ws.popup().expect("the popup").read(cx);
            assert_eq!(popup.delegate.placeholder(), placeholder);
            let menus = cx.get_menus().expect("the menu bar");
            assert!(menus.iter().any(|menu| menu.name == file), "{file}");
            let tabs = ws.dock(Dock::Bottom).pane.read(cx).tabs().iter();
            let titles: Vec<_> = tabs.map(|tab| tab.item.title(cx).to_string()).collect();
            for tool in tools {
                assert!(titles.iter().any(|title| title == tool), "{titles:?}");
            }
        });
    }
}

/// Configure Display Language lists the system's choice, English and «Русский»; a pick writes
/// `locale` and switches at once; Esc changes nothing.
#[gpui_kit::test]
fn configure_display_language(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let labels = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let picker = workspace.read(cx).locale_picker()?;
            Some(picker.read(cx).delegate.row_labels())
        })
    };
    let ask = |cx: &mut VisualTestContext| {
        keys("shift-cmd-p", cx);
        typed("display language", cx);
        keys("enter", cx);
    };
    ask(cx);
    let english = ["As the system — English (current)", "English", "Русский"];
    assert_eq!(labels(cx).expect("the picker"), english);
    keys("escape", cx);
    assert_eq!((labels(cx), locale(cx)), (None, Locale::En));

    ask(cx);
    typed("рус", cx);
    keys("enter", cx);
    assert_eq!((labels(cx), locale(cx)), (None, Locale::Ru));
    let written = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
    assert!(written.is_some_and(|text| text.contains(r#""locale": "ru""#)));
    ask(cx);
    let russian = ["Как в системе — English", "English", "Русский (текущий)"];
    assert_eq!(labels(cx).expect("the picker"), russian);
}

/// With `locale` unset, the system's first language that Glint has decides, and nothing is asked.
#[gpui_kit::test]
fn the_default_follows_the_system(cx: &mut TestAppContext) {
    let system = |languages: [&str; 2]| languages.map(String::from).to_vec();
    cx.update(|cx| glint_app::locale::set_system_languages(system(["ru-RU", "en-US"]), cx));
    let (workspace, cx) = window(None, options(), cx);
    popup(PopupMode::Actions, "", &workspace, cx);
    let shown = rows(&workspace, cx);
    assert!(shown.iter().any(|row| row == "Файл: Сохранить"));
    assert!(said(&workspace, cx).is_empty());
    cx.update(|_, cx| glint_app::locale::set_system_languages(system(["en-RU", "ru-RU"]), cx));
    assert_eq!(locale(cx), Locale::En);
}
