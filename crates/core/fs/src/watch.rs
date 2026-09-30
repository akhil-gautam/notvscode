//! Directory watching (spec §2 `fs`): `notify` (FSEvents on macOS) watches a directory, a
//! debounce thread coalesces its events and hands the callback one batch of changed paths
//! after a quiet period. Directory-level watching sees atomic saves (write temp + rename) as
//! changes of the target path, which a file-level watch would lose.
use notify::{EventKind, RecursiveMode, Watcher as _};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

/// Changed paths (deduplicated, first-seen order) from one quiet period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchBatch {
    pub paths: Vec<PathBuf>,
    /// The OS dropped events (FSEvents "must scan subdirs"): re-read everything under the
    /// watched directory instead of trusting `paths`.
    pub rescan: bool,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot watch {path}: {source}")]
pub struct WatchError {
    pub path: PathBuf,
    #[source]
    pub source: notify::Error,
}

/// A live watch. Dropping it stops the OS watch and the debounce thread; the callback is
/// never called afterwards.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

impl Watcher {
    /// Watch `dir` (recursively or only its direct children). `on_batch` runs on the
    /// debounce thread once events stop arriving for `debounce`, or at the latest every
    /// ten `debounce` periods during a long burst.
    pub fn new(
        dir: &Path,
        recursive: bool,
        debounce: Duration,
        on_batch: impl Fn(WatchBatch) + Send + 'static,
    ) -> Result<Self, WatchError> {
        let err = |source| WatchError {
            path: dir.to_path_buf(),
            source,
        };
        if !dir.is_dir() {
            return Err(err(
                notify::Error::path_not_found().add_path(dir.to_path_buf())
            ));
        }
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut inner = notify::recommended_watcher(move |ev| {
            let _ = tx.send(ev);
        })
        .map_err(err)?;
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        inner.watch(dir, mode).map_err(err)?;
        let root = dir.to_path_buf();
        std::thread::Builder::new()
            .name("nv-fs-watch".into())
            .spawn(move || debounce_loop(rx, &root, recursive, debounce, on_batch))
            .map_err(|e| err(notify::Error::io(e)))?;
        Ok(Self { _inner: inner })
    }
}

#[derive(Default)]
struct Pending {
    batch: WatchBatch,
    seen: HashSet<PathBuf>,
}

impl Pending {
    fn add(&mut self, ev: notify::Result<notify::Event>, root: &Path, recursive: bool) {
        let ev = match ev {
            Ok(ev) => ev,
            Err(err) => {
                tracing::warn!(%err, root = %root.display(), "watch error; rescanning");
                self.batch.rescan = true;
                return;
            }
        };
        if ev.need_rescan() {
            self.batch.rescan = true;
        }
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        for path in ev.paths {
            // FSEvents streams are recursive; a non-recursive watch keeps direct children.
            if !recursive && path != root && path.parent() != Some(root) {
                continue;
            }
            if self.seen.insert(path.clone()) {
                self.batch.paths.push(path);
            }
        }
    }

    fn take(&mut self) -> Option<WatchBatch> {
        self.seen.clear();
        let batch = std::mem::take(&mut self.batch);
        (batch.rescan || !batch.paths.is_empty()).then_some(batch)
    }
}

fn debounce_loop(
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    root: &Path,
    recursive: bool,
    debounce: Duration,
    on_batch: impl Fn(WatchBatch),
) {
    let mut pending = Pending::default();
    let max_latency = debounce * 10;
    // Ends when the watcher (and with it the event sender) is dropped.
    while let Ok(first) = rx.recv() {
        pending.add(first, root, recursive);
        let started = Instant::now();
        let disconnected = loop {
            match rx.recv_timeout(debounce) {
                Ok(ev) => {
                    pending.add(ev, root, recursive);
                    if started.elapsed() >= max_latency {
                        break false;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break false,
                Err(mpsc::RecvTimeoutError::Disconnected) => break true,
            }
        };
        if disconnected {
            return;
        }
        if let Some(batch) = pending.take() {
            on_batch(batch);
        }
    }
}
