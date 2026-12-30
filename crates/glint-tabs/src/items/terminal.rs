//! The Terminal tool: glint-terminal's [`TerminalView`] in a tab, spawned in the
//! project root with the `terminal.integrated.*` settings; the tab title follows
//! the program's title and the tab closes when the shell exits.

use std::path::PathBuf;

use glint_settings::Settings;
use glint_settings::settings::TerminalCursorStyle;
use glint_terminal::links::file_path as file_of;
use glint_terminal::{
    CursorShape, GridSize, ShellCommand, SpawnOptions, Terminal, TerminalStyle, TerminalView,
    TerminalViewEvent,
};
use glint_ui::{EmptyState, IconName};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div, px,
};

use glint_base::item::{ItemEvent, OpenMode, TabIcon, TabItem};
use glint_base::persistence::SerializedItem;
use glint_base::tools::ToolId;
use glint_pickers::terminal_profiles::TerminalProfile;

/// Maps `terminal.integrated.*` onto the view style. Values left at their
/// glint-settings defaults keep the design's terminal metrics (13/20).
pub fn style_from_settings(settings: &Settings) -> TerminalStyle {
    let defaults = glint_settings::settings::TerminalSettings::default();
    let s = &settings.terminal;
    // The keyboard is this machine's: Alt is Meta off macOS.
    let mut style = TerminalStyle::for_platform(glint_theme::Platform::native());
    if !s.font_family.trim().is_empty() {
        style.font_family = glint_base::config::primary_font_family(&s.font_family).map(Into::into);
    }
    if s.font_size != defaults.font_size {
        style.font_size = px(s.font_size.clamp(6., 100.));
    }
    if s.line_height != defaults.line_height {
        style.line_height = s.line_height.clamp(1., 3.);
    }
    style.cursor_shape = match s.cursor_style {
        TerminalCursorStyle::Block => None,
        TerminalCursorStyle::Line => Some(CursorShape::Beam),
        TerminalCursorStyle::Underline => Some(CursorShape::Underline),
    };
    style.cursor_blink = s.cursor_blinking;
    style.copy_on_select = s.copy_on_selection;
    style
}

/// Spawn options for a terminal in `cwd`: the shell of the default profile (this
/// machine's `terminal.integrated.defaultProfile.*`), else `glint.terminal.shell`,
/// else the login shell.
pub fn spawn_options(cwd: Option<PathBuf>, settings: &Settings) -> SpawnOptions {
    let platform = glint_theme::Platform::native();
    let mut options = spawn_options_for(cwd, settings, None);
    if settings.terminal.default_profile(platform).is_some() {
        let profiles = glint_pickers::terminal_profiles::profiles(settings);
        if let Some(profile) =
            glint_pickers::terminal_profiles::default_profile(settings, &profiles)
        {
            options.shell = Some(profile.command());
        }
    }
    options
}

/// Spawn options for a terminal in `cwd` that runs `profile`'s shell (`None`:
/// `glint.terminal.shell`, else the login shell).
pub fn spawn_options_for(
    cwd: Option<PathBuf>,
    settings: &Settings,
    profile: Option<&TerminalProfile>,
) -> SpawnOptions {
    let mut options = SpawnOptions {
        cwd,
        scrollback: settings.terminal.scrollback as usize,
        ..SpawnOptions::default()
    };
    let platform = glint_theme::Platform::native();
    for (key, value) in settings.terminal.env(platform) {
        if let Some(value) = value {
            options.env.insert(key.clone(), value.clone());
        }
    }
    if let Some(profile) = profile {
        options.shell = Some(profile.command());
    } else if let Some(shell) = settings
        .glint
        .terminal_shell
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        // A login shell reads the person's own setup; `-l` means nothing to
        // PowerShell or the Command Prompt.
        let args: &[&str] = if platform.is_windows() { &[] } else { &["-l"] };
        options.shell = Some(ShellCommand::new(shell, args.iter().copied()));
    } else {
        // Windows has no login shell to fall back on.
        options.shell = glint_pickers::terminal_profiles::fallback_shell();
    }
    options
}

/// What a terminal tab running one program is told when it ends: its exit
/// code (`None`: killed by a signal).
pub type OnExit = Box<dyn FnOnce(Option<i32>, &mut App)>;

/// A terminal tab.
pub struct TerminalTool {
    view: anyhow::Result<Entity<TerminalView>>,
    focus: FocusHandle,
    title: SharedString,
    /// Where it started (a terminal that comes back starts there again).
    cwd: Option<PathBuf>,
    /// The profile picked for it (its name); `None`: the default shell.
    profile: Option<String>,
    /// Told how its program ended (an added agent's terminal sign-in).
    on_exit: Option<OnExit>,
    /// A dev server's tab: it stays when its program ends, whatever the exit code, so its log can
    /// be read and the server started again in it; it keeps the configuration's name whatever the
    /// program calls itself; it does not come back after a restart of Glint, which starts no
    /// program by itself.
    server: bool,
    /// The person typed Ctrl+C into its program since it started: its end is a stop, not a failure
    /// (a dev server's tab; the owner, 2026-12-12).
    interrupted: bool,
    _subscription: Option<Subscription>,
}

impl EventEmitter<ItemEvent> for TerminalTool {}

impl Focusable for TerminalTool {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.view {
            Ok(view) => view.focus_handle(cx),
            Err(_) => self.focus.clone(),
        }
    }
}

impl TerminalTool {
    /// Spawns the user's shell in `cwd`. Must run on the main thread (GPUI's
    /// `cx.new` closures do). A spawn failure shows the error in the tab.
    pub fn spawn(
        cwd: Option<PathBuf>,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = spawn_options(cwd.clone(), settings);
        let view = Self::start(options, settings, window, cx);
        let mut tool = Self::with_view(view, window, cx);
        tool.set_cwd(cwd, cx);
        tool
    }

    /// Spawns `profile`'s shell in `cwd` (a shell picked from the terminal
    /// profiles). The tab is named by the profile until the shell names itself.
    pub fn spawn_profile(
        cwd: Option<PathBuf>,
        settings: &Settings,
        profile: &TerminalProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = spawn_options_for(cwd.clone(), settings, Some(profile));
        let view = Self::start(options, settings, window, cx);
        let mut tool = Self::with_view(view, window, cx);
        tool.set_cwd(cwd, cx);
        tool.profile = Some(profile.name.clone());
        tool.title = profile.name.clone().into();
        tool
    }

    /// Runs `program` with `args` (each passed on its own) and `env` in
    /// `cwd`, alone in its tab, named `title` (an added agent's terminal
    /// sign-in). `on_exit` is told how it ended.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_program(
        cwd: Option<PathBuf>,
        settings: &Settings,
        title: String,
        program: &std::path::Path,
        args: &[String],
        env: &[(String, String)],
        on_exit: OnExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut options = spawn_options_for(cwd.clone(), settings, None);
        options.shell = Some(ShellCommand::new(
            program.to_string_lossy().into_owned(),
            args.to_vec(),
        ));
        for (name, value) in env {
            options.env.insert(name.clone(), value.clone());
        }
        let view = Self::start(options, settings, window, cx);
        let mut tool = Self::with_view(view, window, cx);
        tool.set_cwd(cwd, cx);
        tool.title = title.into();
        tool.on_exit = Some(on_exit);
        // Closed before the program ended: whoever ran it hears that it did
        // not finish.
        cx.on_release(|this: &mut Self, cx| {
            if let Some(ended) = this.on_exit.take() {
                ended(None, cx);
            }
        })
        .detach();
        tool
    }

    /// Makes this program's tab a dev server's: see [`TerminalTool::is_server`].
    pub fn as_server(mut self) -> Self {
        self.server = true;
        self
    }

    /// Whether this is a dev server's tab: kept when its program ends, named after its
    /// configuration, not kept across a restart of Glint.
    pub fn is_server(&self) -> bool {
        self.server
    }

    /// The process id of the program the tab runs (the shell, or `login` on macOS, in a
    /// shell's tab); `None` when it could not start or shows output only.
    pub fn pid(&self, cx: &App) -> Option<u32> {
        self.view.as_ref().ok()?.read(cx).terminal().child_pid()
    }

    /// Why the program could not start, if it could not.
    pub fn start_error(&self) -> Option<String> {
        self.view.as_ref().err().map(ToString::to_string)
    }

    /// Whether the person typed Ctrl+C into the program since it started (an interrupt).
    pub fn interrupted(&self) -> bool {
        self.interrupted
    }

    /// Runs `program` again in this tab, in `cwd`, as [`TerminalTool::spawn_program`] does: a dev
    /// server's Restart, or a start of a configuration that ran here before, where the file says
    /// now. What the last one printed goes with its view. Call it once the last program has ended.
    #[allow(clippy::too_many_arguments)]
    pub fn respawn_program(
        &mut self,
        cwd: Option<PathBuf>,
        settings: &Settings,
        program: &std::path::Path,
        args: &[String],
        env: &[(String, String)],
        on_exit: OnExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut options = spawn_options_for(cwd.clone(), settings, None);
        options.shell = Some(ShellCommand::new(
            program.to_string_lossy().into_owned(),
            args.to_vec(),
        ));
        for (name, value) in env {
            options.env.insert(name.clone(), value.clone());
        }
        // The keyboard stays in the tab when it was there: the last program's view, which
        // holds it, goes.
        let had_keyboard = self.focus_handle(cx).contains_focused(window, cx);
        let view = Self::start(options, settings, window, cx);
        let fresh = Self::with_view(view, window, cx);
        self.view = fresh.view;
        self.focus = fresh.focus;
        self._subscription = fresh._subscription;
        self.on_exit = Some(on_exit);
        self.interrupted = false;
        self.set_cwd(cwd, cx);
        if had_keyboard {
            window.focus(&self.focus_handle(cx), cx);
        }
        cx.emit(ItemEvent::Changed);
        cx.notify();
    }

    /// The folder the shell starts in: paths it prints are links to files
    /// there (or absolute, or under `~`).
    fn set_cwd(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        self.cwd = cwd.clone();
        if let (Ok(view), Some(cwd)) = (&self.view, cwd) {
            view.update(cx, |view, _| view.set_path_resolver(path_resolver(cwd)));
        }
    }

    /// The profile picked for this terminal, if one was.
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// The folder its shell started in, if it was given one.
    pub fn cwd(&self) -> Option<&std::path::Path> {
        self.cwd.as_deref()
    }

    fn start(
        options: SpawnOptions,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Entity<TerminalView>> {
        let style = style_from_settings(settings);
        match Terminal::spawn(options) {
            Ok(terminal) => Ok(cx.new(|cx| {
                let mut view = TerminalView::new(terminal, window, cx);
                view.set_style(style, cx);
                view
            })),
            Err(error) => Err(error.into()),
        }
    }

    /// A display-only terminal showing `bytes` (screenshots, task output).
    pub fn display_only(
        bytes: &[u8],
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut terminal = Terminal::display_only(GridSize::new(120, 12), 1000);
        terminal.feed(bytes);
        let style = style_from_settings(settings);
        let view = cx.new(|cx| {
            let mut view = TerminalView::new(terminal, window, cx);
            view.set_style(style, cx);
            view
        });
        Self::with_view(Ok(view), window, cx)
    }

    fn with_view(
        view: anyhow::Result<Entity<TerminalView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = view.as_ref().ok().map(|view| {
            cx.subscribe_in(
                view,
                window,
                |this, view, event: &TerminalViewEvent, _, cx| match event {
                    // A dev server's tab keeps its configuration's name.
                    TerminalViewEvent::TitleChanged if this.server => {}
                    TerminalViewEvent::TitleChanged => {
                        this.title = title_from(view.read(cx).title());
                        cx.emit(ItemEvent::Changed);
                        cx.notify();
                    }
                    TerminalViewEvent::Exited(code) => {
                        // A program run for someone (a sign-in) that ended badly stays, so what it
                        // printed can be read. A dev server's tab stays however its program ended.
                        let keep = this.server || (this.on_exit.is_some() && *code != Some(0));
                        if let Some(ended) = this.on_exit.take() {
                            ended(*code, cx);
                        }
                        if !keep {
                            cx.emit(ItemEvent::CloseRequested)
                        }
                    }
                    TerminalViewEvent::Bell | TerminalViewEvent::Output => {}
                    TerminalViewEvent::Interrupted => this.interrupted = true,
                    // ⌘-click on a link: a web address opens in the browser, a
                    // file in a tab.
                    TerminalViewEvent::OpenLink { target, position } => match file_of(target) {
                        // At the line and column the text named (1-based).
                        Some(path) => cx.emit(ItemEvent::OpenPath {
                            path,
                            mode: OpenMode::Permanent,
                            position: position.map(|(line, column)| {
                                (line.saturating_sub(1), column.saturating_sub(1))
                            }),
                        }),
                        None => cx.open_url(target),
                    },
                },
            )
        });
        Self {
            view,
            focus: cx.focus_handle(),
            title: "Terminal".into(),
            cwd: None,
            profile: None,
            on_exit: None,
            server: false,
            interrupted: false,
            _subscription: subscription,
        }
    }

    /// The terminal view.
    pub fn view(&self) -> Option<&Entity<TerminalView>> {
        self.view.as_ref().ok()
    }

    /// Applies new settings (font, cursor…).
    pub fn apply_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        if let Ok(view) = &self.view {
            let style = style_from_settings(settings);
            view.update(cx, |view, cx| view.set_style(style, cx));
        }
    }
}

/// Tab title from a program title: "Terminal" when empty, shortened to 28 chars.
pub fn title_from(title: Option<&str>) -> SharedString {
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Terminal");
    if title.chars().count() > 28 {
        let short: String = title.chars().take(27).collect();
        format!("{short}…").into()
    } else {
        title.to_string().into()
    }
}

impl Render for TerminalTool {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.view {
            Ok(view) => div().size_full().child(view.clone()),
            Err(error) => div().size_full().child(
                EmptyState::new(if self.server {
                    // A dev server's tab: the program it was to run.
                    SharedString::from(glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "Cannot start {name}",
                        name = self.title.as_ref()
                    ))
                } else {
                    "Cannot start the shell".into()
                })
                .icon(IconName::Terminal)
                .description(error.to_string()),
            ),
        }
    }
}

impl TabItem for TerminalTool {
    fn tab_title(&self, cx: &App) -> SharedString {
        // A program that set no title: the tool's name, in the interface's language.
        if self.title == title_from(None) {
            return glint_base::tools::ToolId::Terminal
                .name(glint_ui::locale(cx))
                .into();
        }
        self.title.clone()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::Terminal)
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Terminal)
    }

    /// A terminal that ran a picked profile comes back running it. A dev server's tab does
    /// not come back: Glint starts no program by itself.
    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        if self.server {
            return None;
        }
        Some(SerializedItem::Tool {
            tool: ToolId::Terminal.as_str().into(),
            state: self
                .profile
                .as_ref()
                .map(|profile| serde_json::json!({ "profile": profile })),
        })
    }

    fn restore_state(
        &mut self,
        state: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = state.get("profile").and_then(|name| name.as_str()) else {
            return;
        };
        if self.profile.as_deref() == Some(name) {
            return;
        }
        let settings = glint_base::config::settings(cx);
        let Some(profile) = glint_pickers::terminal_profiles::profiles(&settings)
            .into_iter()
            .find(|profile| profile.name == name)
        else {
            // The shell is gone: the default one stays.
            return;
        };
        *self = Self::spawn_profile(self.cwd.clone(), &settings, &profile, window, cx);
        cx.emit(ItemEvent::Changed);
        cx.notify();
    }
}

/// Finds the file a path printed in a terminal started in `cwd` names: an
/// absolute path, one under `~`, or one relative to `cwd`; only a file that
/// exists.
fn path_resolver(cwd: PathBuf) -> glint_terminal::links::PathResolver {
    std::rc::Rc::new(move |text: &str| {
        let path = match text.strip_prefix("~/") {
            Some(rest) => dirs::home_dir()?.join(rest),
            None => PathBuf::from(text),
        };
        let path = if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        };
        path.is_file().then(|| {
            // `./a` and `x/../a` written as the file they are.
            std::fs::canonicalize(&path).unwrap_or(path)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_settings::{LayerKind, SettingsStore};

    #[test]
    fn printed_paths_are_found_from_the_terminals_folder() {
        let dir = glint_platform::temp::run_dir("glint-term-paths");
        std::fs::create_dir_all(dir.join("src")).expect("dir");
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").expect("file");
        let dir = std::fs::canonicalize(&dir).expect("canonical");
        let resolve = path_resolver(dir.clone());
        let main = Some(dir.join("src/main.rs"));
        assert_eq!(resolve("src/main.rs"), main);
        assert_eq!(resolve("./src/main.rs"), main);
        assert_eq!(
            resolve(&dir.join("src/main.rs").display().to_string()),
            main
        );
        assert_eq!(resolve("src/gone.rs"), None);
        assert_eq!(resolve("src"), None, "a folder is not a file to open");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn titles_are_short_and_never_empty() {
        assert_eq!(title_from(None).as_ref(), "Terminal");
        assert_eq!(title_from(Some("  ")).as_ref(), "Terminal");
        assert_eq!(title_from(Some("vim")).as_ref(), "vim");
        assert_eq!(title_from(Some(&"x".repeat(40))).chars().count(), 28);
    }

    #[test]
    fn settings_map_onto_style_and_spawn_options() {
        let defaults = style_from_settings(&Settings::default());
        assert_eq!(defaults.font_size, TerminalStyle::default().font_size);
        assert_eq!(defaults.line_height, TerminalStyle::default().line_height);
        let mut store = SettingsStore::new();
        // The environment is read under this machine's key (`.osx`, `.linux`, `.windows`).
        let os = glint_theme::Platform::native().settings_suffix();
        store.set_text(
            LayerKind::User,
            &format!(
                r#"{{ "terminal.integrated.fontSize": 15, "terminal.integrated.cursorStyle": "line",
                 "terminal.integrated.env.{os}": {{ "FOO": "1", "BAR": null }},
                 "glint.terminal.shell": "/bin/zsh" }}"#
            ),
        );
        let s = store.settings();
        let style = style_from_settings(s);
        assert_eq!(style.font_size, px(15.));
        assert_eq!(style.cursor_shape, Some(CursorShape::Beam));
        let options = spawn_options(Some("/tmp".into()), s);
        assert_eq!(options.env.get("FOO").map(String::as_str), Some("1"));
        assert!(!options.env.contains_key("BAR"));
        assert_eq!(options.shell.map(|s| s.program), Some("/bin/zsh".into()));
        assert_eq!(options.cwd, Some(PathBuf::from("/tmp")));
    }
}
