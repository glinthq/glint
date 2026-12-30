//! Headless screenshot of the terminal view in the dark and light themes.
//!
//!   cargo run -p glint-terminal --example terminal-shot -- out.png
//!
//! Writes `out-dark.png`, `out-light.png`, `out-dark-unfocused.png` (hollow cursor) and
//! `out-light-beam.png` (bar cursor requested by the program), all at 2x scale: a bottom island like the one in
//! `docs/design/mockups/FleetMain.dc.html`, showing a prompt, cargo-like colored output,
//! text attributes, the color palette, box drawing, a selection and the cursor.

use std::borrow::Cow;
use std::cell::RefCell;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glint_platform::num::saturate;
use glint_terminal::{GridPoint, SelectionKind, Side, TerminalView};
use glint_theme::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, AssetSource, Context, Entity, Focusable as _, HeadlessAppContext,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px, size, svg,
};

const TERMINAL_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 17l6-6-6-6"/><path d="M12 19h8"/></svg>"#;
const PLUS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"#;

/// Kit icons plus the two this screenshot needs.
struct ShotAssets(gpui_kit::assets::Assets);

impl AssetSource for ShotAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/glint-terminal.svg" => Ok(Some(Cow::Borrowed(TERMINAL_ICON.as_bytes()))),
            "icons/glint-plus.svg" => Ok(Some(Cow::Borrowed(PLUS_ICON.as_bytes()))),
            _ => self.0.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        self.0.list(path)
    }
}

const PROMPT: &str = "\x1b[92mglint\x1b[0m \x1b[34mmain\x1b[0m \x1b[38;5;243m❯\x1b[0m ";

fn sample() -> String {
    let mut s = String::new();
    let mut line = |text: &str| {
        s.push_str(text);
        s.push_str("\r\n");
    };
    line(&format!("{PROMPT}cargo run -p glint-app"));
    line("\x1b[1;32m   Compiling\x1b[0m glint-text v0.1.0 (crates/glint-text)");
    line("\x1b[1;32m   Compiling\x1b[0m glint-editor v0.1.0 (crates/glint-editor)");
    line("\x1b[1;33mwarning\x1b[0m\x1b[1m: unused variable: `glide`\x1b[0m");
    line("  \x1b[1;34m-->\x1b[0m crates/glint-editor/src/element.rs:25:17");
    line("   \x1b[1;34m|\x1b[0m");
    line("\x1b[1;34m25\x1b[0m \x1b[1;34m|\x1b[0m         let glide = caret.animation.progress();");
    line(
        "   \x1b[1;34m|\x1b[0m             \x1b[1;33m^^^^^\x1b[0m \x1b[1;33mhelp: if this is intentional, prefix it with an underscore: `_glide`\x1b[0m",
    );
    line("\x1b[1;32m    Finished\x1b[0m `dev` profile [optimized] target(s) in 2.31s");
    line("\x1b[1;32m     Running\x1b[0m `target/debug/glint`");
    line(&format!("{PROMPT}glint-colors"));
    line(
        " \x1b[1mbold\x1b[0m  \x1b[2mdim\x1b[0m  \x1b[3mitalic\x1b[0m  \x1b[1;3mbold italic\x1b[0m  \
         \x1b[4munderline\x1b[0m  \x1b[4:3;58;5;203mcurly\x1b[0m  \x1b[9mstrike\x1b[0m  \x1b[7m inverse \x1b[0m  \
         \x1b[31mred\x1b[0m \x1b[33myellow\x1b[0m \x1b[36mcyan\x1b[0m \x1b[35mmagenta\x1b[0m",
    );
    let mut swatches = String::from(" ");
    for i in 0..8 {
        swatches.push_str(&format!("\x1b[4{i}m   "));
    }
    swatches.push_str("\x1b[0m  ");
    for i in 0..8 {
        swatches.push_str(&format!("\x1b[10{i}m   "));
    }
    swatches.push_str("\x1b[0m  ");
    for i in 0..24 {
        swatches.push_str(&format!("\x1b[48;5;{}m ", 232 + i));
    }
    swatches.push_str("\x1b[0m");
    line(&swatches);
    let mut gradient = String::from(" ");
    for i in 0..72u32 {
        let t = i as f32 / 71.;
        let (r, g, b) = (
            saturate::<u8>(0. + 125. * t),
            saturate::<u8>(188. + (211. - 188.) * t),
            saturate::<u8>(125. + (252. - 125.) * t),
        );
        gradient.push_str(&format!("\x1b[38;2;{r};{g};{b}m▀"));
    }
    gradient.push_str("\x1b[0m");
    line(&gradient);
    line(" ╭──────────────────────╮  ┏━━━━━━━━┓  ▁▂▃▄▅▆▇█  ░▒▓  日本語 e\u{301}");
    line(" │ \x1b[1mbox drawing\x1b[0m as quads │  ┃ heavy  ┃  ▖▗▘▙▚▛▜▝▞▟");
    line(" ╰──────────────────────╯  ┗━━━━━━━━┛");
    s.push_str(PROMPT);
    s
}

/// The bottom island of the mockup: header with tab pills, terminal body.
struct Island {
    view: Entity<TerminalView>,
}

impl Render for Island {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let tab = |label: &'static str| {
            div()
                .h(t.metrics.tab_height)
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(7.))
                .rounded(px(7.))
                .text_size(t.font.ui_size)
                .text_color(t.text.muted)
                .child(label)
        };
        let focused_tab = div()
            .h(t.metrics.tab_height)
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(7.))
            .border_1()
            // shadcn Tabs in the focused island: `input` border, `input/30` fill.
            .border_color(t.border.strong)
            .bg(t.border.strong.opacity(0.3))
            .text_size(t.font.ui_size)
            .text_color(t.text.primary)
            .child(
                svg()
                    .path("icons/glint-terminal.svg")
                    .size(px(13.))
                    .text_color(t.text.primary),
            )
            .child("Terminal");
        let header = div()
            .h(t.metrics.island_header_height)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .child(focused_tab)
            .child(
                tab("Problems").child(
                    div()
                        .text_size(px(10.5))
                        .text_color(t.status.warning)
                        .child("2"),
                ),
            )
            .child(tab("Run"))
            .child(
                div()
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("icons/glint-plus.svg")
                            .size(px(14.))
                            .text_color(t.text.faint),
                    ),
            );
        div()
            .size_full()
            .bg(t.surface.canvas)
            .p(t.space.panel_gap)
            .font_family(t.font.ui_family.clone())
            .child(
                div()
                    .id("terminal-island")
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(t.surface.panel)
                    .border_1()
                    .border_color(t.border.subtle)
                    .rounded(t.radius.panel)
                    .overflow_hidden()
                    .child(header)
                    .child(div().flex_1().min_h_0().child(self.view.clone())),
            )
    }
}

fn find(view: &TerminalView, needle: &str) -> Option<(usize, usize)> {
    let snapshot = view.terminal().snapshot();
    (0..snapshot.rows()).find_map(|row| {
        let text = snapshot.row_text(row);
        let byte = text.find(needle)?;
        Some((row, text[..byte].chars().count()))
    })
}

/// One screenshot: theme, focus and cursor style.
struct Variant {
    /// Text to rest the pointer on, with ⌘ held (a link under it is underlined).
    hover: Option<&'static str>,
    theme: Theme,
    focused: bool,
    /// Extra bytes fed after the sample (e.g. a DECSCUSR cursor shape).
    extra: &'static str,
}

fn render(variant: Variant, out: &Path) -> Result<(), Box<dyn Error>> {
    let Variant {
        theme,
        focused,
        extra,
        hover,
    } = variant;
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(ShotAssets(gpui_kit::assets::Assets)),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let mut theme = theme;
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
        glint_terminal::bind_default_keys(cx);
    });

    let slot: Rc<RefCell<Option<Entity<TerminalView>>>> = Rc::default();
    let slot_in = slot.clone();
    // The view inside GPUI Kit's `Root`, as `gpui_kit::open_window` puts it, opened at
    // once (that call opens a window on a later turn of the event loop).
    let handle: gpui_kit::AnyWindowHandle = cx
        .open_window(size(px(980.), px(500.)), |window, cx| {
            let terminal = glint_terminal::Terminal::display_only(
                glint_terminal::GridSize::new(120, 30),
                1000,
            );
            let view = cx.new(|cx| {
                let mut view = TerminalView::new(terminal, window, cx);
                // The shot has no project: every printed path is a file.
                view.set_path_resolver(Rc::new(|path: &str| {
                    Some(std::path::PathBuf::from("/project").join(path))
                }));
                view
            });
            if focused {
                window.focus(&view.focus_handle(cx), cx);
            }
            *slot_in.borrow_mut() = Some(view.clone());
            let island = cx.new(|_| Island { view });
            cx.new(|cx| gpui_kit::base::Root::new(island, window, cx))
        })?
        .into();

    // First frame sizes the grid to the island; then print into the final size.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    let view = slot
        .borrow_mut()
        .take()
        .ok_or("terminal view was not created")?;
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.terminal_mut().feed(sample().as_bytes());
            view.terminal_mut().feed(extra.as_bytes());
            view.terminal_mut().sync();
            if let Some((row, col)) = find(view, "glint-editor v0.1.0") {
                let len = "glint-editor v0.1.0".len();
                let terminal = view.terminal_mut();
                let start = terminal.viewport_to_grid(row, col);
                let end = terminal.viewport_to_grid(row, col + len - 1);
                terminal.start_selection(start, Side::Left, SelectionKind::Simple);
                terminal.update_selection(GridPoint::new(end.line, end.column), Side::Right);
            }
            cx.notify();
        })
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    if let Some(text) = hover {
        let at = cx.update(|cx| {
            view.update(cx, |view, _| {
                let (row, col) = find(view, text)?;
                view.cell_center(row, col + 3)
            })
        });
        if let Some(position) = at {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: gpui_kit::Modifiers::command(),
                    }),
                    cx,
                );
                window.render_frame(cx);
            })?;
        }
    }

    // Steady-state frame cost (layout + shaping cache hits + paint) for this screen.
    let frames = 30;
    let started = Instant::now();
    for _ in 0..frames {
        cx.update(|cx| view.update(cx, |_, cx| cx.notify()));
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    }
    let size = cx.update(|cx| view.read(cx).terminal().size());
    println!(
        "frame {}x{}: {:?} per render_frame (whole window)",
        size.cols,
        size.rows,
        started.elapsed() / frames
    );

    let image = cx.capture_screenshot(handle)?;
    image.save(out)?;
    println!(
        "saved {} ({}x{})",
        out.display(),
        image.width(),
        image.height()
    );
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("terminal");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("png");
    path.with_file_name(format!("{stem}-{suffix}.{ext}"))
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "terminal.png".into()),
    );
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // A dev server's addresses, the pointer on the first with ⌘ held.
    // A compiler's error: the path with its line and column is a link.
    const RUSTC: &str = "\r\n\x1b[1;31merror[E0308]\x1b[0m\x1b[1m: mismatched types\x1b[0m\r\n  \x1b[1;34m-->\x1b[0m crates/app/src/main.rs:12:5\r\n";
    const SERVER: &str = "\r\n\x1b[35m\u{25b2} Next.js 16.4.6\x1b[0m (Turbopack)\r\n- Local:        http://localhost:3000\r\n- Network:      http://172.20.10.7:3000\r\n";
    let variants = [
        ("dark", Theme::dark(), true, "", None),
        ("light", Theme::light(), true, "", None),
        // Unfocused: hollow cursor. Beam: a program asked for a bar cursor (DECSCUSR 6).
        ("dark-unfocused", Theme::dark(), false, "", None),
        ("light-beam", Theme::light(), true, "\x1b[6 q", None),
        (
            "dark-link",
            Theme::dark(),
            true,
            SERVER,
            Some("http://localhost:3000"),
        ),
        (
            "dark-path",
            Theme::dark(),
            true,
            RUSTC,
            Some("crates/app/src/main.rs"),
        ),
    ];
    for (suffix, theme, focused, extra, hover) in variants {
        let variant = Variant {
            theme,
            focused,
            extra,
            hover,
        };
        render(variant, &with_suffix(&out, suffix))?;
    }
    Ok(())
}
