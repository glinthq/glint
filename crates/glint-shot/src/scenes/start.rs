//! The windows with no project yet: the welcome page, the first launch and the setup.

use glint_base::tools::Dock;
use glint_pickers::popup::PopupMode;
use glint_tabs::items::tools::OnboardingItem;
use glint_theme::Platform;
use glint_tools::onboarding::Step as OnboardingStep;

use crate::demo::Demo;
use crate::scene::{Scene, focus_editor, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "welcome",
    "onboarding",
    "onboarding-import",
    "first-run",
    "first-run-style",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let sandbox = &demo.sandbox;
    let mut scenes = vec![
        Scene {
            name: "welcome",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![],
        },
        // New File on the welcome page: a window without a folder shows its
        // tab (and the Files panel's "No folder open").
        Scene {
            name: "welcome-new-file",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![step(|ws, window, cx| {
                window.blur(cx);
                ws.run_command("workbench.action.files.newUntitledFile", window, cx);
            })],
        },
        // The first launch without a folder: the setup in place of the welcome
        // page (theme, import from the editors found, a way to open a folder).
        Scene {
            name: "first-run",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: {
                let home = sandbox.join("home");
                vec![step(move |ws, window, cx| {
                    ws.show_onboarding(window, cx);
                    if let Some(item) = ws.setup_page().cloned() {
                        let home = home.clone();
                        item.update(cx, |item, cx| {
                            item.view()
                                .update(cx, |view, cx| view.detect(Some(&home), cx))
                        });
                    }
                })]
            },
        },
        // The first launch with another look picked: Violet on Slate, shown
        // at once in the whole window.
        Scene {
            name: "first-run-accent",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: {
                let home = sandbox.join("home");
                vec![step(move |ws, window, cx| {
                    ws.show_onboarding(window, cx);
                    if let Some(item) = ws.setup_page().cloned() {
                        let home = home.clone();
                        item.update(cx, |item, cx| {
                            item.view().update(cx, |view, cx| {
                                view.detect(Some(&home), cx);
                                view.select_accent(glint_theme::AccentColor::Violet, cx);
                                view.select_base(glint_theme::BaseColor::Slate, cx);
                            })
                        });
                    }
                })]
            },
        },
        // ⌘P without a folder: recent workspaces (fleet-ux-spec §3.4).
        Scene {
            name: "popup-goto-welcome",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![step(|ws, window, cx| {
                ws.toggle_popup(PopupMode::GoTo, "", window, cx)
            })],
        },
        scene(
            "onboarding",
            vec![step(|ws, window, cx| ws.show_onboarding(window, cx))],
        ),
        scene("onboarding-import", {
            let home = sandbox.join("home");
            vec![step(move |ws, window, cx| {
                ws.show_onboarding(window, cx);
                for item in ws.items_of::<OnboardingItem>(cx) {
                    let home = home.clone();
                    item.update(cx, |item, cx| {
                        item.view().update(cx, |view, cx| {
                            view.detect(Some(&home), cx);
                            view.set_step(OnboardingStep::Import, cx);
                        })
                    });
                }
            })]
        }),
        // No editors open in a small window: the empty state and its key hints.
        Scene {
            name: "empty-editor",
            width: 960.,
            height: 600.,
            project: true,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![step(|ws, window, cx| {
                ws.toggle_dock(Dock::Right, window, cx);
                focus_editor(ws, window, cx);
            })],
        },
    ];

    // The first launch with Luma picked.
    {
        let home = sandbox.join("home");
        scenes.push(Scene {
            name: "first-run-style",
            width: 1440.,
            height: 900.,
            project: false,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![step(move |ws, window, cx| {
                ws.show_onboarding(window, cx);
                if let Some(item) = ws.setup_page().cloned() {
                    let home = home.clone();
                    item.update(cx, |item, cx| {
                        item.view().update(cx, |view, cx| {
                            view.detect(Some(&home), cx);
                            view.select_style(glint_theme::Style::Luma, cx);
                        })
                    });
                }
            })],
        });
    }
    scenes
}
