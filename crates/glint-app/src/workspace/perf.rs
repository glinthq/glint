//! **Help: Record Performance** (`glint.perf.record`): the performance log records for a minute,
//! then says where it is (`crate::perf_log`).

use glint_l10n::tr;
use gpui_kit::{Context, WeakEntity};

use super::Workspace;
use crate::perf_log::{self, Trigger};
use glint_base::actions::RecordPerformance;
use glint_base::notifications::Notification;

/// The command's listener on the workspace's root.
pub(super) fn perf_listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(cx.listener(|this, _: &RecordPerformance, _, cx| this.record_performance(cx)))
}

impl Workspace {
    /// Records the performance log for [`perf_log::RECORD_FOR`], then shows where it is.
    /// A recording already on goes on: the notification says where it writes.
    pub fn record_performance(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let Some(data) = glint_base::persistence::data_dir() else {
            self.notify(
                Notification::error(tr!(locale, "Cannot record performance").to_string())
                    .message(tr!(locale, "Glint runs without a data folder.").to_string()),
                cx,
            );
            return;
        };
        let running = match perf_log::start(&perf_log::folder(&data), Trigger::Command) {
            Ok(running) => running,
            Err(perf_log::NotStarted::Already(running)) => {
                self.notify(
                    Notification::info(tr!(locale, "Already recording performance").to_string())
                        .message(running.path.display().to_string()),
                    cx,
                );
                return;
            }
            Err(perf_log::NotStarted::Failed(error)) => {
                self.notify(
                    Notification::error(tr!(locale, "Cannot record performance").to_string())
                        .message(error),
                    cx,
                );
                return;
            }
        };
        self.notify(
            Notification::info(tr!(
                locale,
                "Recording performance for {secs} s",
                secs = perf_log::RECORD_FOR.as_secs()
            ))
            .message(running.path.display().to_string()),
            cx,
        );
        let generation = running.generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            // Every tick collects the main thread's long tasks; the last one ends it.
            let ticks = perf_log::RECORD_FOR.as_secs() / perf_log::TICK.as_secs();
            for _ in 0..ticks {
                cx.background_executor().timer(perf_log::TICK).await;
                perf_log::tick();
            }
            // Waits for the writer thread to finish the file: a few lines' worth.
            let Some(stopped) = perf_log::stop_if(generation) else {
                return;
            };
            this.update(cx, |this, cx| {
                let locale = glint_ui::locale(cx);
                let notification = match stopped {
                    Ok(path) => {
                        Notification::success(tr!(locale, "Performance recorded").to_string())
                            .message(path.display().to_string())
                    }
                    Err(error) => {
                        Notification::error(tr!(locale, "Cannot record performance").to_string())
                            .message(error.to_string())
                    }
                };
                this.notify(notification, cx);
            })
            .ok();
        })
        .detach();
    }
}
