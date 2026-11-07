//! What the window gives its language servers besides documents: the files that changed on
//! disk (for the watchers a server registered with `workspace/didChangeWatchedFiles`) and
//! an Output channel per server for what it logs.
use crate::workbench::Workbench;
use gpui::{Context, Task};
use nv_lsp::lsp::MessageType;
use nv_lsp::{EventQueue, FileChangeKind, in_dot_git};
use nv_output::{ChannelGroup, ChannelId, ChannelKind, LogLevel};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Disk changes are sent to the servers in one batch per this long.
pub(crate) const WATCH_DEBOUNCE: Duration = Duration::from_millis(100);
/// How often the servers' logs are read (stderr has no event to wake us).
pub(crate) const LOG_POLL: Duration = Duration::from_millis(500);
/// A file whose birth is this recent counts as created, not changed.
const CREATED_WITHIN: Duration = Duration::from_secs(2);

/// Disk changes waiting for the next batch.
#[derive(Default)]
pub(crate) struct WatchState {
    pub(crate) queue: EventQueue,
    flush: Option<Task<()>>,
}

/// The output channel of the server named `name`.
pub fn server_channel(name: &str) -> ChannelId {
    ChannelId(format!("lsp:{name}"))
}

/// The shipped language client's mapping of `window/logMessage`: Error, Warning, Info and
/// Debug (LSP 3.18's 5) by their levels, anything else (`Log`) as a plain line, which a log
/// channel records at Info.
fn level(t: MessageType) -> LogLevel {
    match t {
        MessageType::ERROR => LogLevel::Error,
        MessageType::WARNING => LogLevel::Warning,
        MessageType::INFO => LogLevel::Info,
        other => match serde_json::to_value(other).ok().and_then(|v| v.as_i64()) {
            Some(5) => LogLevel::Debug,
            _ => LogLevel::Info,
        },
    }
}

/// The kind of change a path reports: gone is deleted, a file born a moment ago is created,
/// anything else changed. (The OS watcher names paths only.)
fn kind_of(path: &Path) -> FileChangeKind {
    match std::fs::metadata(path) {
        Err(_) => FileChangeKind::Deleted,
        Ok(meta) => {
            let fresh = meta
                .created()
                .ok()
                .and_then(|born| SystemTime::now().duration_since(born).ok())
                .is_some_and(|age| age < CREATED_WITHIN);
            if fresh {
                FileChangeKind::Created
            } else {
                FileChangeKind::Changed
            }
        }
    }
}

impl Workbench {
    /// Disk changes (already cut by `files.watcherExclude`) for the servers that watch
    /// files: queued (a path is only noted here, nothing is read from the disk), and sent one
    /// batch per [`WATCH_DEBOUNCE`].
    pub(crate) fn lsp_files_changed(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        if paths.is_empty() || !lsp.hub.watches_files() {
            return;
        }
        for path in paths {
            if in_dot_git(path) || lsp.watch.queue.len() >= nv_lsp::watch::MAX_QUEUED {
                continue;
            }
            // The kind is worked out off the UI thread when the batch is sent.
            lsp.watch.queue.push(path.clone(), FileChangeKind::Changed);
        }
        self.lsp_schedule_flush(cx);
    }

    fn lsp_schedule_flush(&mut self, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        if lsp.watch.queue.is_empty() || lsp.watch.flush.is_some() {
            return;
        }
        let window = self.window;
        lsp.watch.flush = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WATCH_DEBOUNCE).await;
            let Some(events) =
                crate::documents::update_workbench_app(&this, window, cx, |wb, _| {
                    wb.lsp_take_batch()
                })
                .await
            else {
                return;
            };
            // Each path's kind is read from the disk here, not on the UI thread.
            let probed = cx
                .background_executor()
                .spawn(async move {
                    events
                        .into_iter()
                        .map(|(path, _)| {
                            let kind = kind_of(&path);
                            (path, kind)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.lsp_send_batch(&probed, cx)
            })
            .await;
        }));
    }

    fn lsp_take_batch(&mut self) -> Vec<(PathBuf, FileChangeKind)> {
        self.lsp
            .as_mut()
            .map_or_else(Vec::new, |lsp| lsp.watch.queue.flush())
    }

    fn lsp_send_batch(&mut self, events: &[(PathBuf, FileChangeKind)], cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        lsp.watch.flush = None;
        lsp.hub.files_changed(events);
        // What came in while the kinds were read waits for the next batch.
        self.lsp_schedule_flush(cx);
    }

    /// Copy what the servers logged since the last call to their Output channels: stderr
    /// as it comes, `window/logMessage` with its level. A channel is made when its server
    /// first runs and stays (in the picker) after the server stops, as VS Code's does.
    pub(crate) fn lsp_pull_logs(&mut self, cx: &mut Context<Self>) {
        let hub = self.output_hub();
        let Some(lsp) = &mut self.lsp else { return };
        let names: Vec<String> = lsp
            .hub
            .servers()
            .iter()
            .map(|s| s.server.name().to_string())
            .collect();
        let logs = lsp.hub.take_logs();
        // A server runs: its log is polled until none does. A starting server's lines wait
        // for its `initialized` event, which reaches here through `lsp_drain`.
        if !names.is_empty() && !lsp.log_polling {
            lsp.log_polling = true;
            let window = self.window;
            lsp.logs = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOG_POLL).await;
                    let polling =
                        crate::documents::update_workbench_app(&this, window, cx, |wb, cx| {
                            wb.lsp_log_tick(cx)
                        })
                        .await;
                    if polling != Some(true) {
                        break;
                    }
                }
            }));
        }
        if names.is_empty() && logs.is_empty() {
            return;
        }
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let mut out = hub.lock().unwrap_or_else(|e| e.into_inner());
        for name in names.iter().chain(logs.iter().map(|l| &l.server)) {
            out.channel(
                server_channel(name),
                name,
                ChannelKind::Log,
                ChannelGroup::Extension,
            );
        }
        for line in &logs {
            let id = server_channel(&line.server);
            // A stderr line is logged at Error level, as the client's default stdio options do.
            let at = line.level.map_or(LogLevel::Error, level);
            out.append_log(&id, at, &line.text, now);
        }
        drop(out);
        if !logs.is_empty() {
            cx.notify();
        }
    }
}

impl Workbench {
    /// One turn of the log poll: copy the logs; `false` (the poll ends) when no server runs.
    fn lsp_log_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lsp) = &mut self.lsp else {
            return false;
        };
        lsp.log_polls += 1;
        self.lsp_pull_logs(cx);
        let Some(lsp) = &mut self.lsp else {
            return false;
        };
        lsp.log_polling = !lsp.hub.servers().is_empty();
        lsp.log_polling
    }

    /// How many times the log poll has looked at the servers' logs.
    #[doc(hidden)]
    pub fn lsp_log_polls_for_test(&self) -> usize {
        self.lsp.as_ref().map_or(0, |l| l.log_polls)
    }

    /// Disk changes queued for the servers and not yet sent (a test hook).
    pub fn lsp_watch_queued(&self) -> usize {
        self.lsp.as_ref().map_or(0, |l| l.watch.queue.len())
    }
}
