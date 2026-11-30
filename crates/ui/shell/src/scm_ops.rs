//! What the Source Control view does to the repository, with VS Code's Git extension's
//! prompts: stage, unstage, discard (untracked files go to the Trash, or with
//! `git.discardUntrackedChangesToTrash` off are deleted by `git clean`), and commit with its
//! smart commit and empty commit questions. Git runs on the background executor; its error
//! shows in the status bar and the status is read again after every operation.
use crate::{documents::update_workbench, quick_input::InputPurpose, workbench::Workbench};
use gpui::{Context, PromptLevel, Window};
use nv_scm::{GroupKind, Repository, Resource, ScmError, Status};
use std::path::PathBuf;

/// The trailer of VS Code's discard-everything warnings.
const WORKING_SET_LOST: &str =
    "\n\nThis is IRREVERSIBLE!\nYour current working set will be FOREVER LOST if you proceed.";

fn paths(resources: &[Resource]) -> Vec<PathBuf> {
    resources.iter().map(|r| r.path.clone()).collect()
}

fn base_name(r: &Resource) -> String {
    crate::folder::folder_name(&r.path)
}

fn is_untracked(r: &Resource) -> bool {
    matches!(r.status, Status::Untracked | Status::Ignored)
}

/// VS Code's untracked-files dialog (`getDiscardUntrackedChangesDialogDetails`, GE 646540):
/// the message, its detail and the button. `to_trash` is `git.discardUntrackedChangesToTrash`:
/// off, the files are deleted for good, the message says so and there is no detail.
fn untracked_dialog(untracked: &[Resource], to_trash: bool) -> (String, &'static str, String) {
    if !to_trash {
        let (question, lost, button) = match untracked {
            [one] => (
                format!(
                    "Are you sure you want to DELETE the following untracked file: '{}'?",
                    base_name(one)
                ),
                "This file will be FOREVER LOST if you proceed.",
                "Delete File".to_string(),
            ),
            _ => (
                format!(
                    "Are you sure you want to DELETE the {} untracked files?",
                    untracked.len()
                ),
                "These files will be FOREVER LOST if you proceed.",
                format!("Delete All {} Files", untracked.len()),
            ),
        };
        return (
            format!("{question}\n\nThis is IRREVERSIBLE!\n{lost}"),
            "",
            button,
        );
    }
    if let [one] = untracked {
        (
            format!(
                "Are you sure you want to DELETE the following untracked file: '{}'?",
                base_name(one)
            ),
            "You can restore this file from the Trash.",
            "Move to Trash".into(),
        )
    } else {
        (
            format!(
                "Are you sure you want to DELETE the {} untracked files?",
                untracked.len()
            ),
            "You can restore these files from the Trash.",
            "Move to Trash".into(),
        )
    }
}

/// VS Code's tracked-files dialog: restoring deleted files, else discarding changes.
fn tracked_dialog(tracked: &[Resource]) -> (String, String) {
    let deleted = tracked.iter().all(|r| r.status == Status::Deleted);
    match (deleted, tracked) {
        (true, [one]) => (
            format!("Are you sure you want to restore '{}'?", base_name(one)),
            "Restore File".into(),
        ),
        (true, _) => (
            format!(
                "Are you sure you want to restore ALL {} files?",
                tracked.len()
            ),
            format!("Restore All {} Files", tracked.len()),
        ),
        (false, [one]) => (
            format!(
                "Are you sure you want to discard changes in '{}'?",
                base_name(one)
            ),
            "Discard File".into(),
        ),
        (false, _) => (
            format!(
                "Are you sure you want to discard ALL changes in {} files?{WORKING_SET_LOST}",
                tracked.len()
            ),
            format!("Discard All {} Files", tracked.len()),
        ),
    }
}

/// What runs after a git command that a flow awaits.
pub(crate) type AfterGit = Box<dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

/// What a commit command does besides committing.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CommitMode {
    /// `git commit --amend`.
    pub amend: bool,
    /// `Some(true)`: stage everything first; `Some(false)`: commit what is staged.
    pub all: Option<bool>,
}

impl Workbench {
    /// Run `op` against the open repository on the background executor; then `done` (when
    /// it worked) or its error, and a status refresh either way.
    pub(crate) fn run_git(
        &mut self,
        op: impl FnOnce(&Repository) -> Result<(), ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git_op(None, op, done, window, cx)
    }

    /// [`run_git`](Self::run_git) as a checkout or a commit, which the status bar's sync item
    /// and the publish / sync button wait for.
    pub(crate) fn run_git_op(
        &mut self,
        local: Option<crate::scm_sync::LocalOp>,
        op: impl FnOnce(&Repository) -> Result<(), ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then = |wb: &mut Workbench,
                    result: Result<(), ScmError>,
                    window: &mut Window,
                    cx: &mut Context<Workbench>| match result {
            Ok(()) => done(wb, window, cx),
            Err(err) => wb.present_git_error(err, window, cx),
        };
        if local.is_none() {
            // Stage, unstage, discard and the like: they write the index.
            self.run_git_write(op, then, window, cx)
        } else {
            self.run_git_result(local, op, then, window, cx)
        }
    }

    /// [`run_git_result`](Self::run_git_result) for an operation that writes the repository's
    /// index: `operationInProgress` holds while it runs, so the selected-range commands wait
    /// (the bundle's operation queue covers every operation that is not read only).
    pub(crate) fn run_git_write<T: Send + 'static>(
        &mut self,
        op: impl FnOnce(&Repository) -> Result<T, ScmError> + Send + 'static,
        then: impl FnOnce(&mut Workbench, Result<T, ScmError>, &mut Window, &mut Context<Workbench>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // `run_git_result` does nothing in these cases, and the count would never come down.
        if !self.git_allowed() || self.scm.repository().is_none() {
            return;
        }
        self.scm.writes += 1;
        self.run_git_result(
            None,
            op,
            move |wb, result, window, cx| {
                wb.scm.writes = wb.scm.writes.saturating_sub(1);
                then(wb, result, window, cx)
            },
            window,
            cx,
        )
    }

    /// The one runner of local git operations. With `local` the operation shows the Source
    /// Control view's progress, the autofetch loop waits for it, and operations run one after
    /// the other, as the extension's operation queue runs them (a second one waits for the
    /// first). `then` gets the result, whatever it is; a status refresh follows.
    pub(crate) fn run_git_result<T: Send + 'static>(
        &mut self,
        local: Option<crate::scm_sync::LocalOp>,
        op: impl FnOnce(&Repository) -> Result<T, ScmError> + Send + 'static,
        then: impl FnOnce(&mut Workbench, Result<T, ScmError>, &mut Window, &mut Context<Workbench>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_allowed() {
            return;
        }
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        if local.is_some() {
            if self.scm.local_op.is_some() {
                self.scm.queued_ops.push_back(crate::scm::QueuedOp {
                    local,
                    run: Box::new(move |wb, window, cx| {
                        wb.run_git_result(local, op, then, window, cx)
                    }),
                });
                // A Commit that waits has its message: the input is read-only from now.
                self.scm_input_sync_enabled(cx);
                return;
            }
            self.scm.local_op = local;
            self.scm_input_sync_enabled(cx);
            cx.notify();
        }
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| op(&repo)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if local.is_some() {
                    wb.scm.local_op = None;
                    wb.scm_input_sync_enabled(cx);
                    wb.wake_autofetch();
                }
                then(wb, result, window, cx);
                wb.refresh_scm(window, cx);
                wb.run_queued_git_ops(window, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// The next queued operations, now that none runs. An entry that starts nothing (the
    /// repository went, trust was lost) leaves the next one its turn.
    fn run_queued_git_ops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.scm.local_op.is_none()
            && let Some(next) = self.scm.queued_ops.pop_front()
        {
            (next.run)(self, window, cx);
        }
        self.scm_input_sync_enabled(cx);
    }

    /// A git read that changes nothing: `op` runs off the UI thread and `then` gets the
    /// result. No status refresh follows (nothing in the repository changed), and the
    /// operation is not queued behind the local ones.
    pub(crate) fn run_git_read<T: Send + 'static>(
        &mut self,
        op: impl FnOnce(&Repository) -> Result<T, ScmError> + Send + 'static,
        then: impl FnOnce(&mut Workbench, Result<T, ScmError>, &mut Window, &mut Context<Workbench>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_allowed() {
            return;
        }
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| op(&repo)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                then(wb, result, window, cx);
            })
            .await;
        })
        .detach();
    }

    /// Whether a local operation runs, for a test: `Some` shows what the status item and the
    /// autofetch loop see.
    #[doc(hidden)]
    pub fn local_op_for_test(&self) -> Option<crate::scm_sync::LocalOp> {
        self.scm.local_op
    }

    /// Pretend a local operation runs (`None` ends it), for a test that cannot hold a real one
    /// in flight: the background executor of a test runs it on the thread that waits.
    #[doc(hidden)]
    pub fn hold_local_op_for_test(
        &mut self,
        op: Option<crate::scm_sync::LocalOp>,
        cx: &mut Context<Self>,
    ) {
        self.scm.local_op = op;
        self.scm_input_sync_enabled(cx);
        if op.is_none() {
            self.wake_autofetch();
        }
    }

    /// End the pretended operation as a real one ends: the queued ones run.
    #[doc(hidden)]
    pub fn release_local_op_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.local_op = None;
        self.scm_input_sync_enabled(cx);
        self.wake_autofetch();
        self.run_queued_git_ops(window, cx);
    }

    /// How many local operations wait for the running one.
    #[doc(hidden)]
    pub fn queued_git_ops(&self) -> usize {
        self.scm.queued_ops.len()
    }

    /// The files a command without a row acts on: the selected file when the Changes list
    /// has focus, else the active editor's file, where either is in one of `groups`.
    pub fn scm_targets(&self, groups: &[GroupKind]) -> Vec<Resource> {
        let Some(state) = self.scm.state() else {
            return Vec::new();
        };
        let find = |kind: GroupKind, path: &std::path::Path| {
            state.group(kind).iter().find(|r| r.path == path).cloned()
        };
        if let Some(v) = &self.scm.view
            && v.list_focused
            && let Some((kind, path)) = &v.selected
            && groups.contains(kind)
        {
            return find(*kind, path).into_iter().collect();
        }
        let Some(path) = self
            .active_document()
            .and_then(|d| d.file().map(|p| p.to_path_buf()))
        else {
            return Vec::new();
        };
        groups
            .iter()
            .find_map(|&kind| find(kind, &path))
            .into_iter()
            .collect()
    }

    /// `git.openChange`'s resource: the selected row with the list focused, else the active
    /// editor's file (its working tree change first).
    pub fn scm_change_target(&self) -> Option<(GroupKind, Resource)> {
        let state = self.scm.state()?;
        let find = |kind: GroupKind, path: &std::path::Path| {
            state
                .group(kind)
                .iter()
                .find(|r| r.path == path)
                .map(|r| (kind, r.clone()))
        };
        if let Some(v) = &self.scm.view
            && v.list_focused
            && let Some((kind, path)) = &v.selected
        {
            return find(*kind, path);
        }
        let path = self.active_document()?.file()?.to_path_buf();
        [GroupKind::WorkingTree, GroupKind::Index, GroupKind::Merge]
            .into_iter()
            .find_map(|k| find(k, &path))
    }

    fn scm_group(&self, kind: GroupKind) -> Vec<Resource> {
        self.scm
            .state()
            .map(|s| s.group(kind).to_vec())
            .unwrap_or_default()
    }

    /// `git.stage`: `git add -A` (a deleted file's removal is staged too).
    pub fn stage_resources(
        &mut self,
        resources: Vec<Resource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if resources.is_empty() {
            return;
        }
        let paths = paths(&resources);
        self.run_git(move |r| r.stage(&paths), |_, _, _| {}, window, cx);
    }

    /// `git.unstage`.
    pub fn unstage_resources(
        &mut self,
        resources: Vec<Resource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if resources.is_empty() {
            return;
        }
        let paths = paths(&resources);
        self.run_git(move |r| r.unstage(&paths), |_, _, _| {}, window, cx);
    }

    /// `git.clean`: confirm like VS Code, then give tracked files their staged text back
    /// and move untracked ones to the Trash.
    pub fn discard_resources(
        &mut self,
        resources: Vec<Resource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.discard_resources_then(resources, None, window, cx)
    }

    /// [`discard_resources`](Self::discard_resources), then `then` once the files are
    /// discarded, or at once when nothing is or the question is cancelled (`_cleanAll`
    /// returns either way); not after a failed discard (its error ends the command).
    fn discard_resources_then(
        &mut self,
        resources: Vec<Resource>,
        then: Option<AfterGit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if resources.is_empty() {
            if let Some(then) = then {
                then(self, window, cx);
            }
            return;
        }
        let (untracked, tracked): (Vec<Resource>, Vec<Resource>) =
            resources.iter().cloned().partition(is_untracked);
        let to_trash = self.git_settings().discard_untracked_changes_to_trash;
        let (message, detail, buttons): (String, Option<&str>, Vec<String>) =
            match (untracked.is_empty(), tracked.is_empty()) {
                (true, _) => {
                    let (message, button) = tracked_dialog(&tracked);
                    (message, None, vec![button])
                }
                (false, true) => {
                    let (message, detail, button) = untracked_dialog(&untracked, to_trash);
                    (
                        message,
                        Some(detail).filter(|d| !d.is_empty()),
                        vec![button],
                    )
                }
                (false, false) => {
                    let (message, detail, _) = untracked_dialog(&untracked, to_trash);
                    let question = match tracked.as_slice() {
                        [one] => format!(
                            "Are you sure you want to discard changes in '{}'?",
                            base_name(one)
                        ),
                        _ => format!(
                            "Are you sure you want to discard ALL changes in {} files?",
                            tracked.len()
                        ),
                    };
                    let only_tracked = match tracked.len() {
                        1 => "Discard 1 Tracked File".to_string(),
                        n => format!("Discard All {n} Tracked Files"),
                    };
                    (
                        format!("{message} {detail}\n\n{question}{WORKING_SET_LOST}"),
                        None,
                        vec![
                            only_tracked,
                            format!("Discard All {} Files", resources.len()),
                        ],
                    )
                }
            };
        let mut labels: Vec<&str> = buttons.iter().map(String::as_str).collect();
        labels.push("Cancel");
        let answer = window.prompt(PromptLevel::Warning, &message, detail, &labels, cx);
        let mixed = buttons.len() == 2;
        cx.spawn_in(window, async move |this, cx| {
            let (tracked, untracked) = match answer.await {
                Ok(0) if mixed => (tracked, Vec::new()),
                Ok(0) => (tracked, untracked),
                Ok(1) if mixed => (tracked, untracked),
                _ => {
                    if let Some(then) = then {
                        update_workbench(&this, cx, |wb, window, cx| then(wb, window, cx)).await;
                    }
                    return;
                }
            };
            update_workbench(&this, cx, |wb, window, cx| {
                wb.discard_confirmed(tracked, untracked, then, window, cx)
            })
            .await;
        })
        .detach();
    }

    fn discard_confirmed(
        &mut self,
        tracked: Vec<Resource>,
        untracked: Vec<Resource>,
        then: Option<AfterGit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.scm.repository().map(|r| r.root().to_path_buf()) else {
            return;
        };
        // `_clean` (GE 524859) reads the setting again: off, `git clean -f -q` deletes the
        // untracked files for good, before the tracked ones are checked out.
        if !self.git_settings().discard_untracked_changes_to_trash {
            let resources: Vec<Resource> = untracked.into_iter().chain(tracked).collect();
            let then = move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<_>| {
                if let Some(then) = then {
                    then(wb, window, cx)
                }
            };
            return self.run_git(move |r| r.clean(&resources), then, window, cx);
        }
        self.run_git(
            move |r| r.clean(&tracked),
            move |wb, window, cx| {
                let failed: Vec<Resource> = untracked
                    .into_iter()
                    .filter(|u| {
                        nv_workspace::move_to_trash(&u.path, &root)
                            .inspect_err(|err| tracing::info!(%err, "not moved to the Trash"))
                            .is_err()
                    })
                    .collect();
                if !failed.is_empty() {
                    wb.delete_after_trash_failed(failed, then, window, cx);
                } else if let Some(then) = then {
                    then(wb, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// The Trash refused some files: offer to delete them for good (`git clean`).
    fn delete_after_trash_failed(
        &mut self,
        failed: Vec<Resource>,
        then: Option<AfterGit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = match failed.len() {
            1 => "Delete File".to_string(),
            n => format!("Delete All {n} Files"),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Failed to delete using the Trash. Do you want to permanently delete instead?",
            None,
            &[button.as_str(), "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await == Ok(0);
            update_workbench(&this, cx, |wb, window, cx| {
                let then = move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<_>| {
                    if let Some(then) = then {
                        then(wb, window, cx)
                    }
                };
                if confirmed {
                    wb.run_git(move |r| r.clean(&failed), then, window, cx)
                } else {
                    then(wb, window, cx)
                }
            })
            .await;
        })
        .detach();
    }

    /// `git.commit` (and `scm.acceptInput`, Cmd+Enter in the input): VS Code's
    /// `smartCommit`. With nothing staged it offers to commit every change; with nothing to
    /// commit, an empty commit; without a message it asks for one.
    pub fn commit_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_with(CommitMode::default(), window, cx)
    }

    /// `git.commitAmend`, `git.commitStagedAmend` and `git.commitAllAmend`.
    pub fn commit_amend(&mut self, all: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_with(CommitMode { amend: true, all }, window, cx)
    }

    fn commit_with(&mut self, mode: CommitMode, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.unsaved_before_commit(cx);
        if unsaved.is_empty() {
            return self.commit_scm_saved(mode, window, cx);
        }
        // VS Code's `smartCommit` (git extension, `promptToSaveFilesBeforeCommit`).
        let message = match unsaved.as_slice() {
            [(_, name, _)] => format!(
                "The following file has unsaved changes which won't be included in the commit if you proceed: {name}.\n\nWould you like to save it before committing?"
            ),
            many => format!(
                "There are {} unsaved files.\n\nWould you like to save them before committing?",
                many.len()
            ),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            None,
            &["Save All & Commit Changes", "Commit Changes", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            match answer.await {
                // Save them, put the staged ones' new text in the index, and commit.
                Ok(0) => {
                    let saved = update_workbench(&this, cx, move |wb, window, cx| {
                        let saves: Vec<_> = unsaved
                            .iter()
                            .map(|(id, _, _)| wb.save_document(*id, false, window, cx))
                            .collect();
                        let staged: Vec<PathBuf> = unsaved
                            .into_iter()
                            .filter(|(_, _, staged)| *staged)
                            .filter_map(|(id, _, _)| wb.doc(id)?.path.clone())
                            .collect();
                        (saves, staged)
                    })
                    .await;
                    let Some((saves, staged)) = saved else { return };
                    for save in saves {
                        save.await;
                    }
                    update_workbench(&this, cx, move |wb, window, cx| {
                        wb.restage_then_commit(staged, mode, window, cx)
                    })
                    .await;
                }
                Ok(1) => {
                    update_workbench(&this, cx, move |wb, window, cx| {
                        wb.commit_scm_saved(mode, window, cx)
                    })
                    .await;
                }
                _ => {}
            };
        })
        .detach();
    }

    /// The documents `git.promptToSaveFilesBeforeCommit` asks about: unsaved ones under the
    /// repository (not untitled), only the staged ones when the setting says `staged` or
    /// something is staged. Each with its name and whether it is staged.
    fn unsaved_before_commit(
        &self,
        cx: &gpui::App,
    ) -> Vec<(crate::documents::DocId, String, bool)> {
        let setting = self
            .settings
            .settings()
            .git
            .prompt_to_save_files_before_commit;
        self.unsaved_in_repo(setting, cx)
    }

    /// [`unsaved_before_commit`](Self::unsaved_before_commit) for the setting `setting` (the
    /// stash has its own).
    pub(crate) fn unsaved_in_repo(
        &self,
        setting: nv_settings::PromptToSave,
        cx: &gpui::App,
    ) -> Vec<(crate::documents::DocId, String, bool)> {
        let (Some(repo), Some(state)) = (self.scm.repository(), self.scm.state()) else {
            return Vec::new();
        };
        if setting == nv_settings::PromptToSave::Never {
            return Vec::new();
        }
        let only_staged = setting == nv_settings::PromptToSave::Staged || !state.index.is_empty();
        self.documents
            .iter()
            .filter(|d| !d.new_file && d.is_dirty(cx))
            .filter_map(|d| {
                let path = d.path.as_deref()?;
                path.starts_with(repo.root()).then_some(())?;
                let staged = state.index.iter().any(|r| r.path == path);
                (staged || !only_staged).then(|| (d.id, d.file_name(), staged))
            })
            .collect()
    }

    /// Stage the saved files that were staged (their new text), read the status again, and
    /// commit.
    fn restage_then_commit(
        &mut self,
        staged: Vec<PathBuf>,
        mode: CommitMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| {
                if !staged.is_empty() {
                    repo.stage(&staged)?;
                }
                repo.state()
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| match result {
                Ok(new) => {
                    if let crate::scm::ScmStatus::Open { state, .. } = &mut wb.scm.status {
                        *state = new;
                    }
                    wb.commit_scm_saved(mode, window, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            })
            .await;
        })
        .detach();
    }

    /// [`commit_scm`](Self::commit_scm) once the unsaved files are dealt with.
    fn commit_scm_saved(&mut self, mode: CommitMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.scm.state() else {
            return;
        };
        if mode.amend {
            return self.amend_saved(mode.all, window, cx);
        }
        let (no_index, no_working) = (state.index.is_empty(), state.working_tree.is_empty());
        if no_working || !no_index {
            self.commit_checked(false, window, cx);
            return;
        }
        // The settings, or this session's Always / Never.
        let git = &self.settings.settings().git;
        if git.enable_smart_commit || self.scm.smart_commit == Some(true) {
            return self.commit_checked(true, window, cx);
        }
        if !git.suggest_smart_commit || self.scm.smart_commit == Some(false) {
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "There are no staged changes to commit.\n\nWould you like to stage all your changes and commit them directly?",
            None,
            &["Yes", "Always", "Never", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            update_workbench(&this, cx, |wb, window, cx| match answer {
                Ok(0) => wb.commit_checked(true, window, cx),
                // `git.enableSmartCommit` / `git.suggestSmartCommit`, for this session.
                Ok(1) => {
                    wb.scm.smart_commit = Some(true);
                    wb.commit_checked(true, window, cx);
                }
                Ok(2) => wb.scm.smart_commit = Some(false),
                _ => {}
            })
            .await;
        })
        .detach();
    }

    /// `smartCommit` with `amend`: no staging question and no empty commit; the message is the
    /// input's text, else the commit's own (`--no-edit`). `all` (`commitAllAmend`) stages
    /// every change first; without it, `git.enableSmartCommit` does when nothing is staged.
    fn amend_saved(&mut self, all: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.scm.state() else {
            return;
        };
        let git = &self.settings.settings().git;
        let smart = git.enable_smart_commit || self.scm.smart_commit == Some(true);
        let all = all.unwrap_or(smart && state.index.is_empty());
        let paths: Vec<PathBuf> = if all {
            state.working_tree.iter().map(|r| r.path.clone()).collect()
        } else {
            Vec::new()
        };
        let text = self.scm_input_text(cx);
        let message = (!text.trim().is_empty()).then_some(text);
        let require_user_config = self.git_settings().require_git_user_config;
        self.run_git_result(
            Some(crate::scm_sync::LocalOp::Commit),
            move |r| {
                if !paths.is_empty() {
                    r.stage(&paths)?;
                }
                r.amend(message.as_deref(), false, false, require_user_config)?;
                // `commitOperationCleanup`: with a message, the input takes the template.
                Ok(message.is_some().then(|| r.input_template()))
            },
            Self::commit_cleanup(self.scm.generation),
            window,
            cx,
        );
    }

    /// Nothing to commit (`all` or not): offer an empty commit, unless a merge is being
    /// concluded.
    fn commit_checked(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.scm.state() else {
            return;
        };
        let nothing = state.index.is_empty() && (state.working_tree.is_empty() || !all);
        if !nothing || state.merge_in_progress {
            self.commit_message(all, false, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            "There are no changes to commit.",
            None,
            &["Create Empty Commit", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            update_workbench(&this, cx, |wb, window, cx| {
                wb.commit_message(false, true, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// The message: the input's text, else asked for in the quick input (VS Code with
    /// `git.useEditorAsCommitInput` off).
    fn commit_message(
        &mut self,
        all: bool,
        empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.scm_input_text(cx);
        if !text.trim().is_empty() {
            self.run_commit(text, all, empty, window, cx);
            return;
        }
        let name = self
            .scm
            .state()
            .map(|s| s.head.short_name())
            .unwrap_or_default();
        let placeholder = if name.is_empty() {
            "Commit message".to_string()
        } else {
            format!("Message (commit on \"{name}\")")
        };
        self.show_input_box(
            &placeholder,
            "Please provide a commit message",
            InputPurpose::CommitMessage { all, empty },
            window,
            cx,
        );
    }

    /// Commit `message`; `all` also stages untracked files first (`git.smartCommitChanges`:
    /// `all`). The input then takes the template (`commitOperationCleanup`).
    pub(crate) fn run_commit(
        &mut self,
        message: String,
        all: bool,
        empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if message.trim().is_empty() {
            return;
        }
        let untracked: Vec<PathBuf> = if all {
            self.scm_group(GroupKind::WorkingTree)
                .into_iter()
                .filter(is_untracked)
                .map(|r| r.path)
                .collect()
        } else {
            Vec::new()
        };
        let require_user_config = self.git_settings().require_git_user_config;
        self.run_git_result(
            Some(crate::scm_sync::LocalOp::Commit),
            move |r| {
                if !untracked.is_empty() {
                    r.stage(&untracked)?;
                }
                if empty {
                    r.commit_empty(&message, require_user_config)?;
                } else {
                    r.commit(&message, all, require_user_config)?;
                }
                // `commitOperationCleanup`: the template, now (the status updates read it
                // again only when its files changed).
                Ok(Some(r.input_template()))
            },
            Self::commit_cleanup(self.scm.generation),
            window,
            cx,
        );
    }

    /// Run a commit's cleanup as a commit started at `generation` would, with the template
    /// it read (for tests).
    #[doc(hidden)]
    pub fn commit_cleanup_for_test(
        &mut self,
        generation: u64,
        template: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::commit_cleanup(generation)(self, Ok(template), window, cx)
    }

    /// The repository generation (for tests: a commit started now carries it).
    #[doc(hidden)]
    pub fn scm_generation_for_test(&self) -> u64 {
        self.scm.generation
    }

    /// After a commit: `commitOperationCleanup` sets the input to the template when the
    /// commit had a message (`setValue(template, false)`: the message stays in the history).
    /// It is the cleanup of the repository the commit started in (`generation`): when the
    /// folder changed or trust was lost before it finished, the input and history shown now
    /// are another repository's, and it leaves them alone (as Undo Last Commit does).
    fn commit_cleanup(
        generation: u64,
    ) -> impl FnOnce(&mut Self, Result<Option<String>, ScmError>, &mut Window, &mut Context<Self>)
    + 'static {
        move |wb, result, window, cx| match result {
            Ok(_) if wb.scm.generation != generation => {}
            Ok(Some(template)) => {
                wb.scm_input_set_value(&template, false, crate::scm_input::SetReason::Other, cx);
                // The status after the commit reads the same template: nothing to apply. A
                // read started before the commit (a merge message since committed) is dropped.
                wb.scm.input.template = template;
                wb.scm.input.template_task = None;
                wb.scm.input.template_generation += 1;
            }
            Ok(None) => {}
            Err(err) => wb.present_git_error(err, window, cx),
        }
    }

    /// `git.stageAll` and friends: every file in `kind`.
    pub fn stage_group(&mut self, kind: GroupKind, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.scm_group(kind);
        self.stage_resources(files, window, cx);
    }

    pub fn unstage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.scm_group(GroupKind::Index);
        self.unstage_resources(files, window, cx);
    }

    pub fn discard_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.scm_group(GroupKind::WorkingTree);
        self.discard_resources(files, window, cx);
    }

    /// `cleanAll` as the checkout picker's Force Checkout awaits it: `then` follows.
    pub(crate) fn discard_all_then(
        &mut self,
        then: AfterGit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = self.scm_group(GroupKind::WorkingTree);
        self.discard_resources_then(files, Some(then), window, cx);
    }

    /// `git.openFile`: the file itself, not its changes.
    pub fn open_scm_files(
        &mut self,
        resources: Vec<Resource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for r in resources.into_iter().filter(|r| r.path.is_file()) {
            self.open_path(r.path, window, cx);
        }
    }
}
