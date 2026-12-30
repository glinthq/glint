//! Which account of an agent comes next when one is spent.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_agent::switch::*;
use glint_agent::usage::{LimitStatus, Source, Usage, Window, WindowKind};
use glint_agent::{Agent, Profile};

/// Claude: default, work, home, spare; Codex: c-work between them.
fn profiles() -> [Profile; 4] {
    [
        ("work", Agent::Claude),
        ("c-work", Agent::Codex),
        ("home", Agent::Claude),
        ("spare", Agent::Claude),
    ]
    .map(|(id, agent)| Profile {
        id: id.into(),
        name: format!("{} · {id}", agent.label()),
        agent,
        folder: PathBuf::from(id),
        model: None,
    })
}

/// `usage` learns that the account ran into its limit, which lifts at `reset`.
fn spend(usage: &mut Usage, agent: Agent, profile: &str, reset: SystemTime) {
    let refused = Window {
        kind: WindowKind::FiveHour,
        status: LimitStatus::Rejected,
        used: Some(1.0),
        resets_at: Some(reset),
        seen_at: reset - Duration::from_secs(3600),
        source: Source::Chat,
    };
    usage.record_as(agent, Some(profile), refused);
}

/// An account as these tests name it: its profile's id, "default" without one.
fn id(account: &Account) -> &str {
    account.id().unwrap_or("default")
}

/// The accounts of the chat's agent after its own, in order and going round, but for those that are
/// paused, signed out or spent.
#[test]
fn the_next_account_after_a_limit() {
    let now = SystemTime::now();
    let soon = now + Duration::from_secs(900);
    let all = profiles();
    for (agent, from, known_of, to) in [
        // Codex's is left out.
        (Agent::Claude, None, &[][..], Some("work")),
        (Agent::Claude, Some("work"), &[], Some("home")),
        (Agent::Claude, Some("spare"), &[], Some("default")),
        (Agent::Codex, None, &[], Some("c-work")),
        (Agent::Codex, Some("c-work"), &[], Some("default")),
        // Its profile was removed while the chat was open: every account is tried.
        (Agent::Claude, Some("gone"), &[], Some("default")),
        (
            Agent::Claude,
            None,
            &[("work", "paused"), ("home", "signed out")],
            Some("spare"),
        ),
        (
            Agent::Claude,
            None,
            &[("work", "spent"), ("home", "signed in again")],
            Some("home"),
        ),
        (Agent::Claude, None, &[("work", "was spent")], Some("work")),
        // The chat's own is never the next, and no other is left.
        (
            Agent::Claude,
            None,
            &[("work", "paused"), ("home", "paused"), ("spare", "spent")],
            None,
        ),
        (Agent::Cursor, None, &[], None),
    ] {
        let mut usage = Usage::default();
        let mut known = Known::default();
        let key = |id: &str| Key::new(agent, Some(id));
        let paused = known_of.iter().filter(|(_, is)| *is == "paused");
        known.set_paused(paused.map(|(id, _)| key(id)));
        for (id, is) in known_of {
            match *is {
                "signed out" => known.set_signed_in(key(id), false),
                "signed in again" => {
                    known.set_signed_in(key(id), false);
                    known.set_signed_in(key(id), true);
                }
                "spent" => spend(&mut usage, agent, id, soon),
                "was spent" => spend(&mut usage, agent, id, now - Duration::from_secs(1)),
                _ => {}
            }
        }
        let next = next(agent, from, &all, &known, &usage, now);
        assert_eq!(
            next.as_ref().map(id),
            to,
            "{agent:?} from {from:?}, {known_of:?}"
        );
    }
    // A chat that would start on a spent account starts on the next, and hears when its own
    // frees up.
    let mut usage = Usage::default();
    spend(&mut usage, Agent::Claude, "work", soon);
    let known = Known::default();
    let instead = |from| instead_of_spent(Agent::Claude, Some(from), &all, &known, &usage, now);
    let (account, until) = instead("work").expect("another account");
    assert_eq!((id(&account), until), ("home", soon));
    assert_eq!(instead("home"), None);
}

/// A left account is spent until its reset, or five hours without one, and a chain of switches
/// never comes back to it.
#[test]
fn a_left_profile_is_spent_until_its_reset() {
    let now = SystemTime::now();
    let all = profiles();
    let usage = Usage::default();
    let reset = now + Duration::from_secs(1800);
    let mut known = Known::default();
    // The chain went default → work → home → spare.
    for (left, reset) in [
        (None, Some(reset)),
        (Some("work"), None),
        (Some("home"), None),
    ] {
        known.left(Key::new(Agent::Claude, left), reset, now);
    }
    let until = |id| known.spent_until(&Key::new(Agent::Claude, id), &usage, now);
    assert_eq!(until(None), Some(reset));
    assert_eq!(until(Some("work")), Some(now + UNKNOWN_RESET));
    let next = |now| next(Agent::Claude, Some("spare"), &all, &known, &usage, now);
    assert_eq!(next(now), None);
    let (first, at) =
        earliest_reset(Agent::Claude, Some("spare"), &all, &known, &usage, now).expect("one");
    assert_eq!((id(&first), at), ("default", reset));
    // Past the reset, the default is open again.
    assert_eq!(next(reset).as_ref().map(id), Some("default"));
    // Somebody signed in to it, maybe with an account that has room.
    known.signed_in_again(&Key::new(Agent::Claude, None));
    let left = known.spent_until(&Key::new(Agent::Claude, None), &usage, now);
    assert_eq!(left, None);
}

#[test]
fn a_session_id_is_a_file_name() {
    for bad in ["", ".", "..", "../x", "a/b", "a\\b", "c:x"] {
        carry_claude(bad, Path::new("/p"), None, None).expect_err(bad);
    }
}
