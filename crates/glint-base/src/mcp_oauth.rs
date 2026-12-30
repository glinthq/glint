//! Glint's own sign-ins to remote MCP servers in the app: the system keychain as [`oauth::Store`],
//! the `--mcp-header` launch mode Claude Code and Codex run as their header helper, and the app's
//! side of Sign In, Cancel, Sign Out and the background refresher.
//!
//! The tokens are read once at the start into memory, for the hand-over of every chat
//! ([`sign_ins`]); a sign-in, a refresh and a sign-out change them there and in the
//! keychain. Which addresses Glint signed in to (never their tokens) is kept in
//! `mcp-sign-ins.json` in Glint's data folder, since a keychain cannot be listed.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use glint_agent::mcp::handover::SignIns;
use glint_agent::mcp::oauth::refresh::{self, Refresher};
use glint_agent::mcp::oauth::{self, Cancel, SignInOptions, Status, Store, StoreError};
use glint_agent_ui::agent::mcp as chat_mcp;
use gpui_kit::{App, AppContext as _, AsyncApp, Global};

// ----- the system keychain -----

/// The system keychain: Keychain on macOS, Credential Manager on Windows, the Secret
/// Service on Linux. Every call blocks; none is made on the UI thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemStore;

/// The label of `item` in the Secret Service, which its keyring programs show.
#[cfg(target_os = "linux")]
fn linux_label(item: &str) -> &'static str {
    if item.starts_with("glint-youtrack://") {
        "Glint YouTrack token"
    } else {
        "Glint MCP sign-in"
    }
}

#[cfg(target_os = "macos")]
impl Store for SystemStore {
    fn read(&self, item: &str) -> Result<Option<Vec<u8>>, StoreError> {
        gpui_apple::keychain::read_credentials(item)
            .map(|found| found.map(|(_, secret)| secret))
            .map_err(StoreError::new)
    }

    fn write(&self, item: &str, value: &[u8]) -> Result<(), StoreError> {
        gpui_apple::keychain::write_credentials(item, "glint", value).map_err(StoreError::new)
    }

    fn delete(&self, item: &str) -> Result<(), StoreError> {
        gpui_apple::keychain::delete_credentials(item).map_err(StoreError::new)
    }
}

#[cfg(target_os = "linux")]
impl Store for SystemStore {
    fn read(&self, item: &str) -> Result<Option<Vec<u8>>, StoreError> {
        block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(StoreError::new)?;
            keyring.unlock().await.map_err(StoreError::new)?;
            let items = keyring
                .search_items(&vec![("glint-item", item)])
                .await
                .map_err(StoreError::new)?;
            for found in items {
                if found
                    .label()
                    .await
                    .is_ok_and(|label| label == linux_label(item))
                {
                    found.unlock().await.map_err(StoreError::new)?;
                    let secret = found.secret().await.map_err(StoreError::new)?;
                    return Ok(Some(secret.to_vec()));
                }
            }
            Ok(None)
        })
    }

    fn write(&self, item: &str, value: &[u8]) -> Result<(), StoreError> {
        block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(StoreError::new)?;
            keyring.unlock().await.map_err(StoreError::new)?;
            keyring
                .create_item(linux_label(item), &vec![("glint-item", item)], value, true)
                .await
                .map_err(StoreError::new)
        })
    }

    fn delete(&self, item: &str) -> Result<(), StoreError> {
        block_on(async {
            let keyring = oo7::Keyring::new().await.map_err(StoreError::new)?;
            keyring.unlock().await.map_err(StoreError::new)?;
            keyring
                .delete(&vec![("glint-item", item)])
                .await
                .map_err(StoreError::new)
        })
    }
}

/// Runs `future` on the calling thread (a background one): the Secret Service's client
/// is async, and nothing here has an executor.
#[cfg(target_os = "linux")]
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// The most a Windows credential holds; a longer value is kept in parts.
#[cfg(windows)]
const WINDOWS_PART: usize = 2048;

#[cfg(windows)]
impl Store for SystemStore {
    fn read(&self, item: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let mut value = Vec::new();
        for part in 0.. {
            match windows_store::read(&windows_store::target(item, part))? {
                Some(bytes) => value.extend(bytes),
                None if part == 0 => return Ok(None),
                None => break,
            }
        }
        Ok(Some(value))
    }

    fn write(&self, item: &str, value: &[u8]) -> Result<(), StoreError> {
        self.delete(item)?;
        let parts: Vec<&[u8]> = if value.is_empty() {
            vec![value]
        } else {
            value.chunks(WINDOWS_PART).collect()
        };
        for (part, bytes) in parts.into_iter().enumerate() {
            windows_store::write(&windows_store::target(item, part), bytes)?;
        }
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<(), StoreError> {
        for part in 0.. {
            if !windows_store::delete(&windows_store::target(item, part))? {
                break;
            }
        }
        Ok(())
    }
}

/// Credential Manager's generic credentials, one part of a value each.
#[cfg(windows)]
mod windows_store {
    use glint_agent::mcp::oauth::StoreError;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use windows::core::{PCWSTR, PWSTR};

    /// The target of part `part` of `item`: the item itself, then `item#1`, `item#2`….
    pub fn target(item: &str, part: usize) -> String {
        if part == 0 {
            item.to_owned()
        } else {
            format!("{item}#{part}")
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn read(target: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let name = wide(target);
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` is a NUL-terminated wide string that outlives the call, and
        // `credential` is freed with CredFree below.
        let result = unsafe {
            CredReadW(
                PCWSTR::from_raw(name.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut credential,
            )
        };
        if let Err(error) = result {
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(None);
            }
            return Err(StoreError::new(error));
        }
        if credential.is_null() {
            return Ok(None);
        }
        // SAFETY: CredReadW succeeded, so `credential` points at a credential whose blob
        // holds `CredentialBlobSize` bytes; it is freed once copied.
        let bytes = unsafe {
            let found = &*credential;
            let bytes =
                std::slice::from_raw_parts(found.CredentialBlob, found.CredentialBlobSize as usize)
                    .to_vec();
            CredFree(credential.cast());
            bytes
        };
        Ok(Some(bytes))
    }

    pub fn write(target: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let mut name = wide(target);
        let mut user = wide("glint");
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR::from_raw(name.as_mut_ptr()),
            CredentialBlobSize: u32::try_from(bytes.len()).map_err(StoreError::new)?,
            CredentialBlob: bytes.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR::from_raw(user.as_mut_ptr()),
            ..CREDENTIALW::default()
        };
        // SAFETY: every pointer in `credential` points into a buffer that outlives the
        // call.
        unsafe { CredWriteW(&credential, 0) }.map_err(StoreError::new)
    }

    /// Deletes `target`; `false` when there was none.
    pub fn delete(target: &str) -> Result<bool, StoreError> {
        let name = wide(target);
        // SAFETY: `name` is a NUL-terminated wide string that outlives the call.
        match unsafe { CredDeleteW(PCWSTR::from_raw(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(true),
            Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
            Err(error) => Err(StoreError::new(error)),
        }
    }
}

// ----- `--mcp-header` -----

/// The launch argument of the header helper.
pub const HEADER_FLAG: &str = "--mcp-header";

/// Run as `<glint> --mcp-header <address>` (Claude Code's `headersHelper`, Codex's
/// `http_headers_helper`): prints `{"Authorization":"Bearer …"}` and gives exit code 0,
/// or prints nothing and gives 1 when there is no sign-in. Opens no window and reads no
/// settings. `None` when Glint was not run so.
pub fn header_main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(HEADER_FLAG) {
        return None;
    }
    let data_dir = glint_settings::paths::data_dir();
    let mut out = std::io::stdout().lock();
    Some(header_with(
        &args,
        &SystemStore,
        data_dir.as_deref(),
        oauth::now(),
        &mut out,
    ))
}

/// [`header_main`] with its parts given: `args` after the program, where the tokens are,
/// the data folder (for the lock), the time, and where to print.
pub fn header_with(
    args: &[String],
    store: &dyn Store,
    data_dir: Option<&Path>,
    now: u64,
    out: &mut dyn Write,
) -> i32 {
    let Some(canonical) = args.get(1).and_then(|url| oauth::canonical_url(url)) else {
        return 1;
    };
    let lock = refresh::lock_path(&data_dir.map_or_else(std::env::temp_dir, Path::to_path_buf));
    let Some(header) = refresh::header_now(store, &canonical, &lock, now) else {
        return 1;
    };
    let line = serde_json::json!({ "Authorization": header }).to_string();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        return 1;
    }
    0
}

// ----- the app's sign-ins -----

/// Where the app keeps its sign-ins (the system keychain; memory in tests), and what
/// runs.
struct OauthGlobal {
    store: Arc<dyn Store>,
    /// Where the list of signed-in addresses is kept (`None`: nowhere, in tests).
    list_file: Option<PathBuf>,
    /// The lock the app and every helper refresh under.
    lock: PathBuf,
    /// Canonical address → the `Authorization` value, for every sign-in held.
    headers: BTreeMap<String, String>,
    /// Canonical address → the Cancel of its running sign-in.
    running: BTreeMap<String, Cancel>,
    refresher: Option<Refresher>,
    /// The program the header helper runs (`None`: the header goes as a value).
    program: Option<String>,
}

impl Global for OauthGlobal {}

/// The app's sign-ins to change, once installed.
fn global_mut(cx: &mut App) -> Option<&mut OauthGlobal> {
    if cx.has_global::<OauthGlobal>() {
        Some(cx.global_mut::<OauthGlobal>())
    } else {
        None
    }
}

/// The list file's name in Glint's data folder.
const LIST_FILE: &str = "mcp-sign-ins.json";

/// Starts Glint's sign-ins: the system keychain, the list of addresses signed in to,
/// their tokens read off the UI thread, the background refresher, and what Sign In,
/// Cancel and Sign Out do.
pub fn init(cx: &mut App) {
    let data_dir = glint_settings::paths::data_dir();
    let program = std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    install(
        Arc::new(SystemStore),
        data_dir.as_ref().map(|dir| dir.join(LIST_FILE)),
        data_dir.unwrap_or_else(std::env::temp_dir),
        program,
        true,
        cx,
    );
}

/// [`init`] with its parts given (tests: a memory store, no list file).
pub fn install(
    store: Arc<dyn Store>,
    list_file: Option<PathBuf>,
    data_dir: PathBuf,
    program: Option<String>,
    refresher: bool,
    cx: &mut App,
) {
    let lock = refresh::lock_path(&data_dir);
    let refresher = refresher.then(|| start_refresher(store.clone(), lock.clone(), cx));
    cx.set_global(OauthGlobal {
        store: store.clone(),
        list_file: list_file.clone(),
        lock,
        headers: BTreeMap::new(),
        running: BTreeMap::new(),
        refresher,
        program,
    });
    chat_mcp::set_sign_in_actions(
        chat_mcp::SignInActions {
            sign_in: Box::new(sign_in),
            cancel: Box::new(cancel),
            sign_out: Box::new(sign_out),
        },
        cx,
    );
    // The tokens of the addresses signed in to, read off the UI thread.
    let known = list_file.as_deref().map(read_list).unwrap_or_default();
    if known.is_empty() {
        return;
    }
    let read = cx.background_spawn(async move {
        known
            .into_iter()
            .map(|address| {
                let tokens = oauth::read_tokens(store.as_ref(), &address);
                (
                    address,
                    tokens.map(|tokens| (tokens.header(), tokens.expires_at)),
                )
            })
            .collect::<Vec<(String, Option<(String, Option<u64>)>)>>()
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let read = read.await;
        cx.update(|cx| {
            for (address, header) in read {
                match header {
                    Some((header, expires)) => held(&address, header, expires, cx),
                    None => lost(&address, false, cx),
                }
            }
        });
    })
    .detach();
}

fn start_refresher(store: Arc<dyn Store>, lock: PathBuf, cx: &mut App) -> Refresher {
    let enabled = crate::config::settings(cx).glint.mcp_refresh_sign_ins;
    let (tx, rx) = mpsc::channel::<(String, Status)>();
    let refresher = Refresher::start(
        store,
        lock,
        enabled,
        Box::new(move |address, status| {
            let _told = tx.send((address.to_owned(), status));
        }),
    );
    // What the refresher found reaches the app at its pace; a look every few seconds
    // costs nothing.
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let changes: Vec<(String, Status)> = rx.try_iter().collect();
            let gone = cx.update(|cx| {
                for (address, status) in changes {
                    refreshed(&address, status, cx);
                }
                !cx.has_global::<OauthGlobal>()
            });
            if gone {
                break;
            }
        }
    })
    .detach();
    refresher
}

/// The setting changed: the refresher follows `glint.mcp.refreshSignIns`.
pub fn settings_changed(cx: &mut App) {
    let enabled = crate::config::settings(cx).glint.mcp_refresh_sign_ins;
    if let Some(global) = cx.try_global::<OauthGlobal>()
        && let Some(refresher) = &global.refresher
    {
        refresher.set_enabled(enabled);
    }
}

/// What every chat hands over (the app's [`McpConfig`](chat_mcp::McpConfig)).
pub fn sign_ins(cx: &App) -> SignIns {
    let Some(global) = cx.try_global::<OauthGlobal>() else {
        return SignIns::default();
    };
    SignIns {
        program: global.program.clone(),
        headers: global.headers.clone(),
        platform: glint_platform::Platform::native(),
    }
}

/// The addresses of a list file.
fn read_list(path: &Path) -> Vec<String> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| {
            value.get("signedIn").and_then(|list| {
                list.as_array().map(|list| {
                    list.iter()
                        .filter_map(|address| address.as_str().map(str::to_owned))
                        .collect()
                })
            })
        })
        .unwrap_or_default()
}

/// Writes the list of addresses signed in to (addresses only, never a token).
fn save_list(cx: &App) {
    let Some(global) = cx.try_global::<OauthGlobal>() else {
        return;
    };
    let Some(path) = global.list_file.clone() else {
        return;
    };
    let list: Vec<String> = global.headers.keys().cloned().collect();
    let text = serde_json::json!({ "signedIn": list }).to_string();
    cx.background_spawn(async move {
        if let Some(parent) = path.parent() {
            let _made = std::fs::create_dir_all(parent);
        }
        if let Err(error) = std::fs::write(&path, text) {
            log::warn!("MCP sign-in: the list of sign-ins was not saved: {error}");
        }
    })
    .detach();
}

/// Tells the chats and the window, and hands the servers over again.
fn changed(cx: &mut App) {
    if let Some(global) = cx.try_global::<OauthGlobal>()
        && let Some(refresher) = &global.refresher
    {
        refresher.watch(global.headers.keys().cloned().collect());
    }
    crate::followers::tell(|follow| follow.sign_ins, cx);
}

/// `address` is signed in with `header`, whose token expires at `expires_at` (seconds
/// since 1970): a sign-in finished, a refresh, or read at the start.
pub fn held(address: &str, header: String, expires_at: Option<u64>, cx: &mut App) {
    let hash = chat_mcp::header_hash(&header);
    let before = global_mut(cx).and_then(|global| {
        global.running.remove(address);
        global.headers.insert(address.to_owned(), header)
    });
    // An ACP chat still holding the header this one replaces says so once it runs out: the chats
    // are drawn again then.
    let replaced = before
        .filter(|before| chat_mcp::header_hash(before) != hash)
        .and_then(|before| {
            chat_mcp::sign_ins(cx)
                .expiries
                .get(&chat_mcp::header_hash(&before))
                .copied()
        });
    if let Some(expires) = replaced {
        let wait = expires.saturating_sub(oauth::now()) + 1;
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_secs(wait))
                .await;
            cx.update(|cx| chat_mcp::update_sign_ins(cx, |_| {}));
        })
        .detach();
    }
    chat_mcp::update_sign_ins(cx, |sign_ins| {
        if let Some(expires) = expires_at {
            sign_ins.expiries.insert(hash, expires);
        }
        sign_ins
            .statuses
            .insert(address.to_owned(), Status::SignedIn);
        sign_ins.errors.remove(address);
        sign_ins.lost.retain(|lost| lost != address);
    });
    save_list(cx);
    changed(cx);
}

/// `address` has no sign-in now; `again`: it had one that could not be kept fresh.
fn lost(address: &str, again: bool, cx: &mut App) {
    if let Some(global) = global_mut(cx) {
        global.headers.remove(address);
    }
    chat_mcp::update_sign_ins(cx, |sign_ins| {
        sign_ins
            .statuses
            .insert(address.to_owned(), Status::NeedsSignIn);
        if again && !sign_ins.lost.iter().any(|lost| lost == address) {
            sign_ins.lost.push(address.to_owned());
        }
    });
    save_list(cx);
    changed(cx);
}

/// What the refresher found for `address`.
fn refreshed(address: &str, status: Status, cx: &mut App) {
    match status {
        Status::SignedIn => {
            let Some(store) = cx.try_global::<OauthGlobal>().map(|g| g.store.clone()) else {
                return;
            };
            let address = address.to_owned();
            let read = cx.background_spawn({
                let address = address.clone();
                async move { oauth::read_tokens(store.as_ref(), &address) }
            });
            cx.spawn(async move |cx: &mut AsyncApp| {
                let tokens = read.await;
                cx.update(|cx| match tokens {
                    Some(tokens) => held(&address, tokens.header(), tokens.expires_at, cx),
                    None => lost(&address, true, cx),
                });
            })
            .detach();
        }
        Status::NeedsSignIn => lost(address, true, cx),
        Status::SigningIn => {}
    }
}

/// Sign In: Glint's own sign-in to the server `name` at `url`, on a thread of its own;
/// the browser opens on the page, and the card waits with Cancel.
pub fn sign_in(name: &str, url: &str, cx: &mut App) {
    let Some(address) = oauth::canonical_url(url) else {
        return;
    };
    let Some(global) = global_mut(cx) else {
        return;
    };
    if global.running.contains_key(&address) {
        return;
    }
    let cancel = Cancel::default();
    global.running.insert(address.clone(), cancel.clone());
    let store = global.store.clone();
    chat_mcp::update_sign_ins(cx, |sign_ins| {
        sign_ins.statuses.insert(address.clone(), Status::SigningIn);
        sign_ins.errors.remove(&address);
    });
    let (pages_tx, pages_rx) = mpsc::channel::<String>();
    let (done_tx, done_rx) = mpsc::channel();
    // No store entry carries pre-registered credentials yet: CIMD, then DCR.
    let options = SignInOptions::new(url);
    let spawned = std::thread::Builder::new()
        .name("mcp-sign-in".to_owned())
        .spawn(move || {
            let open = |page: &str| pages_tx.send(page.to_owned()).map_err(StoreError::new);
            let result = oauth::sign_in(&options, store.as_ref(), &open, &cancel);
            let _told = done_tx.send(result.map(|tokens| (tokens.header(), tokens.expires_at)));
        });
    if spawned.is_err() {
        failed(
            &address,
            "Glint could not start the sign-in.".to_owned(),
            cx,
        );
        return;
    }
    let name = name.to_owned();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let pages: Vec<String> = pages_rx.try_iter().collect();
            let done = done_rx.try_recv();
            let finished = cx.update(|cx| {
                for page in pages {
                    // Only a web page: the address comes from the server's metadata.
                    if chat_mcp::is_web_page(&page) {
                        cx.open_url(&page);
                    }
                }
                match done {
                    Ok(Ok((header, expires))) => {
                        held(&address, header, expires, cx);
                        true
                    }
                    Ok(Err(error)) => {
                        let why = error.why(&name);
                        if let Some(global) = global_mut(cx) {
                            global.running.remove(&address);
                        }
                        let cancelled = error == oauth::discovery::SignInError::Cancelled;
                        if cancelled {
                            chat_mcp::update_sign_ins(cx, |sign_ins| {
                                sign_ins
                                    .statuses
                                    .insert(address.clone(), Status::NeedsSignIn);
                            });
                        } else {
                            failed(&address, why, cx);
                        }
                        true
                    }
                    Err(mpsc::TryRecvError::Empty) => false,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        failed(&address, "the sign-in stopped.".to_owned(), cx);
                        true
                    }
                }
            });
            if finished {
                break;
            }
        }
    })
    .detach();
}

/// A sign-in to `address` failed: `why` goes on the card.
fn failed(address: &str, why: String, cx: &mut App) {
    if let Some(global) = global_mut(cx) {
        global.running.remove(address);
    }
    log::info!("MCP sign-in: could not sign in to {address}: {why}");
    chat_mcp::update_sign_ins(cx, |sign_ins| {
        sign_ins
            .statuses
            .insert(address.to_owned(), Status::NeedsSignIn);
        sign_ins.errors.insert(address.to_owned(), why);
    });
}

/// Cancel: stops the sign-in running for `address`.
pub fn cancel(address: &str, cx: &mut App) {
    if let Some(global) = cx.try_global::<OauthGlobal>()
        && let Some(cancel) = global.running.get(address)
    {
        cancel.cancel();
    }
}

/// Sign Out: revokes where the server offers it and forgets the tokens, off the UI
/// thread; the server reads **Needs sign-in** at once.
pub fn sign_out(address: &str, cx: &mut App) {
    let Some((store, lock)) = cx
        .try_global::<OauthGlobal>()
        .map(|g| (g.store.clone(), g.lock.clone()))
    else {
        return;
    };
    let address = address.to_owned();
    lost(&address, false, cx);
    cx.background_spawn(async move {
        if let Err(why) = oauth::sign_out(store.as_ref(), &address, &lock) {
            log::warn!("MCP sign-in: could not forget {address}: {why}");
        }
    })
    .detach();
}

/// Whether a sign-in to `address` is held (tests).
pub fn holds(address: &str, cx: &App) -> bool {
    cx.try_global::<OauthGlobal>()
        .is_some_and(|global| global.headers.contains_key(address))
}

/// The lock the app refreshes under (tests).
pub fn lock_path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<OauthGlobal>()
        .map(|global| global.lock.clone())
}
