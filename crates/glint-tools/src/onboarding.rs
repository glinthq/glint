//! Setting Glint up (FleetOnboard): pick a theme, move over from another editor
//! (settings, language blocks and keybindings, previewed before anything is
//! written) and choose a keymap preset.
//!
//! It is shown two ways ([`Placement`]):
//! - **on the welcome page** of a window without a folder, the first time Glint
//!   runs: one page with the logo, the theme, the import and a way to open a
//!   folder; once done (or skipped) the window shows the usual welcome page;
//! - **as a "Get Started" tab** in a window with a folder: two steps, the theme
//!   and the import. It never offers to open a folder: one is open.
//!
//! Nothing is written until **Import** or **Start fresh**; both write only
//! into the configuration directory passed in (`settings.json`, `keymap.json`)
//! through `glint_settings::import::apply` and `glint_settings::edit`, then
//! emit [`OnboardingEvent::Applied`] and [`OnboardingEvent::Finished`].
//!
//! ```ignore
//! use glint_tools::onboarding::{OnboardingEvent, OnboardingView};
//! let paths = glint_settings::ConfigPaths::user().expect("home");
//! let onboarding = cx.new(|cx| {
//!     let mut view = OnboardingView::new(paths.dir().to_path_buf(), window, cx);
//!     view.detect(dirs::home_dir().as_deref(), cx); // read-only detection
//!     view
//! });
//! cx.subscribe(&onboarding, |_, _, event: &OnboardingEvent, cx| match event {
//!     OnboardingEvent::ThemeSelected { .. } => { /* switch the theme live */ }
//!     OnboardingEvent::Finished | OnboardingEvent::Skipped => { /* close it */ }
//!     _ => {}
//! }).detach();
//! ```

use glint_kit::tooltip::TooltipTrigger as _;
use glint_theme::Platform;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::errors::saying;
use glint_kit::badge::Badge;
use glint_kit::button::Button;
use glint_kit::checkbox::Checkbox;
use glint_kit::radio_group::RadioGroupItem;
use glint_kit::switch::Switch;
use glint_settings::ConfigPaths;
use glint_settings::edit::{set_setting, write_atomic};
use glint_settings::import::{
    ConflictResolution, DetectedEditor, EditorKind, ImportOptions, ImportPlan, ImportTarget, apply,
    detect_editors_on, plan_import,
};
use glint_settings::keymap::KeymapPreset;
use glint_theme::{AccentColor, Appearance, BaseColor, Style, Theme};
use glint_ui::{IconName, Kbd, KeyChord, Logo, SegmentedControl, icon};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement, IntoElement, KeyBinding, ParentElement, Pixels, Render,
    ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task,
    TestSupportExt as _, TouchPhase, Window, div, point, prelude::FluentBuilder as _, px,
};
use serde_json::json;

/// Key context of the onboarding view.
pub const KEY_CONTEXT: &str = "Onboarding";

gpui_kit::actions!(
    glint_onboarding,
    [
        /// Skip onboarding (`esc`).
        SkipOnboarding,
        /// Go to the next step / confirm (`↵`).
        NextStep,
    ]
);

/// Command ids handled by the onboarding view.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("glint.onboarding.skip", Box::new(SkipOnboarding)),
        ("glint.onboarding.next", Box::new(NextStep)),
    ]
}

/// Default key bindings, on `platform`, of the onboarding view.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("escape", SkipOnboarding, Some(KEY_CONTEXT)),
        KeyBinding::new(
            platform.pick("cmd-enter", "ctrl-enter"),
            NextStep,
            Some(KEY_CONTEXT),
        ),
    ]
}

/// The steps of the "Get Started" tab (the welcome page shows both at once).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// Dark or light.
    Theme,
    /// Move from another editor; keymap preset.
    Import,
}

/// Where the view is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    /// A "Get Started" tab in a window with a folder: the two steps.
    #[default]
    Tab,
    /// The welcome page of a window without a folder: the logo, the theme, the
    /// import and "Open Folder…" on one page.
    Page,
}

/// What the preview shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewTab {
    /// Items that map.
    #[default]
    Applied,
    /// Items without a Glint equivalent.
    Unmapped,
    /// Items that clash with existing Glint settings.
    Conflicts,
}

/// Events emitted by [`OnboardingView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnboardingEvent {
    /// A look was chosen (apply it live): a Nova theme, as the theme
    /// picker offers them.
    ThemeSelected {
        /// Dark theme.
        dark: bool,
        /// Its accent.
        accent: AccentColor,
        /// Its grays.
        base: BaseColor,
        /// Its shape (shadcn's style).
        style: Style,
    },
    /// Settings were written ([`OnboardingEvent::Finished`] follows).
    Applied {
        /// The `settings.json` that was written.
        settings: PathBuf,
        /// The editor imported from (`None`: "Start fresh").
        source: Option<String>,
        /// Settings set (import + theme + preset).
        settings_changed: usize,
        /// Keybindings appended to `keymap.json`.
        keybindings_added: usize,
        /// The keymap preset now in effect.
        preset: KeymapPreset,
    },
    /// The user skipped onboarding.
    Skipped,
    /// Everything was written (right after [`OnboardingEvent::Applied`]): the
    /// tab closes, the welcome page shows the usual welcome again.
    Finished,
    /// "Open Folder…" on the welcome page.
    OpenFolder,
    /// Writing failed (also shown in the view).
    Error {
        /// What went wrong.
        message: String,
    },
}

/// What [`OnboardingView`] wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplySummary {
    /// Settings set.
    pub settings_changed: usize,
    /// Keybindings added.
    pub keybindings_added: usize,
    /// The source editor, if an import ran.
    pub source: Option<String>,
}

impl ApplySummary {
    /// The notification that reports it: a title and a detail line.
    pub fn describe(&self, preset: KeymapPreset) -> (String, String) {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        match &self.source {
            Some(source) => (
                format!("Moved in from {source}"),
                format!(
                    "Imported {} and {}. Keyboard shortcuts: {}.",
                    plural(self.settings_changed, "setting", "settings"),
                    plural(self.keybindings_added, "shortcut", "shortcuts"),
                    preset.name()
                ),
            ),
            None => (
                "Glint is set up".to_string(),
                format!("Starting fresh with {} shortcuts.", preset.name()),
            ),
        }
    }
}

/// The label of the main button: what it will do with the editor chosen to
/// import from (`source`, `None`: nothing to import) and the keymap preset.
/// `natural` is the preset that matches the source editor (from its plan).
pub fn primary_label(
    source: Option<&str>,
    natural: Option<KeymapPreset>,
    preset: KeymapPreset,
) -> String {
    match source {
        Some(source) if natural.is_none_or(|natural| natural == preset) => {
            format!("Import from {source}")
        }
        Some(source) => format!("Import from {source} with {} shortcuts", preset.name()),
        None => format!("Start with {} shortcuts", preset.name()),
    }
}

/// Wheel packets closer together than this are one gesture: a run of mouse
/// wheel notches, or a trackpad swipe and its momentum (which has no phase).
const WHEEL_GESTURE_GAP: Duration = Duration::from_millis(250);

/// What a wheel gesture scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelTarget {
    Page,
    Preview,
}

/// The wheel gesture in progress.
#[derive(Clone, Copy, Debug)]
struct WheelGesture {
    target: WheelTarget,
    last_at: Instant,
}

/// Editors listed even when not installed (dimmed "not found").
const LISTED: [EditorKind; 5] = [
    EditorKind::VsCode,
    EditorKind::Cursor,
    EditorKind::Zed,
    EditorKind::JetBrains,
    EditorKind::Sublime,
];

/// The onboarding view. See the [module docs](self).
pub struct OnboardingView {
    focus_handle: FocusHandle,
    config: ConfigPaths,
    placement: Placement,
    step: Step,
    dark: bool,
    accent: AccentColor,
    base: BaseColor,
    style: Style,
    editors: Vec<DetectedEditor>,
    selected_editor: Option<usize>,
    options: ImportOptions,
    preset: KeymapPreset,
    preset_touched: bool,
    plan: Option<ImportPlan>,
    planning: bool,
    /// "Import" was requested while the plan was still loading: run it on arrival.
    apply_pending: bool,
    /// A write is running (Import / Start fresh are ignored until it ends).
    applying: bool,
    preview_tab: PreviewTab,
    /// The preview list's position; kept across renders, back at the top when
    /// the rows change (another tab or another plan).
    preview_scroll: ScrollHandle,
    /// Where the current wheel gesture began decides what it scrolls.
    wheel: Option<WheelGesture>,
    summary: Option<ApplySummary>,
    error: Option<SharedString>,
    plan_task: Option<Task<()>>,
    apply_task: Option<Task<()>>,
    /// The key of the theme picker in the active keymap (`⌘K ⌘T` with VS Code's).
    theme_key: Option<SharedString>,
}

impl EventEmitter<OnboardingEvent> for OnboardingView {}

impl Focusable for OnboardingView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl OnboardingView {
    /// An onboarding flow that writes into `config_dir` (`settings.json`,
    /// `keymap.json`). Call [`Self::detect`] or [`Self::set_editors`] next.
    pub fn new(config_dir: PathBuf, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dark = glint_theme::theme(cx).appearance == Appearance::Dark;
        Self {
            focus_handle: cx.focus_handle(),
            config: ConfigPaths::new(config_dir),
            placement: Placement::Tab,
            step: Step::Theme,
            dark,
            accent: AccentColor::default(),
            base: BaseColor::default(),
            style: Style::default(),
            editors: Vec::new(),
            selected_editor: None,
            // Another editor's files are read as this platform writes them.
            options: ImportOptions::on(glint_theme::platform(cx)),
            preset: KeymapPreset::default(),
            preset_touched: false,
            plan: None,
            planning: false,
            apply_pending: false,
            applying: false,
            preview_tab: PreviewTab::Applied,
            preview_scroll: ScrollHandle::new(),
            wheel: None,
            summary: None,
            error: None,
            plan_task: None,
            apply_task: None,
            theme_key: None,
        }
    }

    /// The theme picker's key as the user's keymap binds it (shown in the Theme
    /// step's hint; without one the hint names the Actions entry instead).
    pub fn set_theme_key(&mut self, key: Option<SharedString>, cx: &mut Context<Self>) {
        self.theme_key = key;
        cx.notify();
    }

    /// Detects editors under `home` (read-only; `None` uses the user's home), where
    /// the app's platform keeps them.
    pub fn detect(&mut self, home: Option<&Path>, cx: &mut Context<Self>) {
        let editors = match home {
            Some(home) => detect_editors_on(home, glint_theme::platform(cx)),
            None => glint_settings::import::detect_installed_editors(),
        };
        self.set_editors(editors, cx);
    }

    /// Replaces the detected editors; the first importable one is selected.
    pub fn set_editors(&mut self, editors: Vec<DetectedEditor>, cx: &mut Context<Self>) {
        self.editors = editors;
        self.selected_editor = self.editors.iter().position(|e| e.has_importable_files());
        self.replan(cx);
    }

    /// The current step.
    pub fn step(&self) -> Step {
        self.step
    }

    /// Where the view is shown.
    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Shows the view on the welcome page or as a tab (keeps every choice made).
    pub fn set_placement(&mut self, placement: Placement, cx: &mut Context<Self>) {
        self.placement = placement;
        self.wheel = None;
        cx.notify();
    }

    /// The main button's label as it reads now.
    pub fn primary_label(&self) -> String {
        primary_label(
            self.source_name().as_deref(),
            self.plan.as_ref().and_then(|p| p.preset),
            self.preset,
        )
    }

    fn source_name(&self) -> Option<String> {
        self.selected_editor
            .and_then(|ix| self.editors.get(ix))
            .map(|e| e.name.clone())
    }

    /// Goes to a step.
    pub fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        // The preview list may be gone: the next wheel packet starts afresh.
        self.wheel = None;
        cx.notify();
    }

    /// The detected editors.
    pub fn editors(&self) -> &[DetectedEditor] {
        &self.editors
    }

    /// Selects the editor to import from (`None`: none).
    pub fn select_editor(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected_editor = ix.filter(|&ix| ix < self.editors.len());
        self.replan(cx);
    }

    /// What to import.
    pub fn set_import_options(&mut self, options: ImportOptions, cx: &mut Context<Self>) {
        self.options = options;
        self.replan(cx);
    }

    /// The keymap preset written on apply.
    pub fn set_preset(&mut self, preset: KeymapPreset, cx: &mut Context<Self>) {
        self.preset = preset;
        self.preset_touched = true;
        cx.notify();
    }

    /// The selected keymap preset.
    pub fn preset(&self) -> KeymapPreset {
        self.preset
    }

    /// The current import plan (computed in the background).
    pub fn plan(&self) -> Option<&ImportPlan> {
        self.plan.as_ref()
    }

    /// Whether a plan is being computed.
    pub fn is_planning(&self) -> bool {
        self.planning
    }

    /// What the import preview shows.
    pub fn preview_tab(&self) -> PreviewTab {
        self.preview_tab
    }

    /// Shows `tab` in the import preview, from its first row.
    pub fn set_preview_tab(&mut self, tab: PreviewTab, cx: &mut Context<Self>) {
        if self.preview_tab != tab {
            self.preview_tab = tab;
            self.scroll_preview_to_top();
        }
        cx.notify();
    }

    /// How far the import preview list is scrolled down from its first row.
    pub fn preview_scroll_top(&self) -> Pixels {
        -self.preview_scroll.offset().y
    }

    fn scroll_preview_to_top(&self) {
        self.preview_scroll.set_offset(point(px(0.), px(0.)));
    }

    /// One wheel packet over the preview list (`over_preview`) or elsewhere on
    /// the page. GPUI scrolls every scroll area under the pointer, and the
    /// list slides under the pointer as the page scrolls, so each gesture
    /// scrolls only what it began over: rows that overflow keep it at their
    /// ends too, and a gesture that began on the page goes on scrolling the
    /// page over the list. The page also sees each packet the list passes on;
    /// that second call picks the same target.
    fn on_wheel(
        &mut self,
        event: &ScrollEvent,
        over_preview: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let target = match self.wheel {
            Some(gesture)
                if event.touch_phase != TouchPhase::Started
                    && now.saturating_duration_since(gesture.last_at) < WHEEL_GESTURE_GAP =>
            {
                gesture.target
            }
            _ if over_preview && self.preview_scroll.max_offset().y > px(0.) => {
                WheelTarget::Preview
            }
            _ => WheelTarget::Page,
        };
        self.wheel = Some(WheelGesture {
            target,
            last_at: now,
        });
        if target == WheelTarget::Page {
            // GPUI's own scrolling moves the page.
            return;
        }
        // As GPUI's own scroll areas do: the vertical part, or the sideways
        // one (shift + wheel) when there is no vertical part.
        let delta = event.delta.pixel_delta(window.line_height());
        let dy = if delta.y == px(0.) { delta.x } else { delta.y };
        let max = self.preview_scroll.max_offset().y;
        let mut offset = self.preview_scroll.offset();
        let y = (offset.y + dy).clamp(-max, px(0.));
        if y != offset.y {
            offset.y = y;
            self.preview_scroll.set_offset(offset);
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// What the last apply wrote.
    pub fn summary(&self) -> Option<&ApplySummary> {
        self.summary.as_ref()
    }

    /// The error shown, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Flips one conflict between "keep mine" and "use imported".
    pub fn set_conflict_resolution(
        &mut self,
        ix: usize,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        if let Some(conflict) = self.plan.as_mut().and_then(|p| p.conflicts.get_mut(ix)) {
            conflict.resolution = resolution;
            cx.notify();
        }
    }

    /// Chooses the dark or light theme (emits [`OnboardingEvent::ThemeSelected`]).
    pub fn select_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.dark = dark;
        self.theme_changed(cx);
    }

    /// Chooses the accent of the theme.
    pub fn select_accent(&mut self, accent: AccentColor, cx: &mut Context<Self>) {
        self.accent = accent;
        self.theme_changed(cx);
    }

    /// Chooses the grays of the theme.
    pub fn select_base(&mut self, base: BaseColor, cx: &mut Context<Self>) {
        self.base = base;
        self.theme_changed(cx);
    }

    /// Chooses the shape of the interface (shadcn's style).
    pub fn select_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.style = style;
        self.theme_changed(cx);
    }

    fn theme_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(OnboardingEvent::ThemeSelected {
            dark: self.dark,
            accent: self.accent,
            base: self.base,
            style: self.style,
        });
        cx.notify();
    }

    fn appearance(&self) -> Appearance {
        if self.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }

    /// The theme chosen: `Nova Blue Dark`, on its grays.
    pub fn theme_name(&self) -> String {
        Theme::nova_name(self.appearance(), self.accent)
    }

    /// The grays chosen.
    pub fn base(&self) -> BaseColor {
        self.base
    }

    /// The style chosen.
    pub fn style(&self) -> Style {
        self.style
    }

    fn replan(&mut self, cx: &mut Context<Self>) {
        self.plan = None;
        // The next plan lists other rows: start them from the top.
        self.scroll_preview_to_top();
        let Some(editor) = self
            .selected_editor
            .and_then(|ix| self.editors.get(ix))
            .cloned()
        else {
            self.planning = false;
            cx.notify();
            return;
        };
        let options = self.options;
        let target = ImportTarget::new(&self.config);
        self.planning = true;
        self.plan_task = Some(cx.spawn(async move |this, cx| {
            let plan = cx
                .background_spawn(async move { plan_import(&editor, &options, &target) })
                .await;
            this.update(cx, |this, cx| {
                this.planning = false;
                if !this.preset_touched
                    && let Some(preset) = plan.preset
                {
                    this.preset = preset;
                }
                this.plan = Some(plan);
                if std::mem::take(&mut this.apply_pending) {
                    this.apply(cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Imports from the selected editor (if any) and writes the theme and keymap
    /// preset, on a background thread; then emits `Applied` and `Finished`.
    /// While the plan is still being read, the import runs as soon as it arrives
    /// (it never silently degrades to "Start fresh").
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        if self.selected_editor.is_some() && (self.planning || self.plan.is_none()) {
            self.apply_pending = true;
            cx.notify();
            return;
        }
        let plan = self.selected_editor.and_then(|_| self.plan.clone());
        self.write(plan, cx);
    }

    /// Writes only the theme and the keymap preset ("Start fresh").
    pub fn start_fresh(&mut self, cx: &mut Context<Self>) {
        self.apply_pending = false;
        self.write(None, cx);
    }

    /// Whether an import or "Start fresh" is being written (or waits for the plan).
    pub fn is_applying(&self) -> bool {
        self.applying || self.apply_pending
    }

    fn write(&mut self, plan: Option<ImportPlan>, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        let settings_path = self.config.settings();
        let theme = self.theme_name();
        let base = self.base;
        let style = self.style;
        let preset = self.preset;
        let source = plan.as_ref().map(|p| p.source_name.clone());
        self.error = None;
        self.apply_task = Some(cx.spawn(async move |this, cx| {
            let path = settings_path.clone();
            let result = cx
                .background_spawn(async move {
                    write_onboarding(plan.as_ref(), &path, &theme, base, style, preset)
                })
                .await;
            this.update(cx, |this, cx| {
                this.applying = false;
                match result {
                    Ok((settings_changed, keybindings_added)) => {
                        this.summary = Some(ApplySummary {
                            settings_changed,
                            keybindings_added,
                            source: source.clone(),
                        });
                        cx.emit(OnboardingEvent::Applied {
                            settings: settings_path,
                            source,
                            settings_changed,
                            keybindings_added,
                            preset,
                        });
                        cx.emit(OnboardingEvent::Finished);
                        cx.notify();
                    }
                    Err(error) => {
                        let message = error.to_string();
                        this.error = Some(message.clone().into());
                        cx.emit(OnboardingEvent::Error { message });
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        match (self.placement, self.step) {
            (Placement::Tab, Step::Theme) => self.set_step(Step::Import, cx),
            _ => self.apply(cx),
        }
    }

    // ----- rendering -----

    /// Where the setup is. shadcn has no steps: these are Glint's own, and only say it; the main
    /// button moves it on.
    fn render_steps(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx);
        let one = |number: usize, label: &'static str, step: Step| {
            let (done, current) = (self.step > step, self.step == step);
            let words = if current {
                t.text.primary
            } else {
                t.text.faint
            };
            let (border, inside) = if done {
                (t.accent.fill, t.accent.on_fill)
            } else if current {
                (t.text.primary, t.text.primary)
            } else {
                (t.border.strong, t.text.faint)
            };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(t.font.ui_size)
                .text_color(words)
                .child(
                    div()
                        .debug_selector(move || format!("onboarding-step-{number}"))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded_full()
                        .border_1()
                        .border_color(border)
                        .text_size(px(11.))
                        .text_color(inside)
                        .map(|circle| {
                            if done {
                                circle.bg(t.accent.fill).child(
                                    icon(IconName::Check, px(11.), inside).debug_selector(
                                        move || format!("onboarding-done-{number}"),
                                    ),
                                )
                            } else {
                                circle.child(number.to_string())
                            }
                        }),
                )
                .child(
                    div()
                        .debug_selector(move || format!("onboarding-step-label-{number}"))
                        // As high as the circle, so that both have one middle.
                        .line_height(px(20.))
                        .child(label),
                )
        };
        div()
            .flex()
            .items_center()
            .gap(px(18.))
            .child(one(1, "Theme", Step::Theme))
            .child(div().w(px(40.)).child(glint_ui::separator()))
            .child(one(2, "Move in", Step::Import))
            .child(div().ml_auto().child(self.render_skip(cx)))
            .into_any_element()
    }

    fn render_skip(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("onboarding-skip")
            .ghost()
            .small()
            .label("Skip")
            .child(Kbd::new("esc"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(OnboardingEvent::Skipped)))
            .into_any_element()
    }

    fn heading(&self, title: &str, subtitle: &str, t: &Theme) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text.primary)
                    .child(title.to_string()),
            )
            .child(
                div()
                    .max_w(px(760.))
                    .text_size(px(13.))
                    .text_color(t.text.muted)
                    .child(subtitle.to_string()),
            )
            .into_any_element()
    }

    fn render_theme_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (accent, base, style) = (self.accent, self.base, self.style);
        let card = |dark: bool, cx: &mut Context<Self>| {
            let appearance = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            let preview = Theme::nova(appearance, base, accent).with_style(style);
            let selected = self.dark == dark;
            // Side by side while each has 220px, else one under the other (never a sliver of a card
            // cut by the tab's edge).
            div()
                .id(if dark { "theme-dark" } else { "theme-light" })
                .debug_selector(move || if dark { "theme-dark" } else { "theme-light" }.into())
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(220.))
                .overflow_hidden()
                .gap(px(10.))
                .p(px(12.))
                .rounded(t.radius.lg)
                .border_1()
                .cursor_pointer()
                .map(|this| selected_card(this, selected, &t))
                .child(theme_preview(&preview))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(radio(selected))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(t.text.primary)
                                .child(preview.name.clone()),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.select_theme(dark, cx)))
        };
        let dark_card = card(true, cx);
        let light_card = card(false, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(self.heading(
                "Pick a look",
                &match &self.theme_key {
                    Some(key) => format!(
                        "Dark or light, an accent, the grays and a style. You can switch any time with {key}."
                    ),
                    None => format!(
                        "Dark or light, an accent, the grays and a style. You can switch any time: {} → Color Theme.",
                        palette_key(cx)
                    ),
                },
                &t,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(22.))
                    .child(dark_card)
                    .child(light_card),
            )
            .child({
                let accents = self.render_accents(cx);
                let bases = self.render_bases(cx);
                let styles = self.render_styles(cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(Self::look_row("Accent", accents, &t))
                    .child(Self::look_row("Grays", bases, &t))
                    .child(Self::look_row("Style", styles, &t))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("onboarding-continue")
                            .primary()
                            .label("Continue")
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(KeyChord::new("secondary-enter"))
                            .child("continue"),
                    ),
            )
            .into_any_element()
    }

    fn render_editor_card(&self, slot: EditorSlot, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (kind, name, detail, index) = match &slot {
            EditorSlot::Found(ix) => {
                let editor = &self.editors[*ix];
                let detail = if editor.files_summary().is_empty() {
                    "installed".to_string()
                } else {
                    editor.files_summary()
                };
                (editor.kind, editor.name.clone(), detail, Some(*ix))
            }
            EditorSlot::Missing(kind) => {
                (*kind, missing_name(*kind), "not found".to_string(), None)
            }
        };
        let selected = index.is_some() && index == self.selected_editor;
        div()
            .id(SharedString::from(format!("editor-{name}")))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(12.))
            .rounded(t.radius.lg)
            .border_1()
            .map(|this| selected_card(this, selected, &t))
            .when(index.is_none(), |this| this.opacity(0.45))
            .when_some(index, |this, ix| {
                this.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.select_editor(Some(ix), cx)))
            })
            .child(glint_ui::avatar_of(editor_letters(kind)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.text.primary)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(detail),
                    ),
            )
            .child(div().ml_auto().child(radio(selected)))
            .into_any_element()
    }

    fn render_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let source = self
            .selected_editor
            .and_then(|ix| self.editors.get(ix))
            .map(|e| e.name.clone());
        let enabled = source.is_some();
        let option = |id: &'static str,
                      title: &'static str,
                      detail: &'static str,
                      checked: bool,
                      set: fn(&mut ImportOptions, bool),
                      cx: &mut Context<Self>| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .py(px(6.))
                .child(
                    div().mt(px(1.)).child(
                        Checkbox::new(id)
                            .checked(checked && enabled)
                            .disabled(!enabled)
                            .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                let mut options = this.options;
                                set(&mut options, *checked);
                                this.set_import_options(options, cx);
                            })),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(t.text.primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(detail),
                        ),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .pb(px(4.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(match &source {
                        Some(name) => format!("What to bring over from {name}"),
                        None => "No editor selected".to_string(),
                    }),
            )
            .child(option(
                "import-keys",
                "Keyboard shortcuts",
                "your remappings, on top of the matching preset",
                self.options.keybindings,
                |o, v| o.keybindings = v,
                cx,
            ))
            .child(option(
                "import-settings",
                "Editor settings",
                "font, size, indentation, rulers, formatting",
                self.options.settings,
                |o, v| o.settings = v,
                cx,
            ))
            .child(option(
                "import-languages",
                "Language settings",
                "\"[rust]\", \"[python]\" blocks and formatters",
                self.options.language_settings,
                |o, v| o.language_settings = v,
                cx,
            ))
            .into_any_element()
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let body: AnyElement = match (&self.plan, self.planning, self.selected_editor) {
            (_, _, None) => note(
                &t,
                "Nothing will be imported. Glint starts with its defaults and the preset below.",
            ),
            (_, true, _) | (None, _, _) => note(&t, "Reading settings…"),
            (Some(plan), false, Some(_)) => {
                let counts = [
                    plan.applied.len(),
                    plan.unmapped.len(),
                    plan.conflicts.len(),
                ];
                let tab = self.preview_tab;
                let rows: Vec<AnyElement> = match tab {
                    PreviewTab::Applied => plan
                        .applied
                        .iter()
                        .map(|item| {
                            preview_row(
                                &t,
                                IconName::Check,
                                t.accent.primary,
                                item.edit.describe(),
                                item.note.clone().unwrap_or_default(),
                            )
                        })
                        .collect(),
                    PreviewTab::Unmapped => plan
                        .unmapped
                        .iter()
                        .map(|item| {
                            preview_row(
                                &t,
                                IconName::Minus,
                                t.text.faint,
                                item.source.clone(),
                                item.reason.clone(),
                            )
                        })
                        .collect(),
                    PreviewTab::Conflicts => plan
                        .conflicts
                        .iter()
                        .enumerate()
                        .map(|(ix, conflict)| {
                            let use_imported =
                                conflict.resolution == ConflictResolution::UseImported;
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_h(px(26.))
                                .child(icon(IconName::TriangleAlert, px(13.), t.status.warning))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(t.text.secondary)
                                                .child(conflict.edit.describe()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(t.font.ui_size_xs)
                                                .text_color(t.text.faint)
                                                .child(format!("yours: {}", conflict.existing)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(("conflict-switch", ix))
                                        .tip(|_, _| glint_ui::tooltip("Use the imported value"))
                                        .child(
                                            Switch::new(("conflict", ix))
                                                .checked(use_imported)
                                                .small()
                                                .on_change(cx.listener(
                                                    move |this, checked: &bool, _, cx| {
                                                        let resolution = if *checked {
                                                            ConflictResolution::UseImported
                                                        } else {
                                                            ConflictResolution::KeepExisting
                                                        };
                                                        this.set_conflict_resolution(
                                                            ix, resolution, cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                                .into_any_element()
                        })
                        .collect(),
                };
                let empty = rows.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        SegmentedControl::new(
                            "preview-tab",
                            [
                                format!("Applies {}", counts[0]),
                                format!("Unmapped {}", counts[1]),
                                format!("Conflicts {}", counts[2]),
                            ],
                        )
                        .selected(tab as usize)
                        .on_select({
                            let this = cx.entity().downgrade();
                            move |ix, _, cx| {
                                this.update(cx, |this, cx| {
                                    let tab = match ix {
                                        1 => PreviewTab::Unmapped,
                                        2 => PreviewTab::Conflicts,
                                        _ => PreviewTab::Applied,
                                    };
                                    this.set_preview_tab(tab, cx);
                                })
                                .ok();
                            }
                        }),
                    )
                    .child(
                        // Clipped, not a GPUI scroll area: GPUI would scroll it
                        // whenever the pointer is over it, even in a gesture
                        // that began on the page. `on_wheel` scrolls it (the
                        // tracked handle offsets the rows), only in its own
                        // gestures.
                        div()
                            .id("preview-rows")
                            .flex()
                            .flex_col()
                            .h(px(150.))
                            .overflow_hidden()
                            .track_scroll(&self.preview_scroll)
                            .on_scroll(cx.listener(|this, event, window, cx| {
                                this.on_wheel(event, true, window, cx)
                            }))
                            .text_size(t.font.ui_size_sm)
                            .when(empty, |this| {
                                this.child(
                                    div()
                                        .py(px(6.))
                                        .text_color(t.text.faint)
                                        .child("Nothing here."),
                                )
                            })
                            .children(rows)
                            .test_support(),
                    )
                    .when(!plan.problems.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(t.font.ui_size_xs)
                                .text_color(t.status.warning)
                                .child(plan.problems.join("; ")),
                        )
                    })
                    .into_any_element()
            }
        };
        glint_ui::Card::new("onboarding-import-plan")
            .mt(px(8.))
            .bg(t.surface.canvas)
            .child(body)
            .into_any_element()
    }

    fn render_presets(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let platform = glint_theme::platform(cx);
        let cards: Vec<AnyElement> = KeymapPreset::ALL
            .into_iter()
            .map(|preset| {
                let selected = self.preset == preset;
                // Two keys that tell the presets apart, as each has them on this
                // platform.
                let (commands, label): ([&str; 2], &str) = match preset {
                    KeymapPreset::Vscode | KeymapPreset::Zed => (
                        [
                            "workbench.action.quickOpen",
                            "workbench.action.showCommands",
                        ],
                        "files · commands",
                    ),
                    KeymapPreset::Jetbrains => (
                        [
                            "workbench.action.quickOpen",
                            "workbench.action.showCommands",
                        ],
                        "files · actions",
                    ),
                    KeymapPreset::Sublime => (
                        [
                            "workbench.action.quickOpen",
                            "editor.action.addSelectionToNextFindMatch",
                        ],
                        "files · select",
                    ),
                };
                let preset_keys = preset_keys(preset, platform, commands);
                let keys: Vec<&str> = preset_keys.iter().map(String::as_str).collect();
                div()
                    .id(SharedString::from(format!("preset-{}", preset.name())))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(t.radius.lg)
                    .border_1()
                    .cursor_pointer()
                    .map(|this| selected_card(this, selected, &t))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.5))
                            .text_color(t.text.primary)
                            .child(preset.name())
                            .when(preset == KeymapPreset::default(), |this| {
                                this.child(Badge::new().child("default"))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(keys.iter().map(|k| Kbd::keystroke(k))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.font.ui_size_xs)
                            .text_color(t.text.faint)
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.set_preset(preset, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child("Keyboard shortcuts preset — change it any time in settings (glint.keymap.preset)"),
            )
            .child(div().flex().gap(px(8.)).children(cards))
            .into_any_element()
    }

    /// The editors found, what to bring over and its preview, the keymap presets.
    fn render_import_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let mut slots: Vec<EditorSlot> = (0..self.editors.len()).map(EditorSlot::Found).collect();
        for kind in LISTED {
            if !self.editors.iter().any(|e| e.kind == kind) {
                slots.push(EditorSlot::Missing(kind));
            }
        }
        let cards: Vec<AnyElement> = slots
            .into_iter()
            .take(6)
            .map(|slot| self.render_editor_card(slot, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(
                // Two columns that stack when the island is narrow (960px window with
                // the left panel open): nothing is cut off at the minimum size.
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(22.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(260.))
                            .gap(px(8.))
                            .children(cards),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(300.))
                            .max_w(px(420.))
                            .child(self.render_options(cx))
                            .child(self.render_preview(cx)),
                    ),
            )
            .child(self.render_presets(cx))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(error),
                )
            })
            .into_any_element()
    }

    /// The main button (its label says what it will do), "Start fresh" when
    /// there is something to import, and on the right the way out: the hint in
    /// a tab; "Open Folder…" and "Skip" on the welcome page.
    fn render_import_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let busy = self.is_applying();
        let has_source = self.selected_editor.is_some();
        let trailing = match self.placement {
            Placement::Tab => div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(format!(
                    "Run it again later: {} → Import Settings",
                    palette_key(cx)
                ))
                .into_any_element(),
            Placement::Page => div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Button::new("onboarding-open")
                                .ghost()
                                .icon(IconName::FolderOpen)
                                .label("Open Folder…")
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(OnboardingEvent::OpenFolder)),
                                ),
                        )
                        .child(KeyChord::new(&crate::ui::command_keys_or(
                            "workbench.action.files.openFileFolder",
                            "secondary-o",
                            cx,
                        ))),
                )
                .child(self.render_skip(cx))
                .into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                Button::new("onboarding-import")
                    .primary()
                    .label(self.primary_label())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
            )
            .when(has_source, |this| {
                this.child(
                    Button::new("onboarding-fresh")
                        .outline()
                        .label("Start fresh")
                        .disabled(self.applying)
                        .on_click(cx.listener(|this, _, _, cx| this.start_fresh(cx))),
                )
            })
            .child(div().ml_auto().child(trailing))
            .into_any_element()
    }

    fn render_import_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(self.heading(
                "Moving in from another editor?",
                &format!(
                    "Glint found these editors on {}. Their files are only read, nothing leaves your machine, and nothing changes until you confirm.",
                    glint_theme::platform(cx).this_computer()
                ),
                &t,
            ))
            .child(self.render_import_body(cx))
            .child(self.render_import_actions(cx))
            .into_any_element()
    }

    /// The accents to pick from, as dots in the chosen look's shade (the
    /// theme picker's Nova accents).
    fn render_accents(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let appearance = self.appearance();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(AccentColor::ALL.into_iter().map(|accent| {
                let selected = self.accent == accent;
                div()
                    .id(SharedString::from(format!("accent-{}", accent.name())))
                    .debug_selector(move || format!("onboarding-accent-{}", accent.name()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected {
                        t.text.primary
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .cursor_pointer()
                    .tip(move |_, _| glint_ui::tooltip(accent.name()))
                    .child(
                        div()
                            .size(px(16.))
                            .rounded_full()
                            .bg(accent.swatch(appearance)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_accent(accent, cx)))
            }))
            .into_any_element()
    }

    /// The grays to pick from (shadcn's base colors), as chips.
    fn render_bases(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(BaseColor::ALL.into_iter().map(|base| {
                let selected = self.base == base;
                div()
                    .id(SharedString::from(format!("base-{}", base.name())))
                    .debug_selector(move || format!("onboarding-base-{}", base.name()))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .py(px(4.))
                    .px(px(9.))
                    .rounded(t.radius.md)
                    .border_1()
                    .cursor_pointer()
                    .map(|this| selected_card(this, selected, &t))
                    .child(div().size(px(10.)).rounded_full().bg(base.swatch()))
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(if selected {
                                t.text.primary
                            } else {
                                t.text.secondary
                            })
                            .child(base.name()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_base(base, cx)))
            }))
            .into_any_element()
    }

    /// The styles to pick from (shadcn's), as chips: a corner in the style's
    /// shape, its name, and what it is like in a tooltip.
    fn render_styles(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(Style::ALL.into_iter().map(|style| {
                let selected = self.style == style;
                let corner = Theme::dark().with_style(style).radius.md * 0.45;
                div()
                    .id(SharedString::from(format!("style-{}", style.name())))
                    .debug_selector(move || format!("onboarding-style-{}", style.name()))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .py(px(4.))
                    .px(px(9.))
                    .rounded(t.radius.md)
                    .border_1()
                    .cursor_pointer()
                    .map(|this| selected_card(this, selected, &t))
                    .tip(move |_, _| glint_ui::tooltip(style.description()))
                    .child(
                        div()
                            .size(px(10.))
                            .rounded(corner)
                            .border_1()
                            .border_color(t.text.muted),
                    )
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(if selected {
                                t.text.primary
                            } else {
                                t.text.secondary
                            })
                            .child(style.name()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_style(style, cx)))
            }))
            .into_any_element()
    }

    /// A row of the "Look" section: its label in the left column.
    fn look_row(label: &'static str, content: AnyElement, t: &Theme) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_none()
                    .w(px(90.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(content))
            .into_any_element()
    }

    /// Dark or light, the accent and the grays, compact (the welcome page's
    /// "Look" rows).
    fn render_look(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (accent, base, style) = (self.accent, self.base, self.style);
        let choice = |dark: bool, cx: &mut Context<Self>| {
            let appearance = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            let preview = Theme::nova(appearance, base, accent).with_style(style);
            let selected = self.dark == dark;
            div()
                .id(if dark { "look-dark" } else { "look-light" })
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(8.))
                .px(px(12.))
                .rounded(t.radius.lg)
                .border_1()
                .cursor_pointer()
                .map(|this| selected_card(this, selected, &t))
                .child(theme_swatch(&preview))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.text.primary)
                        .child(if dark { "Dark" } else { "Light" }),
                )
                .child(radio(selected))
                .on_click(cx.listener(move |this, _, _, cx| this.select_theme(dark, cx)))
        };
        let dark = choice(true, cx);
        let light = choice(false, cx);
        let looks = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(dark)
            .child(light)
            .child(
                div()
                    .ml(px(6.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(match &self.theme_key {
                        Some(key) => format!("switch any time with {key}"),
                        None => format!("switch any time: {} → Color Theme", palette_key(cx)),
                    }),
            )
            .into_any_element();
        let accents = self.render_accents(cx);
        let bases = self.render_bases(cx);
        let styles = self.render_styles(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(Self::look_row("Look", looks, &t))
            .child(Self::look_row("Accent", accents, &t))
            .child(Self::look_row("Grays", bases, &t))
            .child(Self::look_row("Style", styles, &t))
            .into_any_element()
    }

    /// The welcome page of a window without a folder: the logo, the theme and
    /// the import, above the bar with the buttons ([`Self::render_page_bar`]).
    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let header = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Logo::new(px(30.)))
            .child(
                div()
                    .text_size(t.font.ui_size)
                    .text_color(t.text.faint)
                    .child(concat!(
                        "v",
                        env!("CARGO_PKG_VERSION"),
                        " · a fast native IDE"
                    )),
            );
        let section = |title: &str, detail: &str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text.primary)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(detail.to_string()),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(header)
            .child(self.heading(
                "Welcome to Glint",
                "Pick a look and bring your setup over from another editor. Nothing changes until you confirm.",
                &t,
            ))
            .child(self.render_look(cx))
            .child(section(
                "Moving in from another editor?",
                &format!(
                    "Glint found these editors on {}. Their files are only read, and nothing leaves your machine.",
                    glint_theme::platform(cx).this_computer()
                ),
            ))
            .child(self.render_import_body(cx))
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(format!(
                        "A folder dropped on the window opens it. Run this again later: {} → Import Settings.",
                        palette_key(cx)
                    )),
            )
            .into_any_element()
    }

    /// The welcome page's bar at the bottom: always in view, however far the
    /// page above it is scrolled.
    fn render_page_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        div()
            .flex()
            .flex_none()
            .justify_center()
            .px(px(32.))
            .py(px(14.))
            .border_t_1()
            .border_color(t.border.subtle)
            .child(
                div()
                    .w_full()
                    .max_w(px(960.))
                    .child(self.render_import_actions(cx)),
            )
            .into_any_element()
    }
}

enum EditorSlot {
    Found(usize),
    Missing(EditorKind),
}

fn missing_name(kind: EditorKind) -> String {
    match kind {
        EditorKind::JetBrains => "IntelliJ IDEA, PyCharm, RustRover…".to_string(),
        other => other.name().to_string(),
    }
}

fn editor_letters(kind: EditorKind) -> &'static str {
    match kind {
        EditorKind::VsCode => "VS",
        EditorKind::Cursor => "Cu",
        EditorKind::Windsurf => "Ws",
        EditorKind::VsCodium => "Vc",
        EditorKind::Zed => "Ze",
        EditorKind::JetBrains => "JB",
        EditorKind::Sublime => "ST",
    }
}

/// The selected-card look (shadcn choice card): a `primary` border on the neutral
/// selected surface (never an emerald fill); otherwise a subtle border.
/// A card or chip that is one of several to pick: the chosen one in the
/// accent's border on the selected fill, one step brighter under the pointer;
/// another one shows the pointer on it with a stronger border.
fn selected_card<E: Styled + InteractiveElement>(el: E, selected: bool, t: &Theme) -> E {
    if selected {
        let hovered = glint_ui::style::selected_hover(t, t.surface.selected_inactive);
        el.border_color(t.accent.primary.alpha(0.7))
            .bg(t.surface.selected_inactive)
            .hover(move |style| style.bg(hovered))
    } else {
        let strong = t.border.strong;
        el.border_color(t.border.subtle)
            .hover(move |style| style.border_color(strong))
    }
}

/// The mark of a choice card: the kit's `RadioGroupItem`, chosen or not. The whole card is what a
/// click picks, so the mark takes neither the click nor the keyboard.
fn radio(on: bool) -> RadioGroupItem {
    RadioGroupItem::new("choice").checked(on).tab_stop(false)
}

fn note(t: &Theme, text: &str) -> AnyElement {
    div()
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.muted)
        .child(text.to_string())
        .into_any_element()
}

fn preview_row(t: &Theme, name: IconName, color: Hsla, text: String, detail: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(24.))
        .child(icon(name, px(12.), color))
        .child(
            div()
                .flex_none()
                .max_w(px(240.))
                .truncate()
                .text_color(t.text.secondary)
                .child(text),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.text.faint)
                .child(detail),
        )
        .into_any_element()
}

/// A tiny window in `theme`'s colors for the welcome page's "Look" choices.
fn theme_swatch(theme: &Theme) -> AnyElement {
    let line = |w: f32, color: Hsla| div().h(px(2.)).w(px(w)).rounded_full().bg(color);
    div()
        .flex()
        .flex_none()
        .gap(px(3.))
        .w(px(44.))
        .h(px(28.))
        .p(px(4.))
        .rounded(theme.radius.sm)
        .border_1()
        .border_color(theme.border.subtle)
        .bg(theme.surface.canvas)
        .child(div().w(px(9.)).rounded(px(2.)).bg(theme.surface.panel))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(2.))
                .bg(theme.surface.panel)
                .child(line(14., theme.syntax.keyword))
                .child(line(10., theme.syntax.string))
                .child(line(12., theme.syntax.function)),
        )
        .into_any_element()
}

/// A miniature window in `theme`'s colors for the theme cards.
fn theme_preview(theme: &Theme) -> AnyElement {
    let bar = |w: f32, color: Hsla| div().h(px(6.)).w(px(w)).rounded_full().bg(color);
    let island = |content: gpui_kit::Div| {
        content
            .rounded(theme.radius.sm)
            .bg(theme.surface.panel)
            .border_1()
            .border_color(theme.border.subtle)
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
    };
    div()
        .h(px(140.))
        .rounded(theme.radius.md)
        .bg(theme.surface.canvas)
        .p(px(6.))
        .flex()
        .gap(px(6.))
        .child(
            island(div().w(px(90.)))
                .child(bar(50., theme.text.muted))
                .child(bar(64., theme.text.faint))
                .child(bar(40., theme.git.modified))
                .child(bar(56., theme.text.faint)),
        )
        .child(
            island(div().flex_1())
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(bar(24., theme.syntax.keyword))
                        .child(bar(70., theme.syntax.function)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .pl(px(12.))
                        .child(bar(30., theme.syntax.keyword))
                        .child(bar(46., theme.syntax.variable))
                        .child(bar(34., theme.syntax.string)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .pl(px(12.))
                        .child(bar(54., theme.syntax.r#type))
                        .child(bar(28., theme.syntax.number)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .pl(px(12.))
                        .child(bar(2., theme.editor.caret_top))
                        .child(bar(60., theme.syntax.comment)),
                )
                .child(bar(10., theme.syntax.punctuation)),
        )
        .into_any_element()
}

/// Writes the import plan (if any), then `workbench.colorTheme`,
/// `glint.theme.baseColor` and `glint.theme.style` (each when it is not the
/// default, or was set) and `glint.keymap.preset` into `settings`. Returns
/// (settings changed, keybindings added).
fn write_onboarding(
    plan: Option<&ImportPlan>,
    settings: &Path,
    theme: &str,
    base: BaseColor,
    style: Style,
    preset: KeymapPreset,
) -> anyhow::Result<(usize, usize)> {
    let (mut changed, mut keys) = (0, 0);
    if let Some(plan) = plan {
        let report = apply(plan)?;
        changed += report.settings_changed;
        keys += report.keybindings_added;
    }
    let original = match std::fs::read_to_string(settings) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            "// Glint settings (JSON with comments). \"Open Settings\" in the command palette lists every key.\n{\n}\n"
                .to_string()
        }
        Err(err) => return Err(saying(err, |err| format!("{}: {err}", settings.display()))),
    };
    let mut text = original.clone();
    let mut writes = vec![
        ("workbench.colorTheme", json!(theme)),
        ("glint.keymap.preset", json!(preset)),
    ];
    if base != BaseColor::Neutral || text.contains("\"glint.theme.baseColor\"") {
        writes.insert(
            1,
            ("glint.theme.baseColor", json!(base.name().to_lowercase())),
        );
    }
    if style != Style::Nova || text.contains("\"glint.theme.style\"") {
        let at = writes.len() - 1;
        writes.insert(
            at,
            ("glint.theme.style", json!(style.name().to_lowercase())),
        );
    }
    for (key, value) in writes {
        let next = set_setting(&text, key, &value, None)
            .map_err(|error| saying(error, |d| format!("{}: {d}", settings.display())))?;
        if next != text {
            changed += 1;
            text = next;
        }
    }
    if text != original {
        write_atomic(settings, &text)
            .map_err(|error| saying(error, |e| format!("{}: {e}", settings.display())))?;
    }
    Ok((changed, keys))
}

impl Render for OnboardingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let content = match self.placement {
            Placement::Tab => div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .child(self.render_steps(cx))
                .child(match self.step {
                    Step::Theme => self.render_theme_step(cx),
                    Step::Import => self.render_import_step(cx),
                })
                .into_any_element(),
            Placement::Page => self.render_page(cx),
        };
        // Centered when it fits; scrolls (never clips) in small windows.
        let body = div()
            // Runs before the page's own scrolling, so a gesture that
            // began over the preview list keeps scrolling the list
            // when the pointer leaves it.
            .on_scroll(
                cx.listener(|this, event, window, cx| this.on_wheel(event, false, window, cx)),
            )
            .min_h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(32.))
            .child(div().w_full().max_w(px(960.)).child(content));
        let view = div()
            .id("onboarding-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary)
            .on_action(
                cx.listener(|_, _: &SkipOnboarding, _, cx| cx.emit(OnboardingEvent::Skipped)),
            )
            .on_action(cx.listener(|this, _: &NextStep, _, cx| this.next(cx)));
        match self.placement {
            Placement::Tab => view.overflow_y_scroll().child(body),
            Placement::Page => view
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("onboarding-page")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(body),
                )
                .child(self.render_page_bar(cx)),
        }
    }
}

/// The command palette's key as the platform writes it (`⇧⌘P`, `Ctrl+Shift+P`).
fn palette_key(cx: &App) -> String {
    crate::ui::command_key_text("workbench.action.showCommands", "secondary-shift-p", cx)
}

/// The keys `preset` gives `commands` on `platform` (GPUI spelling), for the cards
/// that tell the presets apart.
fn preset_keys(preset: KeymapPreset, platform: Platform, commands: [&str; 2]) -> Vec<String> {
    let bindings = preset.bindings(platform);
    commands
        .iter()
        .filter_map(|command| {
            // The preset's own key for the command, else the default it keeps.
            bindings
                .iter()
                .rev()
                .find(|binding| binding.command == *command)
                .map(|binding| binding.keys.to_gpui())
        })
        .collect()
}
