//! The system's Open dialog, made ready before it is asked for.
//!
//! On macOS, creating an `NSOpenPanel` is what makes Open… feel slow: on a current
//! Mac it takes 300–450 ms the first time and 130–180 ms after that, while showing a
//! panel that already exists takes 20–70 ms. So the app makes one panel a moment
//! after launch, when nobody waits for it, and shows that same panel every time.
//! The panel keeps its folder and size between uses, as macOS's own apps do.
//!
//! Elsewhere, and in tests and screenshots (which never call [`keep_ready`]),
//! [`prompt_for_paths`] is GPUI's own `prompt_for_paths`.

use std::path::PathBuf;
use std::time::Duration;

use futures_channel::oneshot;
use gpui_kit::{App, PathPromptOptions};

/// How long after launch the panel is made: after the first window has drawn and
/// the work that starts with the app has had its turn on the main thread.
const READY_AFTER: Duration = Duration::from_secs(2);

/// Makes the Open panel a moment after launch and keeps it for every Open….
/// Called once by the real app; nothing changes until it is.
pub fn keep_ready(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        appkit::enable();
        let timer = cx.background_executor().timer(READY_AFTER);
        cx.spawn(async move |_| {
            timer.await;
            appkit::prepare();
        })
        .detach();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (cx, READY_AFTER);
    }
}

/// Asks for paths with the system's Open dialog: the panel kept ready when there
/// is one, GPUI's dialog otherwise. Answers as `App::prompt_for_paths` does.
pub fn prompt_for_paths(
    options: PathPromptOptions,
    cx: &App,
) -> oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
    #[cfg(target_os = "macos")]
    let options = match appkit::prompt(options) {
        Ok(answer) => return answer,
        Err(options) => options,
    };
    cx.prompt_for_paths(options)
}

#[cfg(target_os = "macos")]
mod appkit {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    use block2::RcBlock;
    use futures_channel::oneshot;
    use gpui_kit::PathPromptOptions;
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, class, msg_send};
    use objc2_app_kit::{NSModalResponse, NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::NSString;

    thread_local! {
        /// Whether the app keeps a panel (the real app does; tests do not).
        static ENABLED: Cell<bool> = const { Cell::new(false) };
        /// The kept panel, made by `prepare` or by the first Open….
        static PANEL: RefCell<Option<Retained<NSOpenPanel>>> = const { RefCell::new(None) };
        /// Whether the kept panel is on screen now. A second Open… meanwhile gets
        /// a panel of its own from GPUI.
        static SHOWING: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn enable() {
        ENABLED.with(|enabled| enabled.set(true));
    }

    /// Makes the kept panel unless there is one.
    pub(super) fn prepare() {
        if MainThreadMarker::new().is_none() {
            return;
        }
        PANEL.with(|panel| {
            if panel.borrow().is_none() {
                *panel.borrow_mut() = make();
            }
        });
    }

    fn make() -> Option<Retained<NSOpenPanel>> {
        // AppKit can return nil although the binding says it never does, so the
        // call is made by hand, as GPUI does.
        let panel: Option<Retained<NSOpenPanel>> =
            // SAFETY: `+[NSOpenPanel openPanel]` takes no arguments and returns an autoreleased
            // panel or nil, which `Option<Retained<_>>` retains or keeps as `None`. The panel
            // is made on the main thread, as AppKit requires (`make` is only called there).
            unsafe { msg_send![class!(NSOpenPanel), openPanel] };
        let panel = panel?;
        panel.setCanCreateDirectories(true);
        panel.setResolvesAliases(false);
        Some(panel)
    }

    /// Shows the kept panel for `options`, or gives the options back when there is
    /// no kept panel to show (not enabled, already on screen, not the main thread).
    pub(super) fn prompt(
        options: PathPromptOptions,
    ) -> Result<oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>>, PathPromptOptions> {
        if !ENABLED.with(Cell::get) || SHOWING.with(Cell::get) || MainThreadMarker::new().is_none()
        {
            return Err(options);
        }
        prepare();
        let Some(panel) = PANEL.with(|panel| panel.borrow().clone()) else {
            return Err(options);
        };
        panel.setCanChooseDirectories(options.directories);
        panel.setCanChooseFiles(options.files);
        panel.setAllowsMultipleSelection(options.multiple);
        // Without a prompt of its own the button says what AppKit says: "Open".
        let prompt = options
            .prompt
            .as_ref()
            .map(|p| NSString::from_str(p.as_ref()));
        panel.setPrompt(prompt.as_deref());

        let (done_tx, done_rx) = oneshot::channel();
        let done_tx = Cell::new(Some(done_tx));
        let handler = RcBlock::new({
            let panel = panel.clone();
            move |response: NSModalResponse| {
                SHOWING.with(|showing| showing.set(false));
                let Some(done_tx) = done_tx.take() else {
                    return;
                };
                let paths = (response == NSModalResponseOK).then(|| {
                    panel
                        .URLs()
                        .iter()
                        .filter(|url| url.isFileURL())
                        .filter_map(|url| url.to_file_path())
                        .collect::<Vec<_>>()
                });
                done_tx.send(Ok(paths)).ok();
            }
        });
        SHOWING.with(|showing| showing.set(true));
        panel.beginWithCompletionHandler(&handler);
        Ok(done_rx)
    }
}
