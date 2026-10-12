//! `workspace/didChangeWatchedFiles`: which disk changes a server's file watchers ask for.
//! The glob syntax is LSP 3.17's: `*`, `?`, `**`, `{a,b}`, `[x]`, `[!x]`; `*` and `?` stop
//! at a path separator. The matcher is globset, as in `nv_workspace::exclude`.
use crate::{lsp, path_to_uri, uri_to_path};
use globset::GlobMatcher;
use lsp::{DidChangeWatchedFilesParams, FileChangeType, FileEvent, FileSystemWatcher, WatchKind};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileChangeKind {
    Created = 1,
    Changed = 2,
    Deleted = 3,
}

impl FileChangeKind {
    fn bit(self) -> u8 {
        match self {
            FileChangeKind::Created => WatchKind::Create.bits(),
            FileChangeKind::Changed => WatchKind::Change.bits(),
            FileChangeKind::Deleted => WatchKind::Delete.bits(),
        }
    }

    fn change_type(self) -> FileChangeType {
        match self {
            FileChangeKind::Created => FileChangeType::CREATED,
            FileChangeKind::Changed => FileChangeType::CHANGED,
            FileChangeKind::Deleted => FileChangeType::DELETED,
        }
    }
}

/// A glob in LSP syntax; `None` when the text is not a valid glob.
pub(crate) fn compile_glob(pattern: &str) -> Option<GlobMatcher> {
    nv_workspace::glob(pattern)
        .ok()
        .map(|g| g.compile_matcher())
}

#[derive(Debug)]
struct Compiled {
    glob: GlobMatcher,
    /// A relative pattern's folder; the path must lie under it.
    base: Option<PathBuf>,
    kinds: u8,
}

/// The compiled watchers of one server.
#[derive(Debug, Default)]
pub struct Watchers {
    compiled: Vec<Compiled>,
    root: Option<PathBuf>,
}

impl Watchers {
    /// An invalid glob is skipped with a warning.
    pub fn new(watchers: &[&FileSystemWatcher], workspace_root: Option<&Path>) -> Watchers {
        let mut compiled = Vec::with_capacity(watchers.len());
        for w in watchers {
            let (text, base) = match &w.glob_pattern {
                lsp::GlobPattern::String(p) => (p.as_str(), None),
                lsp::GlobPattern::Relative(r) => {
                    let uri = match &r.base_uri {
                        lsp::OneOf::Left(folder) => &folder.uri,
                        lsp::OneOf::Right(uri) => uri,
                    };
                    let Some(base) = uri_to_path(uri) else {
                        tracing::warn!("ignoring a watcher with a base that is not a file");
                        continue;
                    };
                    (r.pattern.as_str(), Some(base))
                }
            };
            let Some(glob) = compile_glob(text) else {
                tracing::warn!(
                    pattern = text,
                    "ignoring a watcher glob that does not parse"
                );
                continue;
            };
            let kinds = w
                .kind
                .map_or(WatchKind::all().bits(), |k: WatchKind| k.bits());
            compiled.push(Compiled { glob, base, kinds });
        }
        Watchers {
            compiled,
            root: workspace_root.map(Path::to_path_buf),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.compiled.is_empty()
    }

    pub fn matches(&self, path: &Path, kind: FileChangeKind) -> bool {
        self.compiled.iter().any(|c| {
            if c.kinds & kind.bit() == 0 {
                return false;
            }
            match &c.base {
                Some(base) => path
                    .strip_prefix(base)
                    .is_ok_and(|rest| !rest.as_os_str().is_empty() && c.glob.is_match(rest)),
                // A plain pattern is matched against the path under the workspace folder,
                // and against the absolute path.
                None => {
                    let under_root = self
                        .root
                        .as_deref()
                        .and_then(|r| path.strip_prefix(r).ok())
                        .is_some_and(|rest| c.glob.is_match(rest));
                    under_root
                        || c.glob.is_match(path)
                        || c.glob.is_match(path.strip_prefix("/").unwrap_or(path))
                }
            }
        })
    }
}

/// The notification for the events the watchers match; `None` when none do. A path that
/// appears twice is sent once, the later kind winning.
pub fn did_change_watched_files(
    events: &[(PathBuf, FileChangeKind)],
    w: &Watchers,
) -> Option<DidChangeWatchedFilesParams> {
    // The queue holds each path once, so there is nothing to merge: a repeated path (a caller
    // that did not come from the queue) keeps its later kind through the map.
    let mut at: std::collections::HashMap<&Path, usize> = std::collections::HashMap::new();
    let mut changes: Vec<FileEvent> = Vec::new();
    for (path, kind) in events {
        if !w.matches(path, *kind) {
            continue;
        }
        match at.get(path.as_path()) {
            Some(&i) => changes[i].typ = kind.change_type(),
            None => {
                at.insert(path.as_path(), changes.len());
                changes.push(FileEvent {
                    uri: path_to_uri(path),
                    typ: kind.change_type(),
                });
            }
        }
    }
    (!changes.is_empty()).then_some(DidChangeWatchedFilesParams { changes })
}

/// How many changed files wait for the next flush; a burst past this (a branch switch, a
/// build) drops the rest, which a server finds out by its own rescan.
pub const MAX_QUEUED: usize = 4096;

/// Disk changes waiting to go to the servers: each path once, bounded.
#[derive(Debug, Default)]
pub struct EventQueue {
    events: Vec<(PathBuf, FileChangeKind)>,
    index: std::collections::HashMap<PathBuf, usize>,
    dropped: usize,
}

impl EventQueue {
    /// Queue a change. A path already waiting keeps one entry, the later kind winning; a
    /// create stays a create when the file then changes.
    pub fn push(&mut self, path: PathBuf, kind: FileChangeKind) {
        if let Some(&at) = self.index.get(&path) {
            let held = &mut self.events[at].1;
            *held = match (*held, kind) {
                (FileChangeKind::Created, FileChangeKind::Changed) => FileChangeKind::Created,
                (_, k) => k,
            };
            return;
        }
        if self.events.len() >= MAX_QUEUED {
            self.dropped += 1;
            return;
        }
        self.index.insert(path.clone(), self.events.len());
        self.events.push((path, kind));
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Changes that did not fit since the last flush.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// Everything queued, in arrival order; the queue is empty (and its memory given back
    /// when it grew large) afterwards.
    pub fn flush(&mut self) -> Vec<(PathBuf, FileChangeKind)> {
        self.index.clear();
        self.dropped = 0;
        if self.events.capacity() > 256 {
            self.index.shrink_to_fit();
        }
        std::mem::take(&mut self.events)
    }
}

/// Whether a path is inside a `.git` folder: never sent to a server (VS Code's default
/// `files.watcherExclude` hides the noisy parts, and a server has no use for the rest).
pub fn in_dot_git(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str() == std::ffi::OsStr::new(".git"))
}
