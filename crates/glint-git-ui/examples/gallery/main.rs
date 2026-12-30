//! Headless gallery: renders every glint-tools view inside a glint-ui Island to
//! PNG files, dark and light, with realistic data (a temp git repository built
//! on the fly: three commits, staged and unstaged changes, a stash).
//!
//!   cargo run -p glint-git-ui --example tools-gallery -- <out-dir> [scene-filter]
//!
//! Uses GPUI's offscreen renderer (macOS and Linux; no window, no Screen Recording
//! permission). Output is 2× scale.

mod scenes;

use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glint_theme::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, HeadlessAppContext, IntoElement, Render, Window, px,
    size,
};

pub type RenderFn = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;
pub type Builder = Box<dyn Fn(&mut Window, &mut App) -> RenderFn>;

pub struct Scene {
    pub name: &'static str,
    pub width: f32,
    pub height: f32,
    pub build: Builder,
    /// Moves the mouse here (logical px) before capturing, to show hover states.
    pub hover: Option<(f32, f32)>,
}

struct SceneView {
    render: RenderFn,
}

impl Render for SceneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.render)(window, cx)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/glint-tools-gallery".to_string()),
    );
    let filter = std::env::args().nth(2);
    std::fs::create_dir_all(&out_dir)?;

    let fixture = Rc::new(scenes::Fixture::new()?);

    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_tools::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx.update(glint_theme::init);
    cx.update(glint_ui::init);
    cx.update(glint_tools::init);
    cx.update(glint_git_ui::init);

    let scenes = scenes::all(&fixture);
    for appearance in ["dark", "light"] {
        cx.update(|cx| -> Result<(), Box<dyn Error>> {
            let mut theme = if appearance == "dark" {
                Theme::dark()
            } else {
                Theme::light()
            };
            theme.motion.animations = false;
            glint_theme::set_theme(theme, cx);
            Ok(())
        })?;
        for scene in &scenes {
            if filter.as_deref().is_some_and(|f| !scene.name.contains(f)) {
                continue;
            }
            let path = out_dir.join(format!("{}-{appearance}.png", scene.name));
            let started = Instant::now();
            render_scene(&mut cx, scene, &path)?;
            println!(
                "saved {} ({:.0} ms)",
                path.display(),
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
    Ok(())
}

fn render_scene(
    cx: &mut HeadlessAppContext,
    scene: &Scene,
    path: &PathBuf,
) -> Result<(), Box<dyn Error>> {
    let build = &scene.build;
    let (handle, _) = glint_ui::testing::open_headless_window(
        cx,
        size(px(scene.width), px(scene.height)),
        |window, cx| {
            let render = build(window, cx);
            cx.new(|_| SceneView { render })
        },
    )?;
    // Background work (git, directory listings, search) finishes before capture.
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    }
    if let Some((x, y)) = scene.hover {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                    position: gpui_kit::point(px(x), px(y)),
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            window.render_frame(cx);
        })?;
    }
    let image = cx.capture_screenshot(handle)?;
    image.save(path)?;
    cx.update_window(handle, |_, window, _| window.remove_window())?;
    Ok(())
}
