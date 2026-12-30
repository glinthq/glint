//! A real window with a working shell.
//!
//!   cargo run -p glint-terminal --example term [-- <directory>]
//!
//! Cmd-C/Cmd-V copy and paste, Cmd-K clears, Shift-PageUp/PageDown scroll, Cmd-Q quits.
//! On Windows and Linux the keys are the terminal's own there: Ctrl-Shift-C and
//! Ctrl-Shift-V copy and paste, Ctrl-Shift-Q quits. The window closes when the shell
//! exits.
//!
//! `-- --smoke` types `printf` into the shell, waits for its output and quits (exit code 1
//! after 20 s without output): an end-to-end check of the windowed path.

use std::path::PathBuf;
use std::time::Duration;

use glint_terminal::{SpawnOptions, TerminalView, TerminalViewEvent};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Bounds, Context, Entity, Focusable as _, IntoElement,
    KeyBinding, ParentElement as _, Render, SharedString, Styled as _, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, point, px, size,
};

gpui_kit::actions!(term_example, [Quit]);

struct Root {
    terminal: Entity<TerminalView>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        div()
            .size_full()
            .bg(t.surface.canvas)
            .pt(px(28.))
            .px(t.space.panel_gap)
            .pb(t.space.panel_gap)
            .child(
                div()
                    .size_full()
                    .bg(t.surface.panel)
                    .border_1()
                    .border_color(t.border.subtle)
                    .rounded(t.radius.panel)
                    .overflow_hidden()
                    .pt(px(6.))
                    .child(self.terminal.clone()),
            )
    }
}

fn title_for(view: &TerminalView) -> SharedString {
    match view.title() {
        Some(title) => format!("{title} — glint terminal").into(),
        None => "glint terminal".into(),
    }
}

/// Types a command, waits for its output, then quits.
fn run_smoke_check(terminal: Entity<TerminalView>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        terminal.update(cx, |view, cx| {
            view.terminal_mut().input(&b"printf 'glint-%s\\n' ok\r"[..]);
            cx.notify();
        });
        for _ in 0..200 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let (found, size) = terminal.update(cx, |view, _| {
                let size = view.terminal().size();
                (view.terminal().snapshot().text().contains("glint-ok"), size)
            });
            if found {
                println!("smoke: ok (painted grid {}x{})", size.cols, size.rows);
                cx.update(|cx| cx.quit());
                return;
            }
        }
        let (painted, live) = terminal.update(cx, |view, _| {
            let painted = view.terminal().snapshot().text();
            (painted, view.terminal_mut().visible_text())
        });
        eprintln!("smoke: no output after 20 s\n--- painted ---\n{painted}\n--- live ---\n{live}");
        std::process::exit(1);
    })
    .detach();
}

fn main() {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let cwd = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with("--"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_terminal::bind_default_keys(cx);
        let platform = glint_theme::platform(cx);
        // Off macOS a terminal leaves Ctrl with a letter to the shell.
        let quit = platform.pick("cmd-q", "ctrl-shift-q");
        cx.bind_keys([KeyBinding::new(quit, Quit, None)]);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(920.), px(560.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("glint terminal".into()),
                // macOS draws its window buttons over the content; elsewhere the
                // system's own title bar has them.
                appears_transparent: platform.is_mac(),
                traffic_light_position: Some(point(px(12.), px(9.))),
            }),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            let spawn = SpawnOptions {
                cwd: cwd.clone(),
                ..SpawnOptions::default()
            };
            let terminal = cx.new(|cx| match TerminalView::spawn(spawn, window, cx) {
                Ok(view) => view,
                Err(err) => {
                    // Show the error inside a display-only terminal instead of crashing.
                    let mut term = glint_terminal::Terminal::display_only(Default::default(), 0);
                    term.feed(
                        format!("\x1b[31mfailed to start the shell: {err}\x1b[0m\r\n").as_bytes(),
                    );
                    TerminalView::new(term, window, cx)
                }
            });
            window
                .subscribe(
                    &terminal,
                    cx,
                    |view, event: &TerminalViewEvent, window, cx| match event {
                        TerminalViewEvent::TitleChanged => {
                            window.set_window_title(&title_for(view.read(cx)));
                        }
                        TerminalViewEvent::Exited(_) => window.remove_window(),
                        TerminalViewEvent::Bell
                        | TerminalViewEvent::Output
                        | TerminalViewEvent::Interrupted => {}
                        TerminalViewEvent::OpenLink { target, .. } => cx.open_url(target),
                    },
                )
                .detach();
            window.focus(&terminal.focus_handle(cx), cx);
            if smoke {
                run_smoke_check(terminal.clone(), cx);
            }
            cx.new(|_| Root { terminal })
        });
        cx.spawn(async move |cx| {
            if let Err(err) = opened.await {
                eprintln!("failed to open window: {err}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        // Launched from a shell, the app is not frontmost; bring the window up.
        cx.activate(true);
    });
}
