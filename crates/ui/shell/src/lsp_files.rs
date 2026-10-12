//! What the window gives its language servers besides documents: the files that changed on
//! disk (for the watchers a server registered with `workspace/didChangeWatchedFiles`) and
//! an Output channel per server for what it logs.
use crate::documents::update_workbench;
use crate::workbench::Workbench;
use gpui::{Context, Task, Window};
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

fn level(t: MessageType) -> LogLevel {
    match t {
        MessageType::ERROR => LogLevel::Error,
        MessageType::WARNING => LogLevel::Warning,
        MessageType::INFO => LogLevel::Info,
        _ => LogLevel::Debug,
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
    /// files: queued, and sent one batch per [`WATCH_DEBOUNCE`].
    pub(crate) fn lsp_files_changed(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lsp) = &mut self.lsp else { return };
        if paths.is_empty() || !lsp.hub.watches_files() {
            return;
        }
        for path in paths {
            if in_dot_git(path) || lsp.watch.queue.len() >= nv_lsp::watch::MAX_QUEUED {
                continue;
            }
            lsp.watch.queue.push(path.clone(), kind_of(path));
        }
        if lsp.watch.queue.is_empty() || lsp.watch.flush.is_some() {
            return;
        }
        lsp.watch.flush = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(WATCH_DEBOUNCE).await;
            update_workbench(&this, cx, |wb, _, _| wb.lsp_flush_files()).await;
        }));
    }

    pub(crate) fn lsp_flush_files(&mut self) {
        let Some(lsp) = &mut self.lsp else { return };
        lsp.watch.flush = None;
        let events = lsp.watch.queue.flush();
        lsp.hub.files_changed(&events);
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
            match line.level {
                Some(t) => out.append_log(&id, level(t), &line.text, now),
                None => out.append_text(&id, format!("{}\n", line.text).as_bytes()),
            }
        }
        drop(out);
        if !logs.is_empty() {
            cx.notify();
        }
    }
}

impl Workbench {
    /// Disk changes queued for the servers and not yet sent (a test hook).
    pub fn lsp_watch_queued(&self) -> usize {
        self.lsp.as_ref().map_or(0, |l| l.watch.queue.len())
    }
}
