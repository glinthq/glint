//! The list of what is left before tasks can run on another machine: shown after pairing and on
//! Check, filled as each answer comes ([`crate::machine_setup`]).
//!
//! The card draws what the workspace says ([`Setup`]) and hands a press back ([`SetupAct`]).
//! It holds only what is typed and folded: the code of a sign-in, and whether How to Fix is open.

use std::rc::Rc;

use glint_kit::button::Button;
use glint_kit::code_block::{CodeBlock, CodeBlockContent};
use glint_kit::input::Input;
use glint_l10n::{Locale, tr};
use glint_platform::Platform;
use glint_ui::{DialogCard, IconButton, IconName, icon};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};

use crate::machine_parts::{auto_locked, auto_select, state_line};
use crate::machine_setup::{Fix, Left, Mark, Need, Program, Reach, Report, Row, ours_is_older};

/// Width of the card.
const WIDTH: f32 = 560.;

/// What stands before a row's words: its sign and the gap after it.
const INDENT: f32 = 28.;

/// How many of an installer's last lines the card shows.
pub const LAST_LINES: usize = 8;

/// An installer that runs there, or did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installing {
    /// What it installs.
    pub program: Program,
    /// The last lines of its output.
    pub lines: Vec<String>,
    /// Why it did not work, once it ended.
    pub failed: Option<String>,
}

/// How far a sign-in there is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInStep {
    /// The agent there was started; it has not named its page yet.
    Starting,
    /// Its page is open in this computer's browser.
    Page {
        /// The page's address, to open it again.
        url: String,
        /// The code to type on the page; `None` when the page gives one to type here.
        code: Option<String>,
    },
    /// The code typed here was sent there.
    Sent,
    /// It did not work, and why.
    Failed(String),
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    /// The machine's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What is known of it.
    pub report: Report,
    /// It was paired by code: Glint is there, and can install.
    pub by_code: bool,
    /// Auto may start tasks there.
    pub auto: bool,
    /// The open project's own settings choose the machines of Auto.
    pub auto_by_project: bool,
    /// It is the only machine that Auto may start tasks on.
    pub last_of_auto: bool,
    /// The installer.
    pub installing: Option<Installing>,
    /// The sign-in there of the profile with this key.
    pub signing_in: Option<(String, SignInStep)>,
}

/// What the card asks the workspace to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupAct {
    /// Run this program's installer there.
    Install(Program),
    /// Stop the installer.
    StopInstall,
    /// Put this on the clipboard.
    Copy(String),
    /// Sign the profile with this key in there.
    SignIn(String),
    /// Send this code to the sign-in.
    SendCode(String),
    /// Open the sign-in's page again.
    OpenPage(String),
    /// Give the sign-in up.
    StopSignIn,
    /// Whether Auto may start tasks there.
    Auto(bool),
    /// Ask everything again.
    Check,
    /// Look for a newer Glint here.
    Update,
    /// Close the list.
    Done,
}

/// Does what the card was asked for.
pub type SetupHost = Rc<dyn Fn(SetupAct, &mut Window, &mut App)>;

/// The card. See the [module docs](self).
pub struct SetupCard {
    setup: Setup,
    host: SetupHost,
    code: Entity<InputState>,
    /// How to Fix is open.
    how: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SetupCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SetupCard {
    /// The card, showing `setup`, its acts handed to `host`.
    pub fn new(setup: Setup, host: SetupHost, window: &mut Window, cx: &mut Context<Self>) -> Self {
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this, window, cx| {
            this.act(SetupAct::Done, window, cx);
            true
        });
        let code = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!(glint_ui::locale(cx), "Paste the code from the page"))
        });
        let typed =
            cx.subscribe_in(
                &code,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.send_code(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        Self {
            setup,
            host,
            code,
            how: false,
            focus: cx.focus_handle(),
            _subscriptions: vec![typed],
        }
    }

    /// Shows `setup` instead. The field of a sign-in's code takes the keyboard when it comes.
    pub fn set(&mut self, setup: Setup, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup == setup {
            return;
        }
        let asked = self.asks_for_a_code();
        self.setup = setup;
        if self.asks_for_a_code() && !asked {
            self.code.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        } else if asked && !self.asks_for_a_code() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// What it shows.
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// The state beside the machine's name: "1 thing left".
    pub fn header(&self, locale: Locale) -> String {
        self.setup.report.header_in(locale)
    }

    /// The rows it shows now.
    pub fn rows(&self, locale: Locale) -> Vec<Row> {
        let mut rows = self.setup.report.rows(self.setup.by_code, locale);
        // A sign-in begun from a machine's accounts, of a profile that has no row here.
        if let Some((key, _)) = &self.setup.signing_in
            && !rows
                .iter()
                .any(|row| row.need == Need::Account(key.clone()))
            && let Some((who, account)) = self
                .setup
                .report
                .accounts
                .iter()
                .find(|(who, _)| who.key == *key)
        {
            rows.push(Row::of_account(who, account, locale));
        }
        rows
    }

    /// The field for the code of a sign-in (tests).
    pub fn code_field(&self) -> &Entity<InputState> {
        &self.code
    }

    fn asks_for_a_code(&self) -> bool {
        matches!(
            &self.setup.signing_in,
            Some((_, SignInStep::Page { code: None, .. }))
        )
    }

    fn act(&self, act: SetupAct, window: &mut Window, cx: &mut App) {
        let host = self.host.clone();
        window.defer(cx, move |window, cx| host(act, window, cx));
    }

    fn send_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        if !code.is_empty() && self.asks_for_a_code() {
            self.act(SetupAct::SendCode(code), window, cx);
        }
    }

    /// A button of a row that does `act`.
    fn button(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        act: SetupAct,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .outline()
            .small()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| this.act(act.clone(), window, cx)))
    }

    /// What stands under a row, in line with its words.
    fn under(&self, t: &glint_theme::Theme) -> Div {
        div()
            .pl(px(INDENT))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .whitespace_normal()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.secondary)
    }

    fn render_row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let sign = match row.mark {
            Mark::Asking => glint_ui::spinner(px(16.), t.text.faint, cx).into_any_element(),
            Mark::Good => icon(IconName::CircleCheck, px(16.), t.status.success).into_any_element(),
            Mark::Left => icon(IconName::CircleAlert, px(16.), t.status.warning).into_any_element(),
            Mark::Optional | Mark::NotAsked => {
                icon(IconName::Circle, px(16.), t.text.faint).into_any_element()
            }
        };
        let installing = match (&self.setup.installing, &row.need) {
            (Some(installing), Need::Program(program)) if installing.program == *program => {
                Some(installing.clone())
            }
            _ => None,
        };
        let signing_in = match (&self.setup.signing_in, &row.need) {
            (Some((key, step)), Need::Account(of)) if key == of => Some(step.clone()),
            _ => None,
        };
        let says = match (&installing, &signing_in) {
            (Some(Installing { failed: None, .. }), _) => tr!(locale, "installing…").to_owned(),
            (
                Some(Installing {
                    failed: Some(_), ..
                }),
                _,
            ) => tr!(locale, "the installer did not work").to_owned(),
            (_, Some(SignInStep::Failed(_)) | None) => row.says.clone(),
            (_, Some(_)) => tr!(locale, "signing in…").to_owned(),
        };
        let buttons = self.render_buttons(&row, installing.as_ref(), signing_in.as_ref(), cx);
        let name = row.name.clone();
        let line = div()
            .debug_selector(move || format!("machine-setup-row-{name}"))
            .flex()
            .items_center()
            .min_h(px(32.))
            .gap(px(12.))
            .child(div().flex_none().size(px(16.)).child(sign))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(t.text.primary)
                            .child(row.name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.muted)
                            .child(says),
                    ),
            )
            .children(buttons);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(line)
            .children(self.render_install(&row, installing.as_ref(), &t, cx))
            .children(signing_in.and_then(|step| self.render_sign_in(&step, &t, cx)))
            .children(self.render_advice(&row, &t, cx))
            .into_any_element()
    }

    /// The buttons at the end of a row.
    fn render_buttons(
        &self,
        row: &Row,
        installing: Option<&Installing>,
        signing_in: Option<&SignInStep>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let locale = glint_ui::locale(cx);
        if let Some(Installing { failed: None, .. }) = installing {
            let stop = Self::button(
                "machine-setup-stop-install",
                tr!(locale, "Cancel"),
                SetupAct::StopInstall,
                cx,
            );
            return vec![stop.into_any_element()];
        }
        if !matches!(signing_in, None | Some(SignInStep::Failed(_))) {
            let stop = Self::button(
                "machine-setup-stop-sign-in",
                tr!(locale, "Cancel"),
                SetupAct::StopSignIn,
                cx,
            );
            return vec![stop.into_any_element()];
        }
        let Some(fix) = row.fix.clone() else {
            return Vec::new();
        };
        // One installer and one sign-in at a time.
        let busy = matches!(
            &self.setup.installing,
            Some(Installing { failed: None, .. })
        ) || !matches!(
            &self.setup.signing_in,
            None | Some((_, SignInStep::Failed(_)))
        );
        match fix {
            Fix::Install(program) => {
                let id = match program {
                    Program::Git => "machine-setup-install-git",
                    Program::Claude => "machine-setup-install-claude",
                    Program::Codex => "machine-setup-install-codex",
                };
                let label = match installing {
                    Some(_) => tr!(locale, "Retry"),
                    None => tr!(locale, "Install"),
                };
                let install = Self::button(id, label, SetupAct::Install(program), cx)
                    .icon_start(IconName::Download)
                    .disabled(busy);
                let install = match row.mark {
                    Mark::Left => install.primary(),
                    _ => install,
                };
                let copy = installing.and(row.command.clone()).map(|command| {
                    Self::button(
                        "machine-setup-copy-failed",
                        tr!(locale, "Copy Command"),
                        SetupAct::Copy(command),
                        cx,
                    )
                    .into_any_element()
                });
                copy.into_iter()
                    .chain([install.into_any_element()])
                    .collect()
            }
            Fix::Copy(command) => {
                let id = match row.need {
                    Need::Program(Program::Git) => "machine-setup-copy-git",
                    Need::Program(Program::Claude) => "machine-setup-copy-claude",
                    _ => "machine-setup-copy-codex",
                };
                let copy = Self::button(
                    id,
                    tr!(locale, "Copy Command"),
                    SetupAct::Copy(command.clone()),
                    cx,
                );
                if command.is_empty() {
                    Vec::new()
                } else {
                    vec![copy.into_any_element()]
                }
            }
            Fix::SignIn(key) => {
                // Several accounts can wait for their sign-in at once, and two buttons of one id
                // share the keyboard's focus.
                let id = SharedString::from(format!("machine-setup-sign-in-{key}"));
                let sign_in = Self::button(id, tr!(locale, "Sign In"), SetupAct::SignIn(key), cx)
                    .icon_start(IconName::LogIn)
                    .disabled(busy);
                let sign_in = match row.mark {
                    Mark::Left => sign_in.primary(),
                    _ => sign_in,
                };
                vec![sign_in.into_any_element()]
            }
            Fix::HowToFix => vec![
                Button::new("machine-setup-how")
                    .outline()
                    .small()
                    .label(tr!(locale, "How to Fix"))
                    .open(self.how)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.how = !this.how;
                        cx.notify();
                    }))
                    .into_any_element(),
            ],
        }
    }

    /// The installer's command before it runs, then its last lines and why it failed.
    fn render_install(
        &self,
        row: &Row,
        installing: Option<&Installing>,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let locale = glint_ui::locale(cx);
        let installs = matches!(row.fix, Some(Fix::Install(_) | Fix::Copy(_)));
        let command = row.command.clone().filter(|_| installs);
        if command.is_none() && installing.is_none() {
            return None;
        }
        let asks_there = matches!(row.fix, Some(Fix::Install(Program::Git)))
            && self.setup.report.platform == Some(Platform::Windows);
        let mut under = self.under(t).children(command.map(|command| {
            div()
                .debug_selector(|| "machine-setup-command".into())
                .font_family(t.font.code_family.clone())
                .text_color(t.text.faint)
                .child(command)
        }));
        if let Some(installing) = installing {
            if !installing.lines.is_empty() {
                let from = installing.lines.len().saturating_sub(LAST_LINES);
                let lines = installing.lines[from..].join("\n");
                under = under.child(
                    CodeBlock::new("machine-setup-output")
                        .small()
                        .content(CodeBlockContent::new().text(&lines)),
                );
            }
            under = match &installing.failed {
                Some(why) => under.child(
                    div()
                        .debug_selector(|| "machine-setup-install-failed".into())
                        .text_color(t.status.error)
                        .child(why.clone()),
                ),
                None if asks_there => under.child(tr!(
                    locale,
                    "If Windows asks for a permission there, confirm it on the PC's screen."
                )),
                None => under,
            };
        }
        Some(under.into_any_element())
    }

    fn render_sign_in(
        &self,
        step: &SignInStep,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let locale = glint_ui::locale(cx);
        let under = self.under(t);
        Some(
            match step {
                SignInStep::Starting => return None,
                SignInStep::Sent => under.child(tr!(locale, "The code was sent. Waiting…")),
                SignInStep::Failed(why) => under.child(
                    div()
                        .debug_selector(|| "machine-setup-sign-in-failed".into())
                        .text_color(t.status.error)
                        .child(why.clone()),
                ),
                SignInStep::Page { url, code } => {
                    let again = Self::button(
                        "machine-setup-open-page",
                        tr!(locale, "Open the Page Again"),
                        SetupAct::OpenPage(url.clone()),
                        cx,
                    );
                    match code {
                        Some(code) => under
                            .child(tr!(
                                locale,
                                "The page is open in your browser here. Type this code on it:"
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .debug_selector(|| "machine-setup-code".into())
                                            .text_size(px(20.))
                                            .font_family(t.font.code_family.clone())
                                            .text_color(t.text.primary)
                                            .child(code.clone()),
                                    )
                                    .child(Self::button(
                                        "machine-setup-copy-code",
                                        tr!(locale, "Copy"),
                                        SetupAct::Copy(code.clone()),
                                        cx,
                                    ))
                                    .child(again),
                            ),
                        None => under
                            .child(tr!(
                                locale,
                                "The page is open in your browser here. Sign in, then paste the code it shows."
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.code)))
                                    .child(
                                        Button::new("machine-setup-send-code")
                                            .primary()
                                            .label(tr!(locale, "Continue"))
                                            .disabled(self.code.read(cx).value().trim().is_empty())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.send_code(window, cx)
                                            })),
                                    ),
                            )
                            .child(div().flex().child(again)),
                    }
                }
            }
            .into_any_element(),
        )
    }

    /// What How to Fix says.
    fn render_advice(
        &self,
        row: &Row,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let advice = row.advice.clone().filter(|_| self.how)?;
        let locale = glint_ui::locale(cx);
        let command = row.command.clone();
        Some(
            self.under(t)
                .child(
                    div()
                        .debug_selector(|| "machine-setup-advice".into())
                        .child(advice),
                )
                .when_some(command, |under, command| {
                    under.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(t.font.code_family.clone())
                                    .text_color(t.text.faint)
                                    .child(command.clone()),
                            )
                            .child(Self::button(
                                "machine-setup-copy-origin",
                                tr!(locale, "Copy Command"),
                                SetupAct::Copy(command),
                                cx,
                            )),
                    )
                })
                .into_any_element(),
        )
    }

    /// What stands in place of the rows while the machine does not answer.
    fn render_unreached(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let report = &self.setup.report;
        let update =
            matches!(&report.reach, Reach::VersionsDiffer(theirs) if ours_is_older(theirs));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .debug_selector(|| "machine-setup-unreached".into())
                    .whitespace_normal()
                    .text_color(t.text.secondary)
                    .child(report.header_in(locale)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .when(update, |buttons| {
                        buttons.child(
                            Self::button(
                                "machine-setup-update",
                                tr!(locale, "Update"),
                                SetupAct::Update,
                                cx,
                            )
                            .primary(),
                        )
                    })
                    .child(Self::button(
                        "machine-setup-check",
                        tr!(locale, "Check Again"),
                        SetupAct::Check,
                        cx,
                    )),
            )
            .into_any_element()
    }
}

impl Render for SetupCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let setup = &self.setup;
        let rows = self.rows(locale);
        // The whole reason stands in the body.
        let state = match (&setup.report.reach, rows.is_empty()) {
            (_, true) => setup.report.state_in(locale),
            _ => setup.report.header_in(locale),
        };
        let state = state_line(&setup.report, state, &t)
            .debug_selector(|| "machine-setup-state".into())
            .text_size(t.font.ui_size_sm)
            .text_color(match (&setup.report.reach, setup.report.left()) {
                (Reach::Online, Left::Things(1..)) => t.status.warning,
                _ => t.text.secondary,
            });
        let this = cx.entity().downgrade();
        let auto = auto_select(
            "machine-setup-auto",
            setup.auto,
            auto_locked(setup.auto_by_project, setup.last_of_auto, locale),
            locale,
            move |auto, window, cx| {
                this.update(cx, |this, cx| this.act(SetupAct::Auto(auto), window, cx))
                    .ok();
            },
        );
        let ready = setup.report.is_ready();
        let done = Button::new("machine-setup-done")
            .label(tr!(locale, "Done"))
            .on_click(cx.listener(|this, _, window, cx| this.act(SetupAct::Done, window, cx)));
        let mut card = DialogCard::new("machine-setup", px(WIDTH))
            .keyboard(&self.focus)
            .track_focus(&self.focus)
            .on_close(cx.listener(|this, _, window, cx| this.act(SetupAct::Done, window, cx)))
            .title(setup.name.clone())
            .title_icon(IconName::Monitor)
            .title_end(state)
            .footer_start(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_color(t.text.muted)
                            .child(tr!(locale, "New tasks")),
                    )
                    .child(auto),
            )
            // What was mended on that computer itself (a key for GitHub, git) is asked again from
            // here.
            .when(
                !rows.is_empty() && matches!(setup.report.left(), Left::Things(1..)),
                |card| {
                    card.button(
                        IconButton::new("machine-setup-check", IconName::RefreshCw)
                            .tooltip(tr!(locale, "Check Again"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(SetupAct::Check, window, cx)
                            })),
                    )
                },
            )
            .button(if ready {
                done.primary()
            } else {
                done.outline()
            });
        if rows.is_empty() {
            return card.child(self.render_unreached(cx));
        }
        for row in rows {
            card = card.child(self.render_row(row, cx));
        }
        card
    }
}
