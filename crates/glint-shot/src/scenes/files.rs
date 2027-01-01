//! Files that are not text (pictures, sound, video) and the Markdown preview.

use glint_base::item::OpenMode;
use glint_base::tools::ToolId;
use glint_platform::process::Spawn as _;
use gpui_kit::px;

use crate::demo::{Demo, demo_track};
use crate::scene::{Scene, Step, files, pump_run_loop, right_click_at, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "md-preview-side",
    "md-preview-each",
    "md-preview-tab",
    "md-preview-entry",
    "md-preview-states",
    "md-preview-empty",
    "files-delete",
    "files-rename",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    vec![
        // The question before a file goes to the Trash.
        scene(
            "files-delete",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Files, window, cx)),
                step(|_, _, _| {}),
                step(|_, window, cx| {
                    window.dispatch_action(Box::new(glint_tools::files::MoveToTrash), cx)
                }),
                step(|_, _, _| {}),
            ],
        ),
        scene(
            "video-file",
            vec![step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let clip = root.join("assets/intro.mp4");
                std::fs::create_dir_all(root.join("assets")).ok();
                if std::fs::write(&clip, [0u8, 0, 0, 24, 102, 116, 121, 112]).is_ok() {
                    ws.open_path(&clip, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "binary-file",
            vec![step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let data = root.join("cache.bin");
                if std::fs::write(&data, [0u8, 159, 146, 150, 0, 1, 2, 3]).is_ok() {
                    ws.open_path(&data, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "svg-viewer",
            vec![step(|ws, window, cx| {
                // The logo, a vector image, copied into the demo project.
                let Some(root) = ws.root(cx) else { return };
                let logo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../assets/brand/logo-on-dark.svg");
                let target = root.join("assets/logo.svg");
                std::fs::create_dir_all(root.join("assets")).ok();
                if std::fs::copy(&logo, &target).is_ok() {
                    ws.open_path(&target, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "image-viewer",
            vec![step(|ws, window, cx| {
                // The app icon, copied into the demo project.
                let Some(root) = ws.root(cx) else { return };
                let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../assets/brand/png/app-icon-512.png");
                let target = root.join("assets/app-icon-512.png");
                std::fs::create_dir_all(root.join("assets")).ok();
                if std::fs::copy(&icon, &target).is_ok() {
                    ws.open_path(&target, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "image-menu",
            vec![
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../assets/brand/png/app-icon-512.png");
                    let target = root.join("assets/app-icon-512.png");
                    std::fs::create_dir_all(root.join("assets")).ok();
                    if std::fs::copy(&icon, &target).is_ok() {
                        ws.open_path(&target, OpenMode::Permanent, None, window, cx);
                    }
                }),
                // A right click on the picture.
                step(|_, window, cx| {
                    use gpui_kit::{
                        Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point,
                    };
                    let position = point(px(760.), px(420.));
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Right,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Right,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                        }),
                        cx,
                    );
                }),
            ],
        ),
        scene(
            "heic-viewer",
            vec![step(|ws, window, cx| {
                // The app icon converted to HEIC by the system (the system decoder shows it).
                let Some(root) = ws.root(cx) else { return };
                let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../assets/brand/png/app-icon-512.png");
                let target = root.join("assets/app-icon.heic");
                std::fs::create_dir_all(root.join("assets")).ok();
                let converted = std::process::Command::new("sips")
                    .args(["-s", "format", "heic"])
                    .arg(&icon)
                    .arg("--out")
                    .arg(&target)
                    .output_alone()
                    .is_ok_and(|out| out.status.success());
                if converted {
                    ws.open_path(&target, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "audio-player",
            vec![step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let track = root.join("assets/theme.wav");
                std::fs::create_dir_all(root.join("assets")).ok();
                if std::fs::write(&track, demo_track()).is_ok() {
                    ws.open_path(&track, OpenMode::Permanent, None, window, cx);
                }
            })],
        ),
        scene(
            "video-player",
            video_scene(
                "assets/demo.mp4",
                &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"],
            ),
        ),
        scene(
            "webm-player",
            video_scene(
                "assets/demo.webm",
                &["-c:v", "libvpx-vp9", "-b:v", "1M", "-c:a", "libopus"],
            ),
        ),
        // The Markdown preview to the side of README.md (⌘K V), the caret's block
        // marked (the table's Windows row).
        scene(
            "md-preview-side",
            vec![
                open_markdown("README.md", 12),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::ToSide),
                step(|_, _, _| {}),
            ],
        ),
        // Two files, each with its own preview beside. The second one's follows the editors, and
        // has the crosshair for it.
        scene(
            "md-preview-each",
            vec![
                open_markdown("README.md", 12),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::ToSide),
                open_markdown("docs/RELEASING.md", 0),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::ToSide),
                step(|ws, _, cx| {
                    if let Some(preview) = ws.markdown_previews(cx).pop() {
                        preview.update(cx, |preview, cx| preview.set_follows(true, cx));
                    }
                }),
            ],
        ),
        // ⇧⌘V: the preview as a tab of the editor's island, its column centered.
        scene(
            "md-preview-tab",
            vec![
                open_markdown("README.md", 0),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::Here),
                step(|_, _, _| {}),
            ],
        ),
        // The icon at the right of the tab row and the editor's context menu.
        scene(
            "md-preview-entry",
            vec![
                open_markdown("README.md", 12),
                step(|ws, window, cx| {
                    let Some(item) = ws.active_editor(cx) else {
                        return;
                    };
                    ws.open_editor_menu(
                        item.entity_id(),
                        gpui_kit::point(px(560.), px(300.)),
                        window,
                        cx,
                    );
                }),
            ],
        ),
        // An image that is not there (a locked preview), and an empty file.
        scene(
            "md-preview-states",
            vec![
                open_markdown("docs/RELEASING.md", 0),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::LockedToSide),
                step(|_, _, _| {}),
            ],
        ),
        scene(
            "md-preview-empty",
            vec![
                open_markdown("docs/NOTES.md", 0),
                markdown_preview(glint_app::workspace::markdown_preview::Placement::ToSide),
                step(|_, _, _| {}),
            ],
        ),
        // A new name being typed in the tree, with the field's own menu over it.
        scene(
            "files-rename",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Files, window, cx)),
                step(|_, _, _| {}),
                step(|_, window, cx| {
                    window.dispatch_action(Box::new(glint_tools::files::Rename), cx)
                }),
                step(|_, _, _| {}),
                right_click_at(130., 314.),
            ],
        ),
        scene("files-drag", {
            // A file dragged from the Files tree over the chat: its chip at the
            // pointer, the chat ready to take it.
            let mut steps = vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
            ];
            steps.push(step(|_, window, cx| {
                use gpui_kit::{
                    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, PlatformInput, point,
                };
                // The Cargo.toml row of the tree.
                let from = point(px(99.), px(521.));
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: from,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                for position in [point(px(300.), px(500.)), point(px(1150.), px(430.))] {
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: Some(MouseButton::Left),
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                }
            }));
            steps
        }),
    ]
}

/// Opens `rel` of the demo project with the caret on 0-based `line`.
fn open_markdown(rel: &'static str, line: u32) -> Step {
    step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else {
            return;
        };
        ws.open_path(
            &root.join(rel),
            OpenMode::Permanent,
            Some((line, 0)),
            window,
            cx,
        );
    })
}

/// Opens the Markdown preview of the active editor's file.
fn markdown_preview(placement: glint_app::workspace::markdown_preview::Placement) -> Step {
    step(move |ws, window, cx| ws.show_markdown_preview(placement, window, cx))
}

/// Opens a 6-second test clip made by ffmpeg (when installed) at `rel`, encoded
/// with `codec_args`, then waits on the wall clock for its first frame.
fn video_scene(rel: &'static str, codec_args: &'static [&'static str]) -> Vec<Step> {
    let wait = || {
        step(|ws, _, cx| {
            // AVFoundation finishes loading on the main queue, which only a
            // spinning run loop drains (the app's NSApplication spins it).
            pump_run_loop(std::time::Duration::from_millis(400));
            for item in ws.items_of::<glint_tabs::items::media::MediaItem>(cx) {
                item.update(cx, |_, cx| cx.notify());
            }
        })
    };
    vec![
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let clip = root.join(rel);
            std::fs::create_dir_all(root.join("assets")).ok();
            let made = std::process::Command::new("ffmpeg")
                .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg("testsrc2=size=1280x720:rate=30:duration=6")
                .args(["-f", "lavfi", "-i", "sine=frequency=330:duration=6"])
                .args(codec_args)
                .arg(&clip)
                .status_alone()
                .is_ok_and(|status| status.success());
            if made {
                ws.open_path(&clip, OpenMode::Permanent, None, window, cx);
            }
        }),
        wait(),
        wait(),
    ]
}
