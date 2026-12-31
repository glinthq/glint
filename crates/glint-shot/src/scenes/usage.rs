//! An account's usage limits, the context ring and agent profiles.

use std::sync::Arc;
use std::time::Duration;

use crate::demo::Demo;
use crate::scene::{Scene, Step, StepFn, click_on, files, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    // The meter, popover, card and ring in both themes.
    "agent-usage-meter",
    "agent-usage-meter-amber",
    "agent-usage-meter-over",
    "agent-usage-popover",
    "agent-usage-limit-card",
    "agent-context-ring",
    "agent-context-ring-amber",
    "agent-context-nearly-full",
    // Every account's limits in the status bar.
    "status-usage-bar",
    "status-usage-bar-amber-over",
    "status-usage-bar-popover",
    "status-usage-bar-narrow",
    // Agent profiles.
    "agent-profiles",
    "agent-menu-profiles",
    // Going on with the next profile on a usage limit.
    "agent-switch-line",
    "agent-limit-card-ask",
    "profiles-paused",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        // The plan's limits beside the model menu, the popover, the limit's card, and the context's
        // ring and "nearly full" line.
        scene("agent-usage-meter", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Meter(0.42)));
            steps
        }),
        scene("agent-usage-meter-amber", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Meter(0.85)));
            steps
        }),
        scene("agent-usage-meter-over", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Over));
            steps
        }),
        scene("agent-usage-popover", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Popover));
            steps
        }),
        scene("agent-usage-limit-card", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Over));
            steps
        }),
        scene("agent-context-ring", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Context(96_000)));
            steps
        }),
        scene("agent-context-ring-amber", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Context(170_000)));
            steps
        }),
        scene("agent-context-nearly-full", {
            let mut steps = vec![files(open_files)];
            steps.extend(usage_scene(UsageShot::Context(185_000)));
            steps
        }),
    ];

    scenes.extend(profile_scenes(open_files));
    scenes.extend(switch_scenes(open_files));
    scenes.extend(status_usage_scenes(open_files));
    scenes
}

/// What a usage scene shows.
#[derive(Clone, Copy)]
enum UsageShot {
    /// The 5-hour window at this share.
    Meter(f64),
    /// The 5-hour window used up: the meter red and the limit's card.
    Over,
    /// Claude Code's and Codex's windows, the popover open.
    Popover,
    /// The context holding this many tokens of 200k.
    Context(u64),
}

/// A short chat whose stand-in Claude Code reports the plan's windows and the context's
/// fill as `shot` says, then what the scene opens.
fn usage_scene(shot: UsageShot) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // 18:40-ish: two hours and a bit on, on a whole minute.
    let resets = (now + 2 * 3600 + 48 * 60) / 60 * 60;
    let limit = |kind: &str, status: &str, used: Option<f64>, resets: u64| {
        let mut info =
            serde_json::json!({"status": status, "resetsAt": resets, "rateLimitType": kind});
        if let Some(used) = used {
            info["utilization"] = serde_json::json!(used);
        }
        Say::Say(
            serde_json::json!({"type": "rate_limit_event", "rate_limit_info": info}).to_string(),
        )
    };
    let text = |text: &str, tokens: u64| {
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": text}],
                "usage": {"input_tokens": 12, "cache_read_input_tokens": tokens.saturating_sub(12), "cache_creation_input_tokens": 0}}})
            .to_string(),
        )
    };
    let result = |error: Option<&str>| {
        Say::Say(
            serde_json::json!({"type": "result", "subtype": "success", "is_error": error.is_some(),
                "result": error.unwrap_or("Done."), "duration_ms": 64_000, "total_cost_usd": 0.41,
                "modelUsage": {"claude-opus-5-5": {"contextWindow": 200_000}}})
            .to_string(),
        )
    };
    let mut lines = vec![
        Say::Read,
        fake::initialized(),
        fake::session_started("shot-usage"),
        Say::Read,
    ];
    match shot {
        UsageShot::Meter(share) => {
            lines.push(text("The caret now jumps straight to its target when `reduce_motion` is set, and a new test covers it.", 64_000));
            lines.push(limit(
                "five_hour",
                if share >= 0.8 {
                    "allowed_warning"
                } else {
                    "allowed"
                },
                Some(share),
                resets,
            ));
            lines.push(limit(
                "seven_day",
                "allowed",
                Some(0.18),
                resets + 3 * 86_400,
            ));
            lines.push(result(None));
        }
        UsageShot::Over => {
            lines.push(text("I'll run the whole workspace's tests next.", 64_000));
            lines.push(limit(
                "seven_day",
                "allowed",
                Some(0.46),
                resets + 3 * 86_400,
            ));
            lines.push(limit("five_hour", "rejected", Some(1.0), resets));
            let error = format!("Claude AI usage limit reached|{resets}");
            lines.push(Say::Say(
                serde_json::json!({"type": "assistant", "error": "rate_limit", "message": {"id": "e1", "content": [
                    {"type": "text", "text": error}]}})
                .to_string(),
            ));
            lines.push(result(Some(&error)));
        }
        UsageShot::Popover => {
            lines.push(text("The caret now jumps straight to its target when `reduce_motion` is set, and a new test covers it.", 64_000));
            lines.push(limit("five_hour", "allowed", Some(0.42), resets));
            lines.push(limit(
                "seven_day",
                "allowed",
                Some(0.18),
                resets + 3 * 86_400,
            ));
            lines.push(limit(
                "seven_day_opus",
                "allowed",
                Some(0.27),
                resets + 3 * 86_400,
            ));
            lines.push(result(None));
        }
        UsageShot::Context(tokens) => {
            lines.push(text("The caret now jumps straight to its target when `reduce_motion` is set, and a new test covers it.", tokens));
            lines.push(limit("five_hour", "allowed", Some(0.42), resets));
            lines.push(result(None));
        }
    }
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let Ok(script) = fake::write(&root.join(".glint/fake-usage"), &lines) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&script.display().to_string(), window, cx);
                view.send("Make the caret animation respect Reduce Motion.", cx);
            });
        }
    })];
    steps.extend([wait(), wait(), wait()]);
    if let UsageShot::Popover = shot {
        steps.push(step(move |ws, _, cx| {
            let window = |kind, used: f32, away: u64| glint_agent::usage::Window {
                kind,
                status: glint_agent::usage::LimitStatus::Allowed,
                used: Some(used),
                resets_at: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now + away)),
                seen_at: std::time::SystemTime::now() - std::time::Duration::from_secs(12 * 60),
                source: glint_agent::usage::Source::Chat,
            };
            glint_agent_ui::agent::usage::record_as(
                glint_agent::Agent::Codex,
                None,
                vec![
                    window(
                        glint_agent::usage::WindowKind::FiveHour,
                        0.62,
                        3600 + 20 * 60,
                    ),
                    window(glint_agent::usage::WindowKind::Weekly, 0.30, 4 * 86_400),
                ],
                cx,
            );
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.show_usage(cx));
            }
        }));
        steps.push(wait());
    }
    steps
}

/// The settings of the scenes of agent profiles: two profiles of Claude Code and one of Codex.
pub(crate) const PROFILE_SETTINGS: &str = r#"{
    "glint.agent.profiles": [
        {"id": "work", "name": "Claude · work", "agent": "claude", "model": "opus"},
        {"id": "personal", "name": "Claude · personal", "agent": "claude"},
        {"id": "codex-team", "name": "Codex · team", "agent": "codex"}
    ]
}"#;

/// Every signed-in account's limits at the status bar's left end — two Claude Code accounts and
/// Codex's default (38% and 72%, 30%); one amber and one over; the popover open from the bar, where
/// Codex's numbers are older than the others; and a narrow window.
fn status_usage_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::Agent;
    use glint_agent::usage::{LimitStatus, Source, Window, WindowKind};
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let settings =
        || step(|_, _, cx| glint_base::config::set_user_settings_text(PROFILE_SETTINGS, cx));
    // (agent, profile, 5-hour share, status, weekly share)
    type Account = (Agent, Option<&'static str>, f32, LimitStatus, f32);
    // `codex_ago`: how many minutes ago Codex's numbers were read; the others' 3.
    let numbers = |accounts: &'static [Account], codex_ago: u64| {
        step(move |_, _, cx| {
            let now = std::time::SystemTime::now();
            let at = |hours: u64| {
                // On a whole minute, as a service gives it.
                let unix = now
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
                    + hours * 3600
                    + 48 * 60;
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix / 60 * 60)
            };
            for (agent, profile, five, status, weekly) in accounts {
                let (source, ago) = match agent {
                    Agent::Codex => (Source::Codex, codex_ago),
                    _ => (Source::Anthropic, 3),
                };
                let window = |kind, used: f32, status, hours| Window {
                    kind,
                    status,
                    used: Some(used),
                    resets_at: Some(at(hours)),
                    seen_at: now - std::time::Duration::from_secs(ago * 60),
                    source,
                };
                glint_agent_ui::agent::usage::record_as(
                    *agent,
                    *profile,
                    vec![
                        window(WindowKind::FiveHour, *five, *status, 2),
                        window(WindowKind::Weekly, *weekly, LimitStatus::Allowed, 80),
                    ],
                    cx,
                );
            }
        })
    };
    const CALM: &[Account] = &[
        (Agent::Claude, None, 0.38, LimitStatus::Allowed, 0.21),
        (
            Agent::Claude,
            Some("work"),
            0.72,
            LimitStatus::Allowed,
            0.44,
        ),
        (Agent::Codex, None, 0.12, LimitStatus::Allowed, 0.30),
    ];
    let popover = || {
        vec![
            files(),
            settings(),
            numbers(CALM, 40),
            step(|ws, _, cx| ws.set_usage_open(true, cx)),
        ]
    };
    const TIGHT: &[Account] = &[
        (Agent::Claude, None, 0.86, LimitStatus::Warning, 0.52),
        (
            Agent::Claude,
            Some("work"),
            1.0,
            LimitStatus::Rejected,
            0.61,
        ),
        (Agent::Codex, None, 0.12, LimitStatus::Allowed, 0.30),
    ];
    vec![
        scene(
            "status-usage-bar",
            vec![files(), settings(), numbers(CALM, 3)],
        ),
        scene(
            "status-usage-bar-amber-over",
            vec![files(), settings(), numbers(TIGHT, 3)],
        ),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene(
                "ru-status-usage-bar-amber-over",
                vec![files(), settings(), numbers(TIGHT, 3)],
            )
        },
        scene("status-usage-bar-popover", popover()),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene("ru-status-usage-bar-popover", popover())
        },
        Scene {
            width: 600.,
            ..scene(
                "status-usage-bar-narrow",
                vec![files(), settings(), numbers(CALM, 3)],
            )
        },
    ]
}

/// A chat on `Claude · personal` whose turn ends on the 5-hour limit, with
/// `glint.agent.switchOnLimit` = `mode`: `on` goes on with the next profile (the switch line, then
/// the turn on it); `ask` keeps the limit card with Continue on the next profile.
fn switch_scene(mode: &'static str) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let resets = (now + 2 * 3600 + 48 * 60) / 60 * 60;
    let say = |line: serde_json::Value| Say::Say(line.to_string());
    let error = format!("Claude AI usage limit reached|{resets}");
    let first = vec![
        Say::Read,
        fake::initialized(),
        fake::session_started("shot-switch"),
        Say::Read,
        say(
            serde_json::json!({"type": "rate_limit_event", "rate_limit_info":
            {"status": "rejected", "resetsAt": resets, "rateLimitType": "five_hour", "utilization": 1.0}}),
        ),
        say(
            serde_json::json!({"type": "assistant", "error": "rate_limit", "message": {"id": "e1",
            "content": [{"type": "text", "text": error}]}}),
        ),
        say(
            serde_json::json!({"type": "result", "subtype": "success", "is_error": true,
            "result": error, "duration_ms": 2_000}),
        ),
    ];
    let second = vec![
        Say::Read,
        fake::initialized(),
        fake::session_started("shot-switch"),
        Say::Read,
        say(
            serde_json::json!({"type": "assistant", "message": {"id": "m2", "content": [
            {"type": "text", "text": "The caret now jumps straight to its target when `reduce_motion` is set, and a new test covers it."}]}}),
        ),
        say(
            serde_json::json!({"type": "result", "subtype": "success", "is_error": false,
            "result": "Done.", "duration_ms": 41_000, "total_cost_usd": 0.27}),
        ),
    ];
    let settings = PROFILE_SETTINGS.replacen(
        "\"glint.agent.profiles\"",
        &format!("\"glint.agent.switchOnLimit\": \"{mode}\",\n    \"glint.agent.profiles\""),
        1,
    );
    let mut steps = vec![step(move |ws, window, cx| {
        glint_base::config::set_user_settings_text(&settings, cx);
        let Some(root) = ws.root(cx) else { return };
        let dir = root.join(".glint/fake-switch");
        std::fs::remove_dir_all(&dir).ok();
        // One script per process, in order: the profile that runs out, then the next one.
        let (Ok(one), Ok(two)) = (
            fake::write(&dir.join("one"), &first),
            fake::write(&dir.join("two"), &second),
        ) else {
            return;
        };
        let program = dir.join("claude");
        let wrapper = format!(
            "#!/bin/sh\n[ \"$1\" = auth ] && {{ printf '{{\"loggedIn\":true}}'; exit 0; }}\nif [ -e '{seen}' ]; then exec '{two}' \"$@\"; fi\ntouch '{seen}'\nexec '{one}' \"$@\"\n",
            seen = dir.join("seen").display(),
            one = one.display(),
            two = two.display(),
        );
        if std::fs::write(&program, wrapper).is_err() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).ok();
        }
        // The transcript the switch carries to the next profile's folder.
        let personal = glint_tools::agents::profile("personal", cx);
        if let Some(path) =
            glint_agent::switch::claude_transcript(personal.as_ref(), &root, "shot-switch")
        {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(&path, "{}\n").ok();
        }
        ws.open_agent_chat(window, cx);
        let pick = glint_tools::agents::find_pick("personal", cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&program.display().to_string(), window, cx);
                if let Some(pick) = pick.clone() {
                    view.set_pick(pick, window, cx);
                }
                view.send("Make the caret animation respect Reduce Motion.", cx);
            });
        }
    })];
    steps.extend([wait(), wait(), wait(), wait(), wait()]);
    steps
}

/// The switch line, the limit card with Continue on the next profile (`ask`), and the Agent
/// Profiles page with a paused profile.
fn switch_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let paused_page = step(|ws, window, cx| {
        use glint_pickers::profiles_picker::Account;
        glint_base::config::set_user_settings_text(
            &PROFILE_SETTINGS.replace(
                r#""name": "Claude · work", "agent": "claude", "model": "opus"}"#,
                r#""name": "Claude · work", "agent": "claude", "model": "opus", "paused": true}"#,
            ),
            cx,
        );
        let accounts = [
            ("claude", Account::SignedIn("anna@example.com · max".into())),
            ("codex", Account::SignedIn("Logged in using ChatGPT".into())),
            (
                "work",
                Account::SignedIn("anna@company.example · team".into()),
            ),
            (
                "personal",
                Account::SignedIn("anna.home@example.com · pro".into()),
            ),
            (
                "codex-team",
                Account::SignedIn("Logged in using an API key".into()),
            ),
        ]
        .into_iter()
        .map(|(key, account)| (key.to_owned(), account))
        .collect();
        ws.stand_in_profile_accounts(accounts);
        page_numbers(cx);
        ws.open_profiles(window, cx);
        if let Some(picker) = ws.profiles_picker() {
            picker.update(cx, |picker, cx| {
                picker.delegate.select("work");
                cx.notify();
            });
        }
    });
    vec![
        scene("agent-switch-line", {
            let mut steps = vec![files()];
            steps.extend(switch_scene("on"));
            steps
        }),
        scene("agent-limit-card-ask", {
            let mut steps = vec![files()];
            steps.extend(switch_scene("ask"));
            steps
        }),
        scene("profiles-paused", vec![files(), paused_page]),
    ]
}

/// Some accounts' limits for the Agent Profiles page: both of `work`, near its weekly one, the
/// weekly ones alone of Claude Code's own account, and none of Codex's `team`.
fn page_numbers(cx: &mut gpui_kit::App) {
    use glint_agent::Agent;
    use glint_agent::usage::WindowKind;
    let now = std::time::SystemTime::now();
    let window = |kind: WindowKind, share: f32| {
        let hours = if kind == WindowKind::FiveHour { 2 } else { 80 };
        glint_agent::usage::Window {
            kind,
            status: glint_agent::usage::LimitStatus::Allowed,
            used: Some(share),
            resets_at: Some(now + Duration::from_secs(hours * 3600 + 48 * 60)),
            seen_at: now,
            source: glint_agent::usage::Source::Chat,
        }
    };
    for (agent, profile, windows) in [
        (
            Agent::Claude,
            None,
            vec![
                window(WindowKind::Weekly, 0.46),
                window(WindowKind::WeeklyOpus, 0.31),
            ],
        ),
        (
            Agent::Claude,
            Some("work"),
            vec![
                window(WindowKind::FiveHour, 0.38),
                window(WindowKind::Weekly, 0.84),
            ],
        ),
        (
            Agent::Codex,
            None,
            vec![
                window(WindowKind::FiveHour, 0.12),
                window(WindowKind::Weekly, 0.30),
            ],
        ),
    ] {
        glint_agent_ui::agent::usage::record_as(agent, profile, windows, cx);
    }
}

/// The Agent Profiles page with a signed-out profile selected, in English and in Russian, and the
/// agent menu listing profiles under their agent.
fn profile_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_pickers::profiles_picker::Account;
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let settings =
        || step(|_, _, cx| glint_base::config::set_user_settings_text(PROFILE_SETTINGS, cx));
    let page = |selected: &'static str| {
        step(move |ws, window, cx| {
            let accounts = [
                ("claude", Account::SignedIn("anna@example.com · max".into())),
                ("codex", Account::SignedIn("Logged in using ChatGPT".into())),
                (
                    "work",
                    Account::SignedIn("anna@company.example · team".into()),
                ),
                ("personal", Account::SignedOut),
                (
                    "codex-team",
                    Account::SignedIn("Logged in using an API key".into()),
                ),
            ]
            .into_iter()
            .map(|(key, account)| (key.to_owned(), account))
            .collect();
            ws.stand_in_profile_accounts(accounts);
            page_numbers(cx);
            ws.open_profiles(window, cx);
            if let Some(picker) = ws.profiles_picker() {
                picker.update(cx, |picker, cx| {
                    picker.delegate.select(selected);
                    cx.notify();
                });
            }
        })
    };
    vec![
        scene(
            "agent-profiles",
            vec![files(), settings(), page("personal")],
        ),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene("ru-agent-profiles", vec![files(), settings(), page("work")])
        },
        Scene {
            signed_in: true,
            ..scene(
                "agent-menu-profiles",
                vec![
                    files(),
                    settings(),
                    step(|ws, window, cx| {
                        ws.open_agent_chat(window, cx);
                        let work = glint_tools::agents::find_pick("work", cx);
                        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                            let view = item.read(cx).tool().clone();
                            if let Some(work) = work.clone() {
                                view.update(cx, |view, cx| view.set_pick(work, window, cx));
                            }
                        }
                    }),
                    step(|_, _, _| {}),
                    click_on("agent-agent"),
                    step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
                ],
            )
        },
    ]
}
