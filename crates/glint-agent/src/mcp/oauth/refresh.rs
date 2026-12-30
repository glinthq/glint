//! Keeping a sign-in fresh: a refresh 5 minutes before expiry, under a file lock shared by the app
//! and `--mcp-header` so one token is never refreshed twice; the background [`Refresher`];
//! revocation and forgetting.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};

use glint_platform::error::AnyError;

use super::discovery::{AuthServer, SignInError, send};
use super::flow::tokens_from;
use super::{
    Client, Status, Store, StoreError, Tokens, form, keep_tokens, read_client, read_tokens,
    token_item,
};

/// How long before expiry a token is refreshed.
pub const EARLY: u64 = 5 * 60;

/// The longest wait between two tries after network failures.
pub const BACKOFF_MAX: Duration = Duration::from_secs(30 * 60);

/// The longest the refresher sleeps without looking at the wall clock: a timer missed
/// while the computer slept fires within this after it wakes.
pub const LOOK: Duration = Duration::from_secs(60);

/// A token is never refreshed sooner than this after it was given: a server that gives
/// tokens for a few seconds (or `expires_in: 0`) is not asked again in a loop.
pub const SOONEST: u64 = 30;

/// When `tokens` fall due for a refresh (seconds since 1970): [`EARLY`] before expiry, or
/// halfway through a shorter life, never sooner than [`SOONEST`] after they were given.
/// `None`: no `expires_at`, used until a 401.
pub fn due_at(tokens: &Tokens) -> Option<u64> {
    let expires = tokens.expires_at?;
    let Some(obtained) = tokens.obtained_at else {
        return Some(expires.saturating_sub(EARLY));
    };
    let early = EARLY.min(expires.saturating_sub(obtained) / 2);
    Some(expires.saturating_sub(early).max(obtained + SOONEST))
}

/// Whether `tokens` are due for a refresh at `now` (seconds since 1970).
pub fn due(tokens: &Tokens, now: u64) -> bool {
    due_at(tokens).is_some_and(|at| now >= at)
}

/// Why a refresh did not give a token.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RefreshError {
    /// The server refused (`invalid_grant`, a revoked client) or there is no refresh
    /// token: the sign-in is forgotten and the server needs a sign-in.
    #[error("the server refused the refresh: {0}")]
    Refused(String),
    /// The server could not be reached: tried again later, nothing changes.
    #[error("the token could not be refreshed: {0}")]
    Network(#[source] AnyError),
}

/// Refreshes `tokens` of `canonical` now: the refresh token and `resource` to the token
/// endpoint. A new refresh token is kept when one is given (rotation). A refusal forgets
/// the tokens and keeps the client.
pub fn refresh(
    store: &dyn Store,
    canonical: &str,
    tokens: &Tokens,
) -> Result<Tokens, RefreshError> {
    let Some(refresh_token) = tokens.refresh_token.clone() else {
        forget(store, canonical);
        return Err(RefreshError::Refused("no refresh token".to_owned()));
    };
    let client = read_client(store, &tokens.issuer)
        .filter(|client| client.client_id == tokens.client_id)
        .unwrap_or(Client {
            client_id: tokens.client_id.clone(),
            client_secret: None,
            redirect_uri: None,
        });
    let mut pairs = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.as_str()),
        ("client_id", client.client_id.as_str()),
        ("resource", tokens.resource.as_str()),
    ];
    if let Some(secret) = &client.client_secret {
        pairs.push(("client_secret", secret.as_str()));
    }
    let answer = match send(
        "POST",
        &tokens.token_endpoint,
        &[("Accept", "application/json")],
        Some(("application/x-www-form-urlencoded", form(&pairs))),
    ) {
        Ok(answer) => answer,
        Err(SignInError::Network(why)) => return Err(RefreshError::Network(why)),
        Err(other) => return Err(RefreshError::Network(AnyError::new(other))),
    };
    if answer.status != 200 {
        // Only the server's own refusal of this grant or client ends the sign-in; any
        // other answer (a 5xx, a 429, a proxy's 403, an HTML page) is tried again later
        // and the person's only refresh token is kept.
        let error = answer.error();
        let refused = matches!(answer.status, 400 | 401)
            && matches!(
                error.as_deref(),
                Some("invalid_grant" | "invalid_client" | "unauthorized_client")
            );
        if refused {
            log::info!("MCP sign-in: {canonical} refused a refresh");
            forget(store, canonical);
            return Err(RefreshError::Refused(error.unwrap_or_default()));
        }
        return Err(RefreshError::Network(AnyError::new(format!(
            "the server answered {}",
            answer.status
        ))));
    }
    let auth = AuthServer {
        issuer: tokens.issuer.clone(),
        token_endpoint: tokens.token_endpoint.clone(),
        revocation_endpoint: tokens.revocation_endpoint.clone(),
        ..AuthServer::default()
    };
    match tokens_from(
        &answer,
        &auth,
        &client,
        &tokens.resource,
        &tokens.scope,
        Some(refresh_token),
    ) {
        Ok(fresh) => {
            keep_tokens(store, canonical, &fresh).map_err(RefreshError::Network)?;
            log::info!("MCP sign-in: refreshed {canonical}");
            Ok(fresh)
        }
        // A 200 with no token in it: the server is not answering as it should.
        Err(error) => Err(RefreshError::Network(AnyError::new(error))),
    }
}

/// Forgets the tokens of `canonical` (the client, if any, stays).
fn forget(store: &dyn Store, canonical: &str) {
    if let Err(why) = store.delete(&token_item(canonical)) {
        log::warn!("MCP sign-in: could not forget {canonical}: {why}");
    }
}

/// The lock file in Glint's data folder the app and every helper refresh under.
pub fn lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp-sign-in.lock")
}

/// Takes the lock (waiting for whoever holds it), reads the tokens again, and refreshes
/// them when still due at `now`, or always with `force`. `Ok(None)`: no sign-in.
pub fn refresh_locked(
    store: &dyn Store,
    canonical: &str,
    lock: &Path,
    now: u64,
    force: bool,
) -> Result<Option<Tokens>, RefreshError> {
    if let Some(parent) = lock.parent() {
        let _made = std::fs::create_dir_all(parent);
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .map_err(|error| RefreshError::Network(AnyError::new(error)))?;
    file.lock()
        .map_err(|error| RefreshError::Network(AnyError::new(error)))?;
    // Read again under the lock: another process may have refreshed already.
    let result = match read_tokens(store, canonical) {
        None => Ok(None),
        Some(tokens) if force || due(&tokens, now) => refresh(store, canonical, &tokens).map(Some),
        Some(tokens) => Ok(Some(tokens)),
    };
    drop(file);
    result
}

/// What `--mcp-header` prints for `canonical`: the `Authorization` header's value,
/// refreshed first when within [`EARLY`] of expiry. `None` when there is no sign-in or a
/// refresh was refused. A network failure gives the token there is.
pub fn header_now(store: &dyn Store, canonical: &str, lock: &Path, now: u64) -> Option<String> {
    let tokens = read_tokens(store, canonical)?;
    if !due(&tokens, now) {
        return Some(tokens.header());
    }
    match refresh_locked(store, canonical, lock, now, false) {
        Ok(fresh) => fresh.map(|tokens| tokens.header()),
        Err(RefreshError::Refused(_)) => None,
        Err(RefreshError::Network(_)) => Some(tokens.header()),
    }
}

/// Signs out of `canonical`: revokes the refresh token, then the access token, where the
/// server offers revocation (RFC 7009), and forgets the tokens either way.
pub fn sign_out(store: &dyn Store, canonical: &str, lock: &Path) -> Result<(), StoreError> {
    // Under the lock: a refresh running now cannot write the tokens back after them.
    let held = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .and_then(|file| file.lock().map(|()| file));
    if let Err(error) = &held {
        log::warn!("MCP sign-in: signing out without the lock: {error}");
    }
    if let Some(tokens) = read_tokens(store, canonical)
        && let Some(endpoint) = &tokens.revocation_endpoint
    {
        let client_id = tokens.client_id.as_str();
        let revoke = |token: &str, hint: &str| {
            let pairs = [
                ("token", token),
                ("token_type_hint", hint),
                ("client_id", client_id),
            ];
            // A server that cannot be reached keeps the token until it expires; the
            // keychain forgets it below all the same.
            if send(
                "POST",
                endpoint,
                &[],
                Some(("application/x-www-form-urlencoded", form(&pairs))),
            )
            .is_err()
            {
                log::warn!("MCP sign-in: could not revoke at {endpoint}");
            }
        };
        if let Some(refresh) = &tokens.refresh_token {
            revoke(refresh, "refresh_token");
        }
        revoke(&tokens.access_token, "access_token");
    }
    let deleted = store.delete(&token_item(canonical));
    drop(held);
    deleted?;
    log::info!("MCP sign-in: signed out of {canonical}");
    Ok(())
}

/// The waits after network failures: 1, 2, 4… minutes, at most 30.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// The wait after one more failure.
    pub fn fail(&mut self) -> Duration {
        let minutes = 1u64 << self.failures.min(5);
        self.failures = self.failures.saturating_add(1);
        Duration::from_secs(minutes * 60).min(BACKOFF_MAX)
    }
}

/// The refresher's memory between two looks: per server, its backoff and when it may be
/// tried again (seconds since 1970).
#[derive(Clone, Debug, Default)]
pub struct RefreshState {
    retry: BTreeMap<String, (Backoff, u64)>,
    /// Per server, a hash of the access token last seen: a token another process
    /// refreshed (the `--mcp-header` helper) is told like one refreshed here.
    seen: BTreeMap<String, u64>,
}

/// A hash of `tokens`' access token, so the token itself is not kept twice in memory.
fn token_hash(tokens: &Tokens) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    tokens.access_token.hash(&mut hasher);
    hasher.finish()
}

/// Looks at `servers`' tokens without refreshing: gives [`Status::SignedIn`] for each one
/// whose access token changed since the last look (another process refreshed it) and
/// [`Status::NeedsSignIn`] for each one whose tokens are gone. A server seen for the
/// first time is only remembered.
pub fn changed_elsewhere(
    state: &mut RefreshState,
    store: &dyn Store,
    servers: &[String],
) -> Vec<(String, Status)> {
    let mut changed = Vec::new();
    state.seen.retain(|server, _| servers.contains(server));
    for canonical in servers {
        match read_tokens(store, canonical) {
            Some(tokens) => {
                let hash = token_hash(&tokens);
                if let Some(before) = state.seen.insert(canonical.clone(), hash)
                    && before != hash
                {
                    changed.push((canonical.clone(), Status::SignedIn));
                }
            }
            None => {
                if state.seen.remove(canonical).is_some() {
                    changed.push((canonical.clone(), Status::NeedsSignIn));
                }
            }
        }
    }
    changed
}

/// One look at `servers` at `now`: refreshes each one that is due and not waiting after
/// a failure. Gives each server whose status changed: [`Status::SignedIn`] after a
/// refresh, [`Status::NeedsSignIn`] after a refusal. A network failure changes nothing
/// and waits [`Backoff`].
pub fn tick(
    state: &mut RefreshState,
    store: &dyn Store,
    lock: &Path,
    servers: &[String],
    now: u64,
) -> Vec<(String, Status)> {
    let mut changed = Vec::new();
    for canonical in servers {
        let Some(tokens) = read_tokens(store, canonical) else {
            continue;
        };
        if !due(&tokens, now) {
            continue;
        }
        if state
            .retry
            .get(canonical)
            .is_some_and(|(_, after)| now < *after)
        {
            continue;
        }
        match refresh_locked(store, canonical, lock, now, false) {
            Ok(Some(fresh)) => {
                state.retry.remove(canonical);
                state.seen.insert(canonical.clone(), token_hash(&fresh));
                changed.push((canonical.clone(), Status::SignedIn));
            }
            Ok(None) => {
                state.seen.remove(canonical);
                changed.push((canonical.clone(), Status::NeedsSignIn));
            }
            Err(RefreshError::Refused(_)) => {
                state.retry.remove(canonical);
                state.seen.remove(canonical);
                changed.push((canonical.clone(), Status::NeedsSignIn));
            }
            Err(RefreshError::Network(why)) => {
                let entry = state.retry.entry(canonical.clone()).or_default();
                let wait = entry.0.fail();
                entry.1 = now + wait.as_secs();
                log::info!(
                    "MCP sign-in: could not refresh {canonical} ({why}); again in {} min",
                    wait.as_secs() / 60
                );
            }
        }
    }
    changed
}

/// When the next look is due: the earliest `expires_at - EARLY` or retry of `servers`.
pub fn next_look(state: &RefreshState, store: &dyn Store, servers: &[String]) -> Option<u64> {
    servers
        .iter()
        .filter_map(|canonical| {
            let tokens = read_tokens(store, canonical)?;
            let due_at = due_at(&tokens)?;
            let retry = state.retry.get(canonical).map_or(0, |(_, after)| *after);
            Some(due_at.max(retry))
        })
        .min()
}

enum Message {
    Watch(Vec<String>),
    Enabled(bool),
    Look(Option<Sender<()>>),
}

/// The background refresher: one thread that looks at the servers it watches at the
/// earliest due time, at start, after a wake from sleep (the wall clock jumped ahead of
/// the monotonic one) and at least every [`LOOK`].
pub struct Refresher {
    tx: Sender<Message>,
}

/// What a status change is told to.
pub type OnChange = Box<dyn Fn(&str, Status) + Send>;

impl Refresher {
    /// Starts the thread. `enabled`: `glint.mcp.refreshSignIns`; off, it refreshes
    /// nothing (the helper still does).
    pub fn start(
        store: Arc<dyn Store>,
        lock: PathBuf,
        enabled: bool,
        on_change: OnChange,
    ) -> Refresher {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("mcp-refresher".to_owned())
            .spawn(move || run(rx, store.as_ref(), &lock, enabled, on_change));
        if let Err(error) = spawned {
            log::warn!("MCP sign-in: the refresher could not start: {error}");
        }
        Refresher { tx }
    }

    /// The servers (canonical addresses) to keep fresh.
    pub fn watch(&self, servers: Vec<String>) {
        let _sent = self.tx.send(Message::Watch(servers));
    }

    /// Turns background refreshing on or off.
    pub fn set_enabled(&self, enabled: bool) {
        let _sent = self.tx.send(Message::Enabled(enabled));
    }

    /// Looks now (the computer woke, a sign-in changed).
    pub fn look(&self) {
        let _sent = self.tx.send(Message::Look(None));
    }

    /// Looks now and returns once the look is done (or after `patience`).
    pub fn look_and_wait(&self, patience: Duration) -> bool {
        let (done_tx, done_rx) = mpsc::channel();
        if self.tx.send(Message::Look(Some(done_tx))).is_err() {
            return false;
        }
        done_rx.recv_timeout(patience).is_ok()
    }
}

fn run(
    rx: Receiver<Message>,
    store: &dyn Store,
    lock: &Path,
    mut enabled: bool,
    on_change: OnChange,
) {
    let mut servers: Vec<String> = Vec::new();
    let mut state = RefreshState::default();
    let mut mono = Instant::now();
    let mut wall = SystemTime::now();
    loop {
        let now = super::now();
        let wait = if enabled {
            next_look(&state, store, &servers)
                .map(|at| Duration::from_secs(at.saturating_sub(now)))
                .unwrap_or(LOOK)
                .min(LOOK)
        } else {
            LOOK
        };
        let mut done = None;
        match rx.recv_timeout(wait) {
            Ok(Message::Watch(list)) => servers = list,
            Ok(Message::Enabled(on)) => enabled = on,
            Ok(Message::Look(reply)) => done = reply,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // A wake from sleep: the wall clock moved further than the monotonic one.
        let slept = wall
            .elapsed()
            .unwrap_or_default()
            .saturating_sub(mono.elapsed())
            > Duration::from_secs(30);
        if slept {
            log::info!("MCP sign-in: the computer woke; looking at sign-ins");
        }
        mono = Instant::now();
        wall = SystemTime::now();
        // What another process did (a helper refreshed), whether or not this one
        // refreshes: the app hands the fresh header to the next ACP chat.
        for (server, status) in changed_elsewhere(&mut state, store, &servers) {
            on_change(&server, status);
        }
        if enabled {
            for (server, status) in tick(&mut state, store, lock, &servers, super::now()) {
                on_change(&server, status);
            }
        }
        if let Some(done) = done {
            let _told = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a sign-in's error was is found under the refresh's.
    #[test]
    fn a_refresh_keeps_the_error_under_it() {
        use std::error::Error as _;
        let io = AnyError::new(std::io::Error::from(std::io::ErrorKind::TimedOut));
        let error = RefreshError::Network(AnyError::new(SignInError::Keychain(io)));
        let mut under = error.source();
        let mut signed = false;
        let mut kind = None;
        while let Some(source) = under {
            signed |= source.is::<SignInError>();
            kind = kind.or(source.downcast_ref::<std::io::Error>().map(|e| e.kind()));
            under = source.source();
        }
        assert!(signed, "{error:?}");
        assert_eq!(kind, Some(std::io::ErrorKind::TimedOut));
    }
}
