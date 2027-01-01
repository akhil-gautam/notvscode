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

/// Changed paths (deduplicated, first-seen order) from one quiet period, spelled under the
/// directory the watch was asked for (FSEvents reports canonical paths, so a watch of
/// `/tmp/x` or of a symlinked folder would otherwise report `/private/tmp/x/...`).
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
        if !dir.is_dir() {
            return Err(WatchError {
                path: dir.to_path_buf(),
                source: notify::Error::path_not_found().add_path(dir.to_path_buf()),
            });
        }
        Self::start(dir, recursive, debounce, on_batch)
    }

    /// Watch `path` itself, non-recursively, never opening a recursive stream on its
    /// parent directory. A file yields only events for that path (siblings and folders
    /// beside it are never delivered); a folder yields only itself and direct entries
    /// (VS Code `fileService.createWatcher(resource, { recursive: false })`).
    pub fn path(
        path: &Path,
        debounce: Duration,
        on_batch: impl Fn(WatchBatch) + Send + 'static,
    ) -> Result<Self, WatchError> {
        if !path.exists() {
            return Err(WatchError {
                path: path.to_path_buf(),
                source: notify::Error::path_not_found().add_path(path.to_path_buf()),
            });
        }
        Self::start(path, false, debounce, on_batch)
    }

    fn start(
        path: &Path,
        recursive: bool,
        debounce: Duration,
        on_batch: impl Fn(WatchBatch) + Send + 'static,
    ) -> Result<Self, WatchError> {
        let err = |source| WatchError {
            path: path.to_path_buf(),
            source,
        };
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
        let root = Root {
            given: path.to_path_buf(),
            canonical: path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            recursive,
        };
        // inotify watches the file, not its name: after an atomic save it would still watch the
        // file that was replaced. The folder sees every one; `Root::map` drops the siblings.
        let watched = match root.canonical.parent() {
            Some(folder) if cfg!(not(target_os = "macos")) && !root.canonical.is_dir() => folder,
            _ => path,
        };
        inner.watch(watched, mode).map_err(err)?;
        std::thread::Builder::new()
            .name("nv-fs-watch".into())
            .spawn(move || debounce_loop(rx, &root, debounce, on_batch))
            .map_err(|e| err(notify::Error::io(e)))?;
        Ok(Self { _inner: inner })
    }
}

/// The watched directory as the caller spelled it and as the OS reports it.
struct Root {
    given: PathBuf,
    canonical: PathBuf,
    recursive: bool,
}

impl Root {
    /// `path` under [`Root::given`], or `None` when a non-recursive watch should drop it.
    fn map(&self, path: PathBuf) -> Option<PathBuf> {
        let rel = path
            .strip_prefix(&self.canonical)
            .or_else(|_| path.strip_prefix(&self.given));
        let Ok(rel) = rel else {
            return self.recursive.then_some(path);
        };
        // FSEvents streams are recursive; a non-recursive watch keeps direct children.
        if !self.recursive && rel.components().count() > 1 {
            return None;
        }
        if rel.as_os_str().is_empty() {
            return Some(self.given.clone());
        }
        Some(self.given.join(rel))
    }
}

#[derive(Default)]
struct Pending {
    batch: WatchBatch,
    seen: HashSet<PathBuf>,
}

impl Pending {
    fn add(&mut self, ev: notify::Result<notify::Event>, root: &Root) {
        let ev = match ev {
            Ok(ev) => ev,
            Err(err) => {
                tracing::warn!(%err, root = %root.given.display(), "watch error; rescanning");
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
        for path in ev.paths.into_iter().filter_map(|p| root.map(p)) {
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
    root: &Root,
    debounce: Duration,
    on_batch: impl Fn(WatchBatch),
) {
    let mut pending = Pending::default();
    let max_latency = debounce * 10;
    // Ends when the watcher (and with it the event sender) is dropped.
    while let Ok(first) = rx.recv() {
        pending.add(first, root);
        let started = Instant::now();
        let disconnected = loop {
            match rx.recv_timeout(debounce) {
                Ok(ev) => {
                    pending.add(ev, root);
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
        // A panicking callback loses its batch, not the watch.
        if let Some(batch) = pending.take()
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_batch(batch))).is_err()
        {
            tracing::error!(root = %root.given.display(), "watch callback panicked; batch dropped");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, Flag};

    fn root() -> Root {
        Root {
            given: PathBuf::from("/ws"),
            canonical: PathBuf::from("/private/ws"),
            recursive: true,
        }
    }

    fn ev(path: &str) -> notify::Result<notify::Event> {
        Ok(notify::Event::new(EventKind::Create(CreateKind::File)).add_path(path.into()))
    }

    /// Run the debounce loop over `events` (sent before it starts), then wait out
    /// `quiet` and close the stream; the batches it delivered.
    fn run(events: Vec<notify::Result<notify::Event>>, quiet: Duration) -> Vec<WatchBatch> {
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        for e in events {
            tx.send(e).unwrap();
        }
        let r = root();
        let t = std::thread::spawn(move || {
            debounce_loop(rx, &r, Duration::from_millis(20), move |b| {
                let _ = out_tx.send(b);
            })
        });
        std::thread::sleep(quiet);
        drop(tx);
        t.join().unwrap();
        out_rx.try_iter().collect()
    }

    #[test]
    fn pending_deduplicates_in_first_seen_order_and_maps_to_the_given_root() {
        let mut p = Pending::default();
        for path in ["/private/ws/b", "/private/ws/a", "/private/ws/b", "/ws/c"] {
            p.add(ev(path), &root());
        }
        p.add(
            Ok(notify::Event::new(EventKind::Access(AccessKind::Any)).add_path("/ws/d".into())),
            &root(),
        );
        assert_eq!(
            p.take(),
            Some(WatchBatch {
                paths: vec!["/ws/b".into(), "/ws/a".into(), "/ws/c".into()],
                rescan: false,
            })
        );
        assert_eq!(p.take(), None, "taking empties the batch");
    }

    #[test]
    fn dropped_events_and_errors_ask_for_a_rescan() {
        let mut p = Pending::default();
        p.add(
            Ok(notify::Event::new(EventKind::Any).set_flag(Flag::Rescan)),
            &root(),
        );
        assert_eq!(p.take().map(|b| b.rescan), Some(true));
        p.add(Err(notify::Error::generic("overflow")), &root());
        assert_eq!(p.take().map(|b| b.rescan), Some(true));
    }

    #[test]
    fn a_non_recursive_root_keeps_only_direct_children() {
        let r = Root {
            recursive: false,
            ..root()
        };
        assert_eq!(r.map("/private/ws".into()), Some("/ws".into()));
        assert_eq!(r.map("/private/ws/a".into()), Some("/ws/a".into()));
        assert_eq!(r.map("/private/ws/a/b".into()), None);
        assert_eq!(r.map("/elsewhere/a".into()), None);
    }

    #[test]
    fn a_burst_is_coalesced_into_one_batch() {
        let events = (0..50).map(|i| ev(&format!("/ws/f{}", i % 5))).collect();
        let batches = run(events, Duration::from_millis(300));
        assert_eq!(batches.len(), 1, "{batches:?}");
        assert_eq!(batches[0].paths.len(), 5);
    }

    #[test]
    fn a_long_burst_is_flushed_at_the_max_latency() {
        let debounce = Duration::from_millis(20);
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let r = root();
        let t = std::thread::spawn(move || {
            debounce_loop(rx, &r, debounce, move |b| {
                let _ = out_tx.send(b);
            })
        });
        // Events every 5 ms (never a quiet `debounce`) for well over the 200 ms latency.
        let start = Instant::now();
        let mut i = 0;
        while start.elapsed() < Duration::from_millis(800) {
            tx.send(ev(&format!("/ws/f{i}"))).unwrap();
            i += 1;
            std::thread::sleep(Duration::from_millis(5));
        }
        let during_burst = out_rx.try_iter().count();
        drop(tx);
        t.join().unwrap();
        assert!(during_burst >= 1, "no batch while the burst lasted");
    }

    #[test]
    fn a_panicking_callback_does_not_stop_later_batches() {
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let r = root();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let t = std::thread::spawn(move || {
            debounce_loop(rx, &r, Duration::from_millis(20), move |b| {
                if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    panic!("callback bug");
                }
                let _ = out_tx.send(b);
            })
        });
        tx.send(ev("/ws/first")).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        tx.send(ev("/ws/second")).unwrap();
        let batch = out_rx.recv_timeout(Duration::from_secs(5));
        drop(tx);
        let _ = t.join();
        assert_eq!(
            batch.map(|b| b.paths),
            Ok(vec![PathBuf::from("/ws/second")])
        );
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn watching_a_file_reports_only_that_file_not_siblings_or_descendants() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("target.txt");
        let sibling = d.path().join("sibling.txt");
        std::fs::write(&target, "one\n").unwrap();
        std::fs::write(&sibling, "sib\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _w = Watcher::path(&target, Duration::from_millis(60), move |b| {
            let _ = tx.send(b);
        })
        .unwrap();

        std::fs::write(&sibling, "changed sibling\n").unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub/deep.txt"), "deep\n").unwrap();
        // Under load macOS can still deliver the target's own creation, from just before the
        // watch began; nothing else may be reported.
        let quiet = Instant::now() + Duration::from_millis(500);
        while let Ok(b) = rx.recv_timeout(quiet.saturating_duration_since(Instant::now())) {
            assert_eq!(
                b.paths,
                vec![target.clone()],
                "sibling or subdirectory activity was reported on a file watch: {b:?}"
            );
        }

        std::fs::write(&target, "two\n").unwrap();
        let batch = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("target write reported");
        assert_eq!(batch.paths, vec![target.clone()], "{batch:?}");

        // Atomic save (temp + rename over the file) and delete are still reported.
        let tmp = d.path().join("target.txt.tmp");
        std::fs::write(&tmp, "three\n").unwrap();
        std::fs::rename(&tmp, &target).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut reported_rename = false;
        while Instant::now() < deadline {
            if let Ok(b) = rx.recv_timeout(Duration::from_millis(300)) {
                assert_eq!(b.paths, vec![target.clone()], "{b:?}");
                reported_rename = true;
                break;
            }
        }
        assert!(reported_rename, "atomic replace of target not reported");

        std::fs::remove_file(&target).unwrap();
        let mut reported_delete = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(b) = rx.recv_timeout(Duration::from_millis(300)) {
                assert!(b.paths.contains(&target), "{b:?}");
                reported_delete = true;
                break;
            }
        }
        assert!(reported_delete, "delete of target not reported");
    }
}
