//! Asks every signed-in account how much of its limits is left.

use std::time::{Duration, SystemTime};

use crate::agent::Agent;
use crate::usage::{Error, Source, Window, ask_anthropic, claude_token_of, codex_windows};

/// How long Codex's server may take to answer between turns before it is ended.
pub const CODEX_PATIENCE: Duration = Duration::from_secs(10);

/// What one round of asking covers: every Claude Code and Codex account of this computer.
#[derive(Clone, Debug)]
pub struct Round {
    /// Anthropic's usage address (a local one in tests).
    pub anthropic_url: String,
    /// Whether Claude Code keeps its sign-ins in the macOS Keychain.
    pub keychain: bool,
    /// The Codex program as `glint.agent.codexPath` names it (`""`: the usual places);
    /// `None`: Codex is not asked.
    pub codex: Option<String>,
    /// Claude Code's added profiles; its default profile is always asked too.
    pub claude_profiles: Vec<crate::Profile>,
    /// Codex's added profiles; its default profile is always asked too, unless `codex`
    /// is `None`.
    pub codex_profiles: Vec<crate::Profile>,
    /// How long Codex's server may take ([`CODEX_PATIENCE`]).
    pub codex_patience: Duration,
}

/// One account's answer in a round.
#[derive(Debug)]
pub struct Answer {
    pub agent: Agent,
    /// The profile's id (`None`: the agent's default profile).
    pub profile: Option<String>,
    /// Its windows, or why there are none (for the log).
    pub windows: Result<Vec<Window>, Error>,
}

/// Asks every account of `round`: Claude Code's with each profile's own sign-in token,
/// Codex's through a short run of its server with each profile's `CODEX_HOME`. One
/// account's failure leaves the others' answers as they are. Each account is asked on a
/// thread of its own, so a slow one holds up only itself. Blocking.
pub fn ask_round(round: &Round) -> Vec<Answer> {
    let claude = std::iter::once(None)
        .chain(round.claude_profiles.iter().map(Some))
        .map(|profile| (Agent::Claude, profile.cloned()));
    let codex = round
        .codex
        .is_some()
        .then(|| {
            std::iter::once(None)
                .chain(round.codex_profiles.iter().map(Some))
                .map(|profile| (Agent::Codex, profile.cloned()))
        })
        .into_iter()
        .flatten();
    let asks: Vec<_> = claude
        .chain(codex)
        .map(|(agent, profile)| {
            let round = round.clone();
            let id = profile.as_ref().map(|profile| profile.id.clone());
            let asked = std::thread::spawn(move || match agent {
                Agent::Codex => read_codex(
                    round.codex.as_deref().unwrap_or_default(),
                    profile.as_ref(),
                    round.codex_patience,
                ),
                _ => claude_token_of(round.keychain, profile.as_ref())
                    .ok_or(Error::NotSignedIn)
                    .and_then(|token| ask_anthropic(&round.anthropic_url, &token)),
            });
            (agent, id, asked)
        })
        .collect();
    asks.into_iter()
        .map(|(agent, profile, asked)| Answer {
            agent,
            profile,
            windows: asked.join().unwrap_or(Err(Error::Stopped)),
        })
        .collect()
}

/// Codex's windows for `profile` (`None`: its default account), from its own server
/// (`account/rateLimits/read`), within `patience`. An account with no plan windows (an
/// API key, no sign-in) is an error, so it gets no item.
pub fn read_codex(
    program: &str,
    profile: Option<&crate::Profile>,
    patience: Duration,
) -> Result<Vec<Window>, Error> {
    let answer =
        crate::codex::history::rate_limits(program, profile, patience).map_err(Error::Codex)?;
    let windows: Vec<Window> = codex_windows(&answer, SystemTime::now())
        .into_iter()
        .map(|window| Window {
            source: Source::Codex,
            ..window
        })
        .collect();
    if windows.is_empty() {
        return Err(Error::NoPlan);
    }
    Ok(windows)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::test_chat::Folder;
    use crate::test_server::{Reply, Server};
    use crate::usage::WindowKind;
    use serde_json::json;

    /// A profile whose folder holds Claude Code's credentials with `token` (`None`: a
    /// profile no one signed in to).
    fn claude_profile(dir: &Path, id: &str, token: Option<&str>) -> crate::Profile {
        let folder = dir.join(id);
        std::fs::create_dir_all(&folder).unwrap();
        if let Some(token) = token {
            std::fs::write(
                folder.join(".credentials.json"),
                json!({"claudeAiOauth": {"accessToken": token}}).to_string(),
            )
            .unwrap();
        }
        crate::Profile {
            id: id.into(),
            name: id.into(),
            agent: Agent::Claude,
            folder,
            model: None,
        }
    }

    fn round(url: String, claude: Vec<crate::Profile>) -> Round {
        Round {
            anthropic_url: url,
            keychain: false,
            codex: None,
            claude_profiles: claude,
            codex_profiles: Vec::new(),
            codex_patience: CODEX_PATIENCE,
        }
    }

    fn usage_body(five_hour: f64) -> String {
        json!({
            "five_hour": {"utilization": five_hour, "resets_at": "2030-01-01T18:40:00Z"},
            "seven_day": {"utilization": 10.0, "resets_at": "2030-01-05T09:00:00Z"}
        })
        .to_string()
    }

    /// Each account is asked with its own sign-in, the default one too; one nobody signed in to has
    /// no numbers, and the others have theirs.
    #[test]
    fn a_round_asks_each_account_with_its_own_token() {
        let dir = Folder::new("usage-round");
        let server = Server::start(|_| Reply::ok(usage_body(38.0)));
        let profiles = vec![
            claude_profile(&dir, "work", Some("token-work")),
            claude_profile(&dir, "out", None),
            claude_profile(&dir, "home", Some("token-home")),
        ];
        let answers = ask_round(&round(server.url("/api/oauth/usage"), profiles));
        let said = answers.iter().map(|answer| {
            let windows = answer.windows.as_ref().ok();
            let five = windows.and_then(|all| all.iter().find(|w| w.kind == WindowKind::FiveHour));
            let used = five.and_then(|window| window.used);
            (answer.agent, answer.profile.as_deref(), used)
        });
        let said: Vec<_> = said.collect();
        // What the default account answers depends on this computer.
        assert_eq!((said[0].0, said[0].1), (Agent::Claude, None));
        assert_eq!(
            said[1..],
            [
                (Agent::Claude, Some("work"), Some(0.38)),
                (Agent::Claude, Some("out"), None),
                (Agent::Claude, Some("home"), Some(0.38)),
            ]
        );
        let mut tokens = server.authorizations();
        tokens.retain(|header| header.contains("token-"));
        tokens.sort();
        assert_eq!(tokens, ["Bearer token-home", "Bearer token-work"]);
    }

    /// A stand-in `codex app-server` that answers the handshake and
    /// `account/rateLimits/read`, and writes the `CODEX_HOME` it was started with.
    #[cfg(unix)]
    fn fake_codex(dir: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let limits = r#"{"rateLimits":{"primary":{"usedPercent":12,"windowDurationMins":300,"resetsAt":1900000000},"secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1900500000}}}"#;
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$CODEX_HOME\" >> '{home}'\nwhile IFS= read -r line; do\n  id=$(printf '%s' \"$line\" | sed -n 's/^{{\"id\":\\([0-9][0-9]*\\),.*/\\1/p')\n  [ -z \"$id\" ] && continue\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n    *'\"method\":\"account/rateLimits/read\"'*) printf '{{\"id\":%s,\"result\":{limits}}}\\n' \"$id\" ;;\n  esac\ndone\n",
            home = dir.join("homes").display(),
        );
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("fake-codex");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A Codex profile's numbers come from its own server, started with its `CODEX_HOME`.
    #[cfg(unix)]
    #[test]
    fn codex_profile_is_read() {
        let dir = glint_platform::temp::run_dir("glint-usage-codex");
        let program = fake_codex(&dir);
        let profile = crate::Profile {
            id: "team".into(),
            name: "Team".into(),
            agent: Agent::Codex,
            folder: dir.join("team-home"),
            model: None,
        };
        let windows = read_codex(
            &program.display().to_string(),
            Some(&profile),
            CODEX_PATIENCE,
        )
        .unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].kind, WindowKind::FiveHour);
        assert_eq!(windows[0].used, Some(0.12));
        assert_eq!(windows[1].kind, WindowKind::Weekly);
        assert!(windows.iter().all(|w| w.source == Source::Codex));
        let homes = std::fs::read_to_string(dir.join("homes")).unwrap();
        assert_eq!(homes.trim(), dir.join("team-home").display().to_string());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A server that never answers is ended once its time is up.
    #[cfg(unix)]
    #[test]
    fn a_silent_codex_is_ended() {
        let dir = Folder::new("usage-codex-silent");
        // It reads what it is asked. Were it not ended, it would stay after the last line.
        let silent = "while read -r line; do :; done\nsleep 300\n";
        let silent = crate::test_chat::program(&dir, silent);
        let silent = silent.display().to_string();
        let started = std::time::Instant::now();
        read_codex(&silent, None, Duration::from_millis(300)).unwrap_err();
        // Its own time, not the one every other caller gives.
        assert!(
            started.elapsed() < CODEX_PATIENCE,
            "{:?}",
            started.elapsed()
        );
        crate::test_chat::wait_until_none_runs(&silent);
    }
}
