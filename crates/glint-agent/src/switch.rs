//! Going on with another profile when a usage limit runs out.
//!
//! A person with several accounts of one agent runs out of one while another has room. This module
//! decides which account comes next ([`next`]) and carries a chat's session over to that account's
//! folder ([`carry_claude`]), so the agent goes on with the whole conversation. Nothing here draws
//! or asks: the chat calls it when a turn ends on a limit, and the Agent Profiles page writes what
//! [`Known`] keeps of pauses.
//!
//! An account is an agent and one of its profiles: `None` is the agent's default profile,
//! the account its CLI uses with no folder of Glint's.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::Profile;
use crate::agent::Agent;
use crate::usage::Usage;

/// How long an account a switch left counts as spent when the refusal named no reset: a
/// plan's shortest window is five hours.
pub const UNKNOWN_RESET: Duration = Duration::from_secs(5 * 60 * 60);

/// An account of an agent: the agent and its profile (`None`: the default profile).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub agent: Agent,
    pub profile: Option<Profile>,
}

impl Account {
    /// The agent's default profile.
    pub fn default_of(agent: Agent) -> Self {
        Self {
            agent,
            profile: None,
        }
    }

    /// The profile's id (`None`: the default profile).
    pub fn id(&self) -> Option<&str> {
        self.profile.as_ref().map(|profile| profile.id.as_str())
    }

    /// What it is kept by in [`Known`].
    pub fn key(&self) -> Key {
        Key::new(self.agent, self.id())
    }

    /// The name a line in the thread gives it: the profile's name ("Claude · work"), or
    /// the agent's product for its default profile ("Claude Code").
    pub fn name(&self) -> String {
        self.profile.as_ref().map_or_else(
            || self.agent.product().to_string(),
            |profile| profile.name.clone(),
        )
    }
}

/// An account as [`Known`] keeps it: the agent and the profile's id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub agent: Agent,
    pub profile: Option<String>,
}

impl Key {
    pub fn new(agent: Agent, profile: Option<&str>) -> Self {
        Self {
            agent,
            profile: profile.map(str::to_string),
        }
    }
}

/// What Glint knows of each account besides its numbers: whether the person paused it,
/// whether it was last seen signed out, and until when a switch that left it counts it as
/// spent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    paused: HashSet<Key>,
    signed_out: HashSet<Key>,
    left: Vec<(Key, SystemTime)>,
}

impl Known {
    /// The accounts the person paused (`glint.agent.profiles[].paused`), all at once: the
    /// settings hold the whole list.
    pub fn set_paused(&mut self, paused: impl IntoIterator<Item = Key>) {
        self.paused = paused.into_iter().collect();
    }

    /// The same with the pauses of `other`.
    pub fn paused_as(mut self, other: &Known) -> Self {
        self.paused.clone_from(&other.paused);
        self
    }

    /// Whether the person paused `key`.
    pub fn paused(&self, key: &Key) -> bool {
        self.paused.contains(key)
    }

    /// What the Agent Profiles page or a chat last saw of `key`'s sign-in. One never
    /// checked counts as signed in.
    pub fn set_signed_in(&mut self, key: Key, signed_in: bool) {
        if signed_in {
            self.signed_out.remove(&key);
        } else {
            self.signed_out.insert(key);
        }
    }

    /// Somebody signed in to `key`, maybe with another account: why a switch left it is over.
    pub fn signed_in_again(&mut self, key: &Key) {
        self.signed_out.remove(key);
        self.left.retain(|(kept, _)| kept != key);
    }

    /// Whether `key` was last seen signed out.
    pub fn signed_out(&self, key: &Key) -> bool {
        self.signed_out.contains(key)
    }

    /// A switch left `key`: it counts as spent until `reset`, the reset its refusal named,
    /// or for [`UNKNOWN_RESET`] from `now` without one, whatever its meter says.
    pub fn left(&mut self, key: Key, reset: Option<SystemTime>, now: SystemTime) {
        let until = reset.filter(|at| *at > now).unwrap_or(now + UNKNOWN_RESET);
        self.left.retain(|(kept, at)| *kept != key && *at > now);
        self.left.push((key, until));
    }

    /// Until when `key` is spent, if it is now: a switch left it and that time is still
    /// ahead, or its numbers have a window over the limit whose reset is still ahead. A
    /// refusal that named no reset counts for [`UNKNOWN_RESET`] from when it was seen.
    pub fn spent_until(&self, key: &Key, usage: &Usage, now: SystemTime) -> Option<SystemTime> {
        let marked = self
            .left
            .iter()
            .filter(|(kept, at)| kept == key && *at > now)
            .map(|(_, at)| *at);
        let measured = usage
            .of_profile(key.agent, key.profile.as_deref())
            .into_iter()
            .flat_map(|limits| limits.windows(now))
            .filter(|window| window.over())
            .map(|window| window.resets_at.unwrap_or(window.seen_at + UNKNOWN_RESET))
            .filter(|at| *at > now);
        marked.chain(measured).max()
    }

    /// Whether a switch may pick `key` now: not paused, not signed out, not spent.
    pub fn open(&self, key: &Key, usage: &Usage, now: SystemTime) -> bool {
        !self.paused(key) && !self.signed_out(key) && self.spent_until(key, usage, now).is_none()
    }
}

/// `agent`'s accounts in their order: the default profile first, then its profiles of
/// `profiles` as the settings list them.
pub fn order(agent: Agent, profiles: &[Profile]) -> Vec<Account> {
    std::iter::once(Account::default_of(agent))
        .chain(
            profiles
                .iter()
                .filter(|profile| profile.agent == agent)
                .map(|profile| Account {
                    agent,
                    profile: Some(profile.clone()),
                }),
        )
        .collect()
}

/// Whether `agent` has more than one account here: with its default profile alone there is
/// nothing to switch to, whatever the setting says.
pub fn has_others(agent: Agent, profiles: &[Profile]) -> bool {
    crate::profile::has_profiles(agent) && profiles.iter().any(|profile| profile.agent == agent)
}

/// The account a chat of `agent` on the profile `from` (`None`: the default) goes on with:
/// starting after it and going round, the first that is not paused, not signed out and not
/// spent. `None` when none is left, or the agent has no profiles.
pub fn next(
    agent: Agent,
    from: Option<&str>,
    profiles: &[Profile],
    known: &Known,
    usage: &Usage,
    now: SystemTime,
) -> Option<Account> {
    if !has_others(agent, profiles) {
        return None;
    }
    let accounts = order(agent, profiles);
    let count = accounts.len();
    // A profile no longer in the list (removed while its chat was open) stands before the
    // first, so every account is tried.
    let at = accounts
        .iter()
        .position(|account| account.id() == from)
        .unwrap_or(count - 1);
    (1..=count)
        .map(|step| &accounts[(at + step) % count])
        .filter(|account| account.id() != from)
        .find(|account| known.open(&account.key(), usage, now))
        .cloned()
}

/// The account a new chat on `from` starts with when `from` is spent: the next one, with when
/// `from` frees up. `None`: `from` is not spent, or no other account is left, and the chat starts
/// on its own.
pub fn instead_of_spent(
    agent: Agent,
    from: Option<&str>,
    profiles: &[Profile],
    known: &Known,
    usage: &Usage,
    now: SystemTime,
) -> Option<(Account, SystemTime)> {
    let until = known.spent_until(&Key::new(agent, from), usage, now)?;
    let next = next(agent, from, profiles, known, usage, now)?;
    Some((next, until))
}

/// When every account is spent: the one that frees up first and when, among those not
/// paused and not signed out (the chat's own, `from`, when only it is left). What a limit's
/// Retry waits for.
pub fn earliest_reset(
    agent: Agent,
    from: Option<&str>,
    profiles: &[Profile],
    known: &Known,
    usage: &Usage,
    now: SystemTime,
) -> Option<(Account, SystemTime)> {
    order(agent, profiles)
        .into_iter()
        .filter(|account| {
            let key = account.key();
            account.id() == from || (!known.paused(&key) && !known.signed_out(&key))
        })
        .filter_map(|account| {
            let until = known.spent_until(&account.key(), usage, now)?;
            Some((account, until))
        })
        .min_by_key(|(_, until)| *until)
}

/// Where Claude Code keeps the transcript of `session` for the project at `cwd` in the
/// account `profile`'s folder (`None`: the default profile's).
pub fn claude_transcript(profile: Option<&Profile>, cwd: &Path, session: &str) -> Option<PathBuf> {
    crate::history::project_dir_of(profile, cwd).map(|dir| dir.join(format!("{session}.jsonl")))
}

/// Copies the Claude Code transcript of `session` for the project at `cwd` from `from`'s
/// folder into the same place under `to`'s, so `--resume <session>` finds it there. The
/// old one stays; a file already there is replaced only when it is shorter (an earlier copy
/// of the same session). Blocking: call it off the UI thread.
///
/// Returns where the transcript is now under `to`.
pub fn carry_claude(
    session: &str,
    cwd: &Path,
    from: Option<&Profile>,
    to: Option<&Profile>,
) -> io::Result<PathBuf> {
    // A session id is a file name; anything else would reach out of the projects folder.
    if session.is_empty() || session == "." || session == ".." || session.contains(['/', '\\', ':'])
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("`{session}` is no session id"),
        ));
    }
    let source = claude_transcript(from, cwd, session)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no folder for the old account"))?;
    let target = claude_transcript(to, cwd, session)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no folder for the new account"))?;
    if source == target {
        return Ok(target);
    }
    let length = std::fs::metadata(&source)?.len();
    if std::fs::metadata(&target).is_ok_and(|there| there.len() >= length) {
        return Ok(target);
    }
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no project folder"))?;
    std::fs::create_dir_all(dir)?;
    // Copied beside it, then renamed: a CLI never reads half a transcript.
    let staged = dir.join(format!(".{session}.jsonl.glint-copy"));
    std::fs::copy(&source, &staged)?;
    std::fs::rename(&staged, &target).inspect_err(|_| {
        std::fs::remove_file(&staged).ok();
    })?;
    Ok(target)
}
