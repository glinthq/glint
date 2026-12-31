//! Agent profiles in the chat: every agent picker lists them under their agent, a chat keeps its
//! profile across a restart, and the usage meter is its account's.

use crate::common;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use common::{frame, open};
use glint_agent::auth::LoginMethod;
use glint_agent::switch::Key;
use glint_agent::usage::{LimitStatus, Source, Window as UsageWindow, WindowKind};
use glint_agent::{Agent, Profile};
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::{switch, usage};
use glint_tools::agents::{self, Agents, Pick};
use gpui_kit::{AnyWindowHandle, Entity, Modifiers, TestAppContext, VisualTestContext};

/// A profile of `agent` with its folder under the test's own.
fn profile(id: &str, name: &str, agent: Agent) -> Profile {
    Profile {
        id: id.into(),
        name: name.into(),
        agent,
        folder: std::env::temp_dir().join("glint-tools-profiles").join(id),
        model: None,
    }
}

/// A blank chat on a machine with the profiles `work` (Claude) and `home` (Codex).
fn open_chat(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AgentView>) {
    let root: PathBuf = std::env::temp_dir().join("glint-tools-profiles-project");
    std::fs::create_dir_all(&root).expect("the project");
    // The chat looks for its agents on threads of their own.
    cx.executor().allow_parking();
    open(cx, move |window, cx| {
        agents::set_agents(
            Agents {
                added: Vec::new(),
                folders: None,
                registry: String::new(),
                profiles: vec![
                    Profile {
                        model: Some("opus".into()),
                        ..profile("work", "Claude · work", Agent::Claude)
                    },
                    profile("home", "Codex · home", Agent::Codex),
                ],
            },
            cx,
        );
        AgentView::new(Some(root), "", window, cx)
    })
}

/// A limit used up to `share`, seen now.
fn used(share: f32) -> UsageWindow {
    let now = SystemTime::now();
    UsageWindow {
        kind: WindowKind::FiveHour,
        status: LimitStatus::Allowed,
        used: Some(share),
        resets_at: Some(now + Duration::from_secs(3600)),
        seen_at: now,
        source: Source::Chat,
    }
}

/// The pickers list each profile under its agent, by its name, and a blank chat has a card for
/// each. The one that is picked is the chat's: its name, its model and its account's meter; the
/// agent's default profile gives the chat its own model back. A default profile renamed in
/// `glint.agent.profiles` (`{"id": "claude", "name": ..}`) goes by that name.
#[gpui_kit::test]
fn a_picked_profile_is_the_chats(cx: &mut TestAppContext) {
    let (window, view) = open_chat(cx);
    cx.update(|cx| {
        agents::set_default_names(vec![(Agent::Claude, "anna".into())], cx);
        usage::record_as(Agent::Claude, None, vec![used(0.2)], cx);
        usage::record_as(Agent::Claude, Some("work"), vec![used(0.7)], cx);
        let of_two = |pick: &Pick| matches!(pick.agent, Agent::Claude | Agent::Codex);
        let picks = agents::picks(cx).into_iter().filter(of_two);
        let listed: Vec<_> = picks
            .map(|pick| (pick.id().to_owned(), pick.label(cx), pick.title(cx)))
            .collect();
        let named = |id: &str, name: &str| (id.to_owned(), name.to_owned(), name.to_owned());
        assert_eq!(
            listed,
            [
                named("claude", "anna"),
                named("work", "Claude · work"),
                named("codex", "Codex"),
                named("home", "Codex · home"),
            ]
        );
    });
    for (id, name, model, meter) in [
        ("work", "Claude · work", "opus", Some("70%")),
        ("claude", "anna", "default", Some("20%")),
        ("home", "Codex · home", "default", None),
    ] {
        let mut visual = VisualTestContext::from_window(window, cx);
        let card = visual.debug_bounds(format!("agent-card-{id}").leak());
        visual.simulate_click(card.expect("its card").center(), Modifiers::none());
        frame(cx, window);
        cx.read(|cx| {
            let view = view.read(cx);
            let pick = view.pick();
            assert_eq!((pick.id(), &*pick.label(cx)), (id, name));
            assert_eq!(view.session().model(), model, "{id}");
            let shown = view.usage_meter(cx).map(|meter| meter.text);
            assert_eq!(shown.as_deref(), meter, "{id}");
        });
    }
}

/// A chat keeps its profile across a restart; one this machine lacks leaves it with its agent's
/// default profile.
#[gpui_kit::test]
fn the_profile_is_saved_and_restored(cx: &mut TestAppContext) {
    let (window, view) = open_chat(cx);
    let work = cx.update(|cx| agents::find_pick("work", cx)).expect("work");
    common::with_window(cx, window, &view, |view, window, cx| {
        view.set_pick(work, window, cx)
    });
    let state = cx.update(|cx| view.read(cx).saved_state());
    assert_eq!(state["profile"], "work", "{state}");

    let (_, restored) = open_chat(cx);
    cx.update(|cx| restored.update(cx, |view, cx| view.restore_state(&state, cx)));
    let pick = cx.update(|cx| restored.read(cx).pick());
    assert_eq!(pick.id(), "work");

    let mut gone = state;
    gone["profile"] = "gone".into();
    let (_, fallen) = open_chat(cx);
    cx.update(|cx| fallen.update(cx, |view, cx| view.restore_state(&gone, cx)));
    let pick = cx.update(|cx| fallen.read(cx).pick());
    assert_eq!(pick, Pick::agent(Agent::Claude));
}

/// The limits a chat was told are those of the account that told them: a blank Codex chat that
/// takes another profile does not tell them as that one's.
#[cfg(unix)]
#[gpui_kit::test]
fn a_profiles_limits_are_its_own(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, codex};
    let (window, view) = open_chat(cx);
    let dir = glint_tools::test_support::TempDir::new("profiles-limits").expect("a folder");
    let told = r#"{"rateLimits":{"primary":{"usedPercent":100,"windowDurationMins":300}}}"#;
    let mut first = codex::handshake(true);
    first.push(codex::notify("account/rateLimits/updated", told));
    // Each account has a process of its own: only the first one's says its limits.
    for (id, script) in [("codex", first), ("home", codex::handshake(true))] {
        let program = fake::write(dir.path(), &script).expect("the stand-in");
        let pick = cx.update(|cx| agents::find_pick(id, cx)).expect("its pick");
        common::with_window(cx, window, &view, |view, window, cx| {
            if id == "codex" {
                view.set_codex_program(&program.display().to_string(), window, cx);
            }
            view.set_pick(pick, window, cx);
        });
        let told = |cx: &gpui_kit::App| -> Vec<String> {
            let known = usage::usage(cx);
            let known = known.accounts(SystemTime::now()).into_iter();
            let id = |(agent, profile, _): (Agent, Option<&str>, _)| {
                profile.unwrap_or(agent.as_str()).to_owned()
            };
            known.map(id).collect()
        };
        common::until(cx, window, &view, id, |view, cx| {
            view.session().signed_in() == Some(true) && !told(cx).is_empty()
        });
        assert_eq!(cx.update(|cx| told(cx)), ["codex"], "{id}");
    }
}

/// Signing in again may be with another account: what the chats were told of the one before is no
/// longer shown. Another machine is signed in on its own: its agent's limits are its chat's alone.
#[cfg(unix)]
#[gpui_kit::test]
fn the_limits_are_those_of_who_is_signed_in(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, codex};
    use glint_platform::remote::{Carrier, Machine, Shell};
    let dir = glint_tools::test_support::TempDir::new("profiles-signed-in").expect("a folder");
    let told = |share: u32| {
        let said = format!(
            r#"{{"rateLimits":{{"primary":{{"usedPercent":{share},"windowDurationMins":300}}}}}}"#
        );
        codex::notify("account/rateLimits/updated", &said)
    };
    let meter = |view: &Entity<AgentView>, cx: &mut TestAppContext| {
        cx.read(|cx| view.read(cx).usage_meter(cx).map(|meter| meter.text))
    };
    let codex_chat = |steps: &[fake::Step], cx: &mut TestAppContext| {
        let (window, view) = open_chat(cx);
        let program = fake::write(dir.path(), steps).expect("the stand-in");
        let pick = cx
            .update(|cx| agents::find_pick("codex", cx))
            .expect("Codex");
        common::with_window(cx, window, &view, |view, window, cx| {
            view.set_codex_program(&program.display().to_string(), window, cx);
            view.set_pick(pick, window, cx);
        });
        (window, view, program)
    };

    let mut steps = codex::handshake(true);
    steps.extend([
        told(70),
        codex::request_of("account/login/start"),
        codex::answer_last(
            r#"{"type":"chatgpt","loginId":"login-1","authUrl":"https://auth.example/login"}"#,
        ),
        codex::notify(
            "account/login/completed",
            r#"{"loginId":"login-1","success":true,"error":null}"#,
        ),
    ]);
    let (window, here, _) = codex_chat(&steps, cx);
    let shows = |view: &AgentView, cx: &gpui_kit::App| view.usage_meter(cx).map(|meter| meter.text);
    common::until(cx, window, &here, "the limits", |view, cx| {
        shows(view, cx).as_deref() == Some("70%")
    });
    let key = Key::new(Agent::Codex, None);
    cx.update(|cx| switch::note_signed_in(Agent::Codex, None, false, cx));
    cx.update(|cx| here.update(cx, |view, cx| view.start_sign_in(LoginMethod::Claude, cx)));
    common::until(cx, window, &here, "the sign-in", |view, _| {
        !view.is_signing_in()
    });
    assert_eq!(meter(&here, cx), None);
    assert!(!cx.read(switch::known).signed_out(&key));
    // The chat still holds what it was told, and hands it in with its next news.
    cx.update(|cx| here.update(cx, |view, cx| view.pump(cx)));
    assert_eq!(meter(&here, cx), None);

    cx.update(|cx| usage::record_as(Agent::Codex, None, vec![used(0.2)], cx));
    let mut steps = codex::handshake(true);
    steps.push(told(90));
    let ssh = fake::write(&dir.path().join("there"), &steps).expect("the stand-in");
    let (window, there) = open_chat(cx);
    let pick = cx
        .update(|cx| agents::find_pick("codex", cx))
        .expect("Codex");
    let remote = glint_agent::remote::Remote {
        machine: Machine {
            ssh,
            target: "pc".into(),
            platform: glint_platform::Platform::Linux,
            shell: Shell::Posix,
            carrier: Carrier::Ssh,
        },
        id: "pc".into(),
        name: "Home PC".into(),
        cwd: "work".into(),
        folder: "work".into(),
        claude: String::new(),
        codex: "codex".into(),
        session: None,
        max: 0,
        chat: false,
    };
    common::with_window(cx, window, &there, |view, window, cx| {
        view.set_pick(pick, window, cx);
        view.set_machine(remote, cx);
        view.send("Hi", cx);
    });
    common::until(cx, window, &there, "the limits there", |view, cx| {
        shows(view, cx).as_deref() == Some("90%")
    });
    assert_eq!(meter(&here, cx).as_deref(), Some("20%"));
}
