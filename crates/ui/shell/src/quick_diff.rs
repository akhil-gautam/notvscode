//! Quick diff in open editors (VS Code's `QuickDiffModel` and `QuickDiffDecorator`): a file's
//! text in the index (Git's primary "Local Changes (Working Tree)" provider) and, for a file
//! with staged changes, at HEAD (the secondary "Local Changes (Index)" one), diffed with the
//! editor's text after each status refresh and once edits pause, drawn as `editorGutter.*`
//! marks. Reading and diffing run on the background executor.
use crate::{
    documents::{DocId, update_workbench},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_editor_view::plan::{Decorations, QuickDiffKind, QuickDiffMark};
use nv_scm::{
    GroupKind, Repository, Rev,
    diff::{self, DiffOptions, MarkKind},
};
use std::{collections::HashMap, path::Path, time::Duration};

/// VS Code's quick diff `ThrottledDelayer(200)`: edits are diffed once they pause this long.
pub const QUICK_DIFF_DELAY: Duration = Duration::from_millis(200);

/// The texts an open file is compared with; `None` where it has no such quick diff.
#[derive(Clone, Debug, Default)]
struct Originals {
    index: Option<String>,
    head: Option<String>,
}

/// What a cached [`Originals`] depends on: the HEAD commit, this file's index entry (the
/// `<mode> <object> <stage>` lines), conflict and staged state, and the path. A status refresh
/// keeps the cached originals while all of these are unchanged (VS Code's `QuickDiffModel`
/// keeps its cached original text until the original resource changes).
#[derive(Clone, Debug, PartialEq, Eq)]
struct OriginalKey {
    head_commit: Option<String>,
    index_entry: Option<String>,
    conflicted: bool,
    staged: bool,
    path: std::path::PathBuf,
}

/// Cached originals with the [`OriginalKey`] they were read for (`None` when read outside a
/// status refresh, such as first open; the next status refresh then reads them with a key).
struct CachedOriginal {
    key: Option<OriginalKey>,
    originals: Originals,
}

/// A file's line changes against one original, with what a row of the changed text was in
/// the original: found by bisection, so a lookup costs the same for any number of changes.
#[derive(Clone, Debug, Default)]
pub(crate) struct LineMap {
    changes: Vec<diff::LineChange>,
    /// `delta[i]`: how many lines the changes before `i` added to the original's.
    delta: Vec<i64>,
}

/// What a row of the changed text is in its original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locate {
    /// Inside a change: the row is not in the original.
    Changed,
    /// Untouched, and this row of the original.
    Same(u32),
}

impl LineMap {
    pub(crate) fn new(changes: Vec<diff::LineChange>) -> LineMap {
        let mut total = 0i64;
        let delta = changes
            .iter()
            .map(|c| {
                let before = total;
                total += i64::from(c.original.len() as u32) - i64::from(c.modified.len() as u32);
                before
            })
            .collect();
        LineMap { changes, delta }
    }

    /// The changes the map was made from.
    pub(crate) fn changes(&self) -> &[diff::LineChange] {
        &self.changes
    }

    pub(crate) fn locate(&self, row: u32) -> Locate {
        // The first change that ends after `row`; every earlier one is above it.
        let i = self.changes.partition_point(|c| c.modified.end <= row);
        if self.changes.get(i).is_some_and(|c| c.modified.start <= row) {
            return Locate::Changed;
        }
        let shift = self.delta.get(i).copied().unwrap_or_else(|| {
            self.delta.last().copied().unwrap_or(0)
                + self.changes.last().map_or(0, |c| {
                    i64::from(c.original.len() as u32) - i64::from(c.modified.len() as u32)
                })
        });
        Locate::Same((i64::from(row) + shift).max(0) as u32)
    }
}

/// The changes a diff of the file's text found, for the text of `version`: against the index
/// (the primary quick diff) and, for a file with staged changes, against HEAD.
#[derive(Clone, Debug, Default)]
pub(crate) struct DocChanges {
    pub(crate) version: u64,
    /// The index text `index` was diffed against: the selected-range commands pair it with
    /// the changes, never with another read of the index.
    pub(crate) index_text: Option<std::sync::Arc<str>>,
    pub(crate) index: Option<LineMap>,
    pub(crate) head: Option<LineMap>,
}

/// Each open file's confirmed originals, and the last diff started for it (an older one's
/// result is dropped). Only confirmed originals live in `originals`: unconfirmed ones are
/// moved aside into `suspended` so no reader of `originals` (marks, diffs, edit timers or
/// the index commands) can reach them by accident.
#[derive(Default)]
pub struct QuickDiffs {
    originals: HashMap<DocId, CachedOriginal>,
    /// Originals held out of `originals` while a refresh's `ls-files` (and any re-read) is
    /// still to answer. Used only to restore a confirmed unchanged key; dropped on change.
    suspended: HashMap<DocId, CachedOriginal>,
    /// Latest key reported by a refresh's `ls-files` per doc: if the re-read for that key
    /// is dropped by an edit's newer epoch, the edit timer's replacement read is tagged
    /// with this key (the user only edited the buffer, not the index).
    pending_keys: HashMap<DocId, OriginalKey>,
    epochs: HashMap<DocId, u64>,
    /// The wait after each file's last edit: replacing it cancels the superseded one.
    timers: HashMap<DocId, gpui::Task<()>>,
    changes: HashMap<DocId, std::sync::Arc<DocChanges>>,
    /// Generation of quick-diff / status refreshes; an older `ls-files` callback finding a
    /// newer one has started returns without touching anything.
    refresh_seq: u64,
    /// A refresh has started and its `ls-files` has not answered. A read or diff that lands
    /// meanwhile may predate the git write behind that refresh, so it is dropped for every
    /// file the refresh covers; the answer then restores or re-reads each of them.
    confirming: bool,
    /// Docs whose index text / pair is unconfirmed while a refresh or re-read runs:
    /// `index_snapshot`, `index_text` and `has_staged` hand nothing out for them.
    index_pending: std::collections::HashSet<DocId>,
    /// Bumped whenever any file's changes were replaced.
    changes_epoch: u64,
    /// Count of background `Originals::read` runs started, for tests.
    original_reads: usize,
    /// Count of background `ls-files` index-listing tasks finished, for tests.
    ls_files_tasks_done: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl QuickDiffs {
    /// The index text of `id`'s file (the primary quick diff's original), for
    /// `editor.formatOnSaveMode: modifications`; `None` where the file has none or where a
    /// refresh / re-read has not yet confirmed it: formatting modifications against an
    /// index that may have been replaced would format the wrong rows (VS Code's `x1o`
    /// resolves the current original model at save time).
    pub(crate) fn index_text(&self, id: DocId) -> Option<String> {
        if self.index_pending.contains(&id) {
            return None;
        }
        self.originals.get(&id)?.originals.index.clone()
    }

    /// The index text of `id`'s file and its changes against the text of `version`, from one
    /// diff; `None` when the file has no index text (untracked, conflicted, new), while a
    /// refresh / re-read has not confirmed the index text yet, or the diff is pending,
    /// stale or being read again. The commands that build index text from this pair must
    /// wait for it: staging range 2 from a pre-stage index text rewrites the blob from
    /// before range 1 and silently unstages range 1 (VS Code returns silently when there
    /// is no `diffInformation`: `stageSelectedChanges` / `revertSelectedRanges`).
    pub(crate) fn index_snapshot(
        &self,
        id: DocId,
        version: u64,
    ) -> Option<(std::sync::Arc<str>, Vec<diff::LineChange>)> {
        if self.index_pending.contains(&id) {
            return None;
        }
        let c = self.changes_for(id, version)?;
        Some((c.index_text.clone()?, c.index.as_ref()?.changes().to_vec()))
    }

    /// `id`'s changes, when they are for text of `version`.
    pub(crate) fn changes_for(
        &self,
        id: DocId,
        version: u64,
    ) -> Option<std::sync::Arc<DocChanges>> {
        self.changes
            .get(&id)
            .filter(|c| c.version == version)
            .cloned()
    }

    #[doc(hidden)]
    pub fn changes_epoch(&self) -> u64 {
        self.changes_epoch
    }

    /// The cached `(index, head)` original texts for `id`, if originals are cached. For tests.
    #[doc(hidden)]
    pub fn original_texts_for_test(&self, id: DocId) -> Option<(Option<String>, Option<String>)> {
        let o = &self.originals.get(&id)?.originals;
        Some((o.index.clone(), o.head.clone()))
    }

    /// Which of `originals`, `epochs`, `changes` still hold an entry for `id`. For tests.
    #[doc(hidden)]
    pub fn cached_for_test(&self, id: DocId) -> (bool, bool, bool) {
        (
            self.originals.contains_key(&id),
            self.epochs.contains_key(&id),
            self.changes.contains_key(&id),
        )
    }

    /// Whether `index_snapshot` has a pair ready for `(id, version)`. For tests.
    #[doc(hidden)]
    pub fn has_index_snapshot_for_test(&self, id: DocId, version: u64) -> bool {
        self.index_snapshot(id, version).is_some()
    }

    /// [`index_text`](Self::index_text), for tests. `pub` for integration tests.
    #[doc(hidden)]
    pub fn index_text_for_test(&self, id: DocId) -> Option<String> {
        self.index_text(id)
    }

    /// [`has_staged`](Self::has_staged), for tests.
    #[doc(hidden)]
    pub fn has_staged_for_test(&self, id: DocId) -> bool {
        self.has_staged(id)
    }

    /// Whether `id`'s index text / pair is waiting on a refresh or re-read. For tests.
    #[doc(hidden)]
    pub fn index_pending_for_test(&self, id: DocId) -> bool {
        self.index_pending.contains(&id)
    }

    /// How many original reads (`git show`) this workbench started. For tests.
    #[doc(hidden)]
    pub fn original_reads_for_test(&self) -> usize {
        self.original_reads
    }

    /// Shared count of this workbench's finished `ls-files` tasks. For tests.
    #[doc(hidden)]
    pub fn ls_files_done_for_test(&self) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        self.ls_files_tasks_done.clone()
    }

    /// The quick-diff refresh generation (`refresh_seq`, bumped by each suspension). For tests.
    #[doc(hidden)]
    pub fn refresh_seq_for_test(&self) -> u64 {
        self.refresh_seq
    }

    /// Whether `id`'s file has staged changes (a HEAD original beside the index one),
    /// from confirmed originals only: while a refresh or re-read has not confirmed the
    /// original, false rather than the pre-refresh HEAD text's presence.
    pub(crate) fn has_staged(&self, id: DocId) -> bool {
        if self.index_pending.contains(&id) {
            return false;
        }
        self.originals
            .get(&id)
            .is_some_and(|o| o.originals.head.is_some())
    }

    /// A tab closed: forget its originals (live and suspended), keys, epoch, pending flag
    /// and changes, and cancel any diff still in flight for it (its reply checks the epoch).
    pub(crate) fn closed(&mut self, id: DocId) {
        self.index_pending.remove(&id);
        self.suspended.remove(&id);
        self.pending_keys.remove(&id);
        self.originals.remove(&id);
        self.epochs.remove(&id);
        self.timers.remove(&id);
        if self.changes.remove(&id).is_some() {
            self.changes_epoch += 1;
        }
    }

    /// Move `target_ids`' live originals out of `originals` and mark their index text/pair
    /// unconfirmed until this refresh confirms them unchanged or a fresh read lands.
    /// Moving them out (rather than only flagging) is what guarantees that an edit whose
    /// timer fires after a dropped re-read finds no originals to diff against and reads
    /// git again, instead of keeping the pre-stage / pre-commit originals forever.
    /// `changes` and `changes_epoch` stay untouched so blame can keep using them meanwhile,
    /// and the `index_pending` check on `index_snapshot` stops commands pairing the old
    /// `index_text` kept on `DocChanges`. Returns the new refresh generation.
    fn suspend_for_refresh(&mut self, target_ids: &[DocId]) -> u64 {
        self.refresh_seq += 1;
        let targets: std::collections::HashSet<DocId> = target_ids.iter().copied().collect();
        self.index_pending.retain(|id| targets.contains(id));
        self.suspended.retain(|id, _| targets.contains(id));
        self.pending_keys.retain(|id, _| targets.contains(id));
        for id in target_ids {
            if let Some(c) = self.originals.remove(id) {
                self.suspended.insert(*id, c);
            }
            self.index_pending.insert(*id);
        }
        self.confirming = !target_ids.is_empty();
        self.refresh_seq
    }

    fn bump(&mut self, id: DocId) -> u64 {
        let epoch = self.epochs.entry(id).or_default();
        *epoch += 1;
        *epoch
    }
}

/// The rows of `text` that differ from `original` (`FormatOnSaveParticipant`'s quick diff
/// changes). A pure deletion has no row of its own: the bundle formats the line at
/// `modifiedStartLineNumber`, the line the deletion follows (the first line when it is at the
/// start). It runs a line diff: callers keep it off the UI thread.
pub(crate) fn changed_rows(original: &str, text: &str) -> Vec<std::ops::Range<u32>> {
    diff::diff(original, text, DiffOptions::default())
        .into_iter()
        .map(|c| {
            if c.modified.is_empty() {
                let row = c.modified.start.saturating_sub(1);
                row..row + 1
            } else {
                c.modified
            }
        })
        .collect()
}

impl Originals {
    /// A conflicted file has no primary quick diff (and an untracked one is not in the index);
    /// only a file with staged changes has a secondary one. Binary texts are skipped, and so
    /// are files opened through a symbolic link (`opened`) or inside `.git`, as VS Code's
    /// `provideOriginalResource`.
    fn read(
        repo: &Repository,
        path: &Path,
        opened: &Path,
        conflicted: bool,
        staged: bool,
    ) -> Originals {
        let link = std::fs::symlink_metadata(opened).is_ok_and(|m| m.file_type().is_symlink());
        if link || path.components().any(|c| c.as_os_str() == ".git") {
            return Originals::default();
        }
        // A UTF-8 BOM is the file's encoding, not its text: the document has none, so the
        // original must not either (else line 1 differs, and staging doubles the BOM).
        let text = |rev| match repo.show(rev, path) {
            Ok(bytes) => bytes.and_then(|b| String::from_utf8(b).ok()).map(|mut t| {
                if t.starts_with('\u{feff}') {
                    t.remove(0);
                }
                t
            }),
            Err(err) => {
                tracing::debug!(%err, "no quick diff original");
                None
            }
        };
        Originals {
            index: (!conflicted).then(|| text(Rev::Index)).flatten(),
            head: staged.then(|| text(Rev::Head)).flatten(),
        }
    }

    /// The gutter marks, and the changes they come from (one diff per original, kept for the
    /// blame lookup and the selected-range commands). `scm.diffDecorationsIgnoreTrimWhitespace`
    /// is `false`.
    fn analyse(&self, text: &str) -> (Vec<QuickDiffMark>, Option<LineMap>, Option<LineMap>) {
        let changes = |original: &Option<String>| {
            original
                .as_deref()
                .map(|o| diff::diff(o, text, DiffOptions::default()))
        };
        let (index, head) = (changes(&self.index), changes(&self.head));
        let marks = diff::gutter_marks(
            index.as_deref().unwrap_or_default(),
            head.as_deref().unwrap_or_default(),
        )
        .into_iter()
        .map(|m| QuickDiffMark {
            kind: match m.kind {
                MarkKind::Added => QuickDiffKind::Added,
                MarkKind::Modified => QuickDiffKind::Modified,
                MarkKind::Deleted => QuickDiffKind::Deleted,
            },
            rows: m.lines,
            secondary: m.secondary,
        })
        .collect();
        (marks, index.map(LineMap::new), head.map(LineMap::new))
    }
}

impl Workbench {
    /// [`refresh_quick_diffs`](Self::refresh_quick_diffs), for tests that need what happens
    /// before the re-read lands.
    #[doc(hidden)]
    pub fn refresh_quick_diffs_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_quick_diffs(window, cx);
    }

    /// The open documents a quick diff covers: `(DocId, path, conflicted, staged)` for
    /// regular non-loading files, `path` being the canonical key where present.
    fn quick_diff_targets(&self) -> Vec<(DocId, std::path::PathBuf, bool, bool)> {
        let state = self.scm.state();
        let merge_paths: std::collections::HashSet<&Path> = state
            .map(|s| s.group(GroupKind::Merge))
            .into_iter()
            .flatten()
            .map(|r| r.path.as_path())
            .collect();
        let index_paths: std::collections::HashSet<&Path> = state
            .map(|s| s.group(GroupKind::Index))
            .into_iter()
            .flatten()
            .map(|r| r.path.as_path())
            .collect();
        let mut targets = Vec::new();
        for doc in &self.documents {
            if doc.diff.is_some() || doc.pane.is_some() || doc.loading {
                continue;
            }
            let Some(path) = doc.key.clone().or_else(|| doc.path.clone()) else {
                continue;
            };
            let conflicted = merge_paths.contains(path.as_path());
            let staged = index_paths.contains(path.as_path());
            targets.push((doc.id, path, conflicted, staged));
        }
        targets
    }

    /// A status refresh (`refresh_scm`) started: its `git status` is still running and its
    /// quick-diff `ls-files` and `git show` have not even started yet. From this moment no
    /// file's old index text or pair may be handed out until `refresh_quick_diffs` (started
    /// when the status lands) confirms each file unchanged or re-reads it — a git write
    /// that caused the refresh may already have replaced the index. Also invalidates the
    /// `ls-files` callbacks of any earlier in-flight refresh (`refresh_seq`).
    pub(crate) fn begin_quick_diff_status_refresh(&mut self) {
        let targets = self.quick_diff_targets();
        let ids: Vec<DocId> = targets.iter().map(|t| t.0).collect();
        self.quick_diffs.suspend_for_refresh(&ids);
    }

    /// [`begin_quick_diff_status_refresh`](Self::begin_quick_diff_status_refresh), for tests.
    #[doc(hidden)]
    pub fn begin_quick_diff_status_refresh_for_test(&mut self) {
        self.begin_quick_diff_status_refresh();
    }

    /// A status refresh, a new repository or none: read the open files' originals only for
    /// files whose [`OriginalKey`] changed (HEAD commit, index entry, conflict/staged state,
    /// path), and diff again only files whose text version moved on. The index entries come
    /// from one batched `git ls-files` per refresh, never per file. Until each file is
    /// confirmed unchanged or its fresh read lands, `index_snapshot`, `index_text` and
    /// `has_staged` return nothing from before the refresh; blame keeps using `changes`.
    pub(crate) fn refresh_quick_diffs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        self.quick_diffs.originals.retain(|id, _| ids.contains(id));
        self.quick_diffs.suspended.retain(|id, _| ids.contains(id));
        self.quick_diffs
            .pending_keys
            .retain(|id, _| ids.contains(id));
        self.quick_diffs.epochs.retain(|id, _| ids.contains(id));
        self.quick_diffs.timers.retain(|id, _| ids.contains(id));
        self.quick_diffs.changes.retain(|id, _| ids.contains(id));

        let (Some(repo), Some(state)) = (self.scm.repository().cloned(), self.scm.state()) else {
            self.quick_diffs.refresh_seq += 1;
            self.quick_diffs.confirming = false;
            self.quick_diffs.index_pending.clear();
            self.quick_diffs.suspended.clear();
            self.quick_diffs.pending_keys.clear();
            for id in ids {
                self.update_quick_diff(id, false, None, window, cx);
            }
            return;
        };
        let head_commit = state.head.commit.clone();
        let targets = self.quick_diff_targets();
        let target_ids: Vec<DocId> = targets.iter().map(|t| t.0).collect();
        // Unpaired until each file's key is known to be unchanged or its new read lands.
        let seq = self.quick_diffs.suspend_for_refresh(&target_ids);
        if targets.is_empty() {
            return;
        }
        let paths: Vec<std::path::PathBuf> = targets.iter().map(|(_, p, _, _)| p.clone()).collect();
        let scope = self.git_log_scope();
        let ls_done = self.quick_diffs.ls_files_tasks_done.clone();
        let task = cx.background_executor().spawn(async move {
            let r = scope.run(|| repo.index_entries(&paths));
            ls_done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            r
        });
        cx.spawn_in(window, async move |this, cx| {
            let entries = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                // A newer refresh (or status refresh) owns the pending state now.
                if wb.quick_diffs.refresh_seq != seq {
                    return;
                }
                wb.quick_diffs.confirming = false;
                let entries = match entries {
                    Ok(entries) => entries,
                    Err(err) => {
                        // We could not confirm any key from the index: never restore the
                        // old originals. Re-read each file's originals directly (`git show`,
                        // independent of `ls-files`) and keep commands waiting until then.
                        tracing::debug!(%err, "quick diff index listing failed; re-reading");
                        for (id, _, _, _) in &targets {
                            wb.quick_diffs.suspended.remove(id);
                            wb.quick_diffs.originals.remove(id);
                            wb.quick_diffs.pending_keys.remove(id);
                            if wb.doc(*id).is_some() {
                                wb.quick_diffs.index_pending.insert(*id);
                                wb.update_quick_diff(*id, true, None, window, cx);
                            } else {
                                wb.quick_diffs.index_pending.remove(id);
                            }
                        }
                        return;
                    }
                };
                for (id, path, conflicted, staged) in targets {
                    let current_path = wb
                        .doc(id)
                        .filter(|d| d.diff.is_none() && d.pane.is_none() && !d.loading)
                        .and_then(|d| d.key.clone().or_else(|| d.path.clone()));
                    if current_path.as_ref() != Some(&path) {
                        // Closed, loading or renamed while `ls-files` ran: this listing is
                        // for the old path. Never pair it with the new path's buffer.
                        wb.quick_diffs.suspended.remove(&id);
                        wb.quick_diffs.pending_keys.remove(&id);
                        if current_path.is_some() {
                            wb.quick_diffs.index_pending.insert(id);
                            wb.update_quick_diff(id, true, None, window, cx);
                        } else {
                            wb.quick_diffs.index_pending.remove(&id);
                        }
                        continue;
                    }
                    let key = OriginalKey {
                        head_commit: head_commit.clone(),
                        index_entry: entries.get(&path).cloned(),
                        conflicted,
                        staged,
                        path,
                    };
                    wb.quick_diffs.pending_keys.insert(id, key.clone());
                    // Reads started before this answer never land, even when the file turns
                    // out unchanged and `update_quick_diff` has nothing to do.
                    wb.quick_diffs.bump(id);
                    let live_exact = wb
                        .quick_diffs
                        .originals
                        .get(&id)
                        .is_some_and(|c| c.key.as_ref() == Some(&key));
                    if live_exact {
                        // A fresh read for this exact key already landed during ls-files.
                        wb.quick_diffs.suspended.remove(&id);
                        wb.quick_diffs.index_pending.remove(&id);
                        wb.update_quick_diff(id, false, None, window, cx);
                    } else if let Some(c) = wb
                        .quick_diffs
                        .suspended
                        .remove(&id)
                        .filter(|c| c.key.as_ref() == Some(&key))
                    {
                        // Key unchanged: return the suspended originals to `originals`
                        // and the cached pair to commands, with no `git show` and no diff
                        // (`update_quick_diff` fast path when the version is unchanged).
                        wb.quick_diffs.originals.insert(id, c);
                        wb.quick_diffs.index_pending.remove(&id);
                        wb.update_quick_diff(id, false, None, window, cx);
                    } else {
                        // Key changed (or no cached key): the old originals are dropped
                        // for good — never used again for marks or for commands.
                        wb.quick_diffs.suspended.remove(&id);
                        wb.quick_diffs.originals.remove(&id);
                        wb.update_quick_diff(id, true, Some(key), window, cx);
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// An edit (or a file finished loading): diff again once edits pause.
    pub(crate) fn schedule_quick_diff(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scm.repository().is_none() {
            return;
        }
        let epoch = self.quick_diffs.bump(id);
        self.quick_diffs.timers.remove(&id);
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(QUICK_DIFF_DELAY).await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.quick_diffs.epochs.get(&id) == Some(&epoch) {
                    // Originals only stay in `originals` while confirmed: if a re-read
                    // dropped them (refresh pending or key changed), this timer's diff
                    // must read git again rather than use pre-stage/pre-commit text.
                    let reread = !wb.quick_diffs.originals.contains_key(&id)
                        || wb.quick_diffs.index_pending.contains(&id);
                    wb.update_quick_diff(id, reread, None, window, cx);
                }
            })
            .await;
        });
        self.quick_diffs.timers.insert(id, task);
    }

    /// Diff `id`'s text with its originals (read first when `reread`), then mark its gutter.
    /// A file outside the repository, still loading or never saved has no marks. With cached
    /// originals and a `DocChanges` already for `version` (and nothing pending), neither
    /// copies nor diffs the text.
    fn update_quick_diff(
        &mut self,
        id: DocId,
        reread: bool,
        key: Option<OriginalKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A diff tab's panes have their own decorations.
        let Some(doc) = self
            .doc(id)
            .filter(|d| d.diff.is_none() && d.pane.is_none())
        else {
            self.quick_diffs.index_pending.remove(&id);
            self.quick_diffs.suspended.remove(&id);
            self.quick_diffs.pending_keys.remove(&id);
            return;
        };
        let view = doc.primary_view().clone();
        let opened = doc.path.clone();
        let path = doc.key.clone().or_else(|| doc.path.clone());
        let (Some(repo), Some(state), Some(path), false) = (
            self.scm.repository().cloned(),
            self.scm.state(),
            path,
            doc.loading,
        ) else {
            doc.for_each_view(cx, |v, cx| {
                // Pre-audit T20-04: preserve inline review `lines` (and other decorations) when
                // clearing quick-diff marks.
                let mut dec = v.decorations().clone();
                dec.marks.clear();
                v.set_decorations(dec, cx);
            });
            self.quick_diffs.index_pending.remove(&id);
            self.quick_diffs.suspended.remove(&id);
            self.quick_diffs.pending_keys.remove(&id);
            self.quick_diffs.originals.remove(&id);
            if self.quick_diffs.changes.remove(&id).is_some() {
                self.quick_diffs.changes_epoch += 1;
            }
            return;
        };
        let has = |kind| state.group(kind).iter().any(|r| r.path == path);
        let (conflicted, staged) = (has(GroupKind::Merge), has(GroupKind::Index));
        let version = view.read(cx).editor().version();
        if !reread
            && !self.quick_diffs.index_pending.contains(&id)
            && self.quick_diffs.originals.contains_key(&id)
            && self
                .quick_diffs
                .changes
                .get(&id)
                .is_some_and(|c| c.version == version)
        {
            return;
        }
        let text = view.read(cx).editor().text();
        let known = if reread {
            None
        } else {
            self.quick_diffs
                .originals
                .get(&id)
                .map(|c| c.originals.clone())
        };
        let read_originals = known.is_none();
        if read_originals {
            // A re-read forgets the live originals up front: while it runs, and if an
            // edit drops its result, nothing can diff against or hand out the originals
            // from before a stage or commit. An edit's timer therefore re-reads too.
            self.quick_diffs.originals.remove(&id);
            self.quick_diffs.original_reads += 1;
        }
        let key = key.or_else(|| {
            self.quick_diffs
                .pending_keys
                .get(&id)
                .filter(|k| k.path == path)
                .cloned()
        });
        // Only a read runs git, so only a read needs the log scope (and the settings behind it).
        let scope = read_originals.then(|| self.git_log_scope());
        let epoch = self.quick_diffs.bump(id);
        let task_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            let opened = opened.unwrap_or_else(|| task_path.clone());
            let originals = known.unwrap_or_else(|| {
                let read = || Originals::read(&repo, &task_path, &opened, conflicted, staged);
                match &scope {
                    Some(scope) => scope.run(read),
                    None => read(),
                }
            });
            let (marks, index, head) = originals.analyse(&text);
            let index_text = originals.index.as_deref().map(std::sync::Arc::<str>::from);
            (originals, marks, index, head, index_text)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (originals, marks, index, head, index_text) = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.quick_diffs.epochs.get(&id) != Some(&epoch) {
                    // Dropped by a newer edit or read: keep `index_pending` set and leave
                    // `originals` untouched so commands and timers still wait for a fresh
                    // read rather than reusing anything from before the change.
                    return;
                }
                if wb.quick_diffs.confirming && wb.quick_diffs.index_pending.contains(&id) {
                    // A newer refresh started while this ran: its `ls-files` answer decides.
                    return;
                }
                if wb.doc(id).is_none() {
                    return;
                }
                let current_path = wb
                    .doc(id)
                    .and_then(|d| d.key.clone().or_else(|| d.path.clone()));
                if current_path.as_ref() != Some(&path) {
                    // Renamed while the read ran: these originals and changes belong to
                    // the old path. Never install or pair them with the new path's text;
                    // read the new path's originals instead.
                    wb.quick_diffs.originals.remove(&id);
                    wb.quick_diffs.suspended.remove(&id);
                    wb.quick_diffs.pending_keys.remove(&id);
                    wb.quick_diffs.index_pending.insert(id);
                    wb.update_quick_diff(id, true, None, window, cx);
                    return;
                }
                wb.quick_diffs.index_pending.remove(&id);
                wb.quick_diffs.suspended.remove(&id);
                if read_originals {
                    wb.quick_diffs
                        .originals
                        .insert(id, CachedOriginal { key, originals });
                }
                wb.quick_diffs.changes.insert(
                    id,
                    std::sync::Arc::new(DocChanges {
                        version,
                        index_text,
                        index,
                        head,
                    }),
                );
                wb.quick_diffs.changes_epoch += 1;
                wb.git_blame_sync(cx);
                // Every view of the document shows the marks.
                if let Some(doc) = wb.doc(id) {
                    doc.for_each_view(cx, |v, cx| {
                        // Pre-audit T20-04 (I3): preserve inline review `lines` across quick-diff updates.
                        v.set_decorations(
                            Decorations {
                                marks: marks.clone(),
                                ..v.decorations().clone()
                            },
                            cx,
                        )
                    });
                }
            })
            .await;
        })
        .detach();
    }
}

#[cfg(test)]
mod line_map_tests {
    use super::*;

    fn change(original: std::ops::Range<u32>, modified: std::ops::Range<u32>) -> diff::LineChange {
        diff::LineChange {
            original,
            modified,
            inner: Vec::new(),
        }
    }

    #[test]
    fn rows_map_back_through_insertions_and_deletions() {
        // Original rows 2..4 became one row (2..3); one row was added at 6 (original 5..5).
        let map = LineMap::new(vec![change(2..4, 2..3), change(5..5, 4..5)]);
        assert_eq!(map.locate(0), Locate::Same(0));
        assert_eq!(map.locate(1), Locate::Same(1));
        assert_eq!(map.locate(2), Locate::Changed);
        assert_eq!(map.locate(3), Locate::Same(4));
        assert_eq!(map.locate(4), Locate::Changed);
        assert_eq!(map.locate(5), Locate::Same(5));
        assert_eq!(map.locate(100), Locate::Same(100));
    }

    #[test]
    fn no_changes_is_the_identity() {
        let map = LineMap::new(Vec::new());
        assert_eq!(map.locate(7), Locate::Same(7));
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    fn quick_diffs(index_text: Option<&str>, with_changes: bool) -> QuickDiffs {
        let mut q = QuickDiffs::default();
        q.changes.insert(
            1,
            std::sync::Arc::new(DocChanges {
                version: 7,
                index_text: index_text.map(std::sync::Arc::from),
                index: with_changes.then(|| LineMap::new(Vec::new())),
                head: None,
            }),
        );
        q
    }

    #[test]
    fn the_index_text_and_changes_come_from_one_diff_of_this_version() {
        let q = quick_diffs(Some("a\n"), true);
        let (text, changes) = q.index_snapshot(1, 7).unwrap();
        assert_eq!((&*text, changes.len()), ("a\n", 0));
        // Another text version: the diff is stale.
        assert!(q.index_snapshot(1, 8).is_none());
        // No index text (untracked, conflicted) or no changes against it.
        assert!(quick_diffs(None, true).index_snapshot(1, 7).is_none());
        assert!(
            quick_diffs(Some("a\n"), false)
                .index_snapshot(1, 7)
                .is_none()
        );
        // Another document, or one whose diff is being read again.
        assert!(q.index_snapshot(2, 7).is_none());
        let mut q = q;
        q.changes.clear();
        assert!(q.index_snapshot(1, 7).is_none());
    }
}
