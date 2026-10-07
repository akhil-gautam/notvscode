//! The list behind Reopen Closed Editor (VS Code's `recentlyClosedEditors`): the files whose
//! editors were closed, newest last, kept in batches so that one command that closed several
//! editors brings them all back at once.
use std::path::{Path, PathBuf};

/// `D1.MAX_RECENTLY_CLOSED_EDITORS`.
pub const MAX_RECENTLY_CLOSED_EDITORS: usize = 20;

/// One closed editor: its file, where its tab was and whether it was pinned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    pub path: PathBuf,
    pub index: usize,
    pub sticky: bool,
    pub batch: u64,
}

#[derive(Debug, Default)]
pub struct RecentlyClosed {
    entries: Vec<Closed>,
    batch: u64,
    batch_open: bool,
}

impl RecentlyClosed {
    /// An editor closed. It joins the batch that is open, or starts one (VS Code's
    /// `currentRecentlyClosedEditorsBatchId`, one per microtask). An older entry for the same
    /// file goes, and the oldest entry past [`MAX_RECENTLY_CLOSED_EDITORS`].
    pub fn record(&mut self, path: PathBuf, index: usize, sticky: bool) {
        self.entries.retain(|e| e.path != path);
        if !self.batch_open {
            self.batch_open = true;
            self.batch += 1;
        }
        self.entries.push(Closed {
            path,
            index,
            sticky,
            batch: self.batch,
        });
        if self.entries.len() > MAX_RECENTLY_CLOSED_EDITORS {
            self.entries.remove(0);
        }
    }

    /// The batch ends (the "microtask" boundary): the next close starts a new one.
    pub fn end_batch(&mut self) {
        self.batch_open = false;
    }

    /// Whether the next close would join a batch already started.
    pub fn batch_open(&self) -> bool {
        self.batch_open
    }

    /// Every trailing entry of the newest batch, oldest first; empty when there is none.
    pub fn take_last_batch(&mut self) -> Vec<Closed> {
        let Some(last) = self.entries.last().map(|e| e.batch) else {
            return Vec::new();
        };
        let keep = self
            .entries
            .iter()
            .rposition(|e| e.batch != last)
            .map_or(0, |at| at + 1);
        self.entries.split_off(keep)
    }

    /// A file (or a folder with files in it) was deleted or renamed: nothing under it can be
    /// reopened.
    pub fn forget_path(&mut self, path: &Path) {
        self.entries.retain(|e| !e.path.starts_with(path));
    }

    pub fn can_reopen(&self) -> bool {
        !self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
