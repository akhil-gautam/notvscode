//! The open folder's Git repository, the way VS Code's built-in Git extension keeps one: found
//! when the folder opens, its `git status` read again after file changes, window focus and
//! each git operation, all on the background executor. The status bar's branch item and the
//! Source Control badge read it; [`crate::scm_view`] draws it.
use crate::{
    documents::update_workbench, globals::AppHandler, search_view::SidebarView,
    workbench::Workbench,
};
use gpui::{Context, Focusable, Window};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_icons::Icon;
use nv_scm::{BranchInfo, Remote, RepoState, Repository, ScmError};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

/// What the Source Control view shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ScmStatus {
    /// No folder is open (`view.workbench.scm.empty`).
    #[default]
    NoFolder,
    /// Looking for the folder's repository (`view.workbench.scm.scanFolderForRepositories`).
    Scanning,
    /// The folder is not in a repository (`view.workbench.scm.folder`).
    NoRepository,
    /// The folder is inside a repository further up, which VS Code opens only when asked
    /// (`git.openRepositoryInParentFolders`: `prompt`, `view.workbench.scm.repositoryInParentFolders`).
    ParentRepository(Repository),
    /// There is no `git` on `PATH` (`view.workbench.scm.missing.mac`).
    GitMissing,
    /// The window is not trusted: no `git` runs (a repository's own configuration can run
    /// programs), and the view says so (`view.workbench.scm.untrusted`, nls 21101).
    Restricted,
    /// The repository and its last status.
    Open { repo: Repository, state: RepoState },
}

/// What a queued local operation runs when its turn comes.
pub(crate) type QueuedRun = Box<
    dyn FnOnce(
        &mut crate::workbench::Workbench,
        &mut gpui::Window,
        &mut gpui::Context<crate::workbench::Workbench>,
    ),
>;

/// A local operation that waits its turn, and which one it is.
pub(crate) struct QueuedOp {
    pub(crate) local: Option<crate::scm_sync::LocalOp>,
    pub(crate) run: QueuedRun,
}

#[derive(Default)]
pub struct Scm {
    pub status: ScmStatus,
    /// Bumped when the folder changes, so a discovery or status that finishes for an older
    /// folder is dropped.
    pub(crate) generation: u64,
    /// A `git status` is running; `refresh_again` asks for another one when it ends.
    refreshing: bool,
    refresh_again: bool,
    /// A second look for the repository is running (see `rediscover_repository`).
    rediscovering: bool,
    /// The Changes view's widgets, made when the view first shows.
    pub view: Option<crate::scm_view::ScmView>,
    /// The smart commit question's "Always" (`Some(true)`) or "Never" (`Some(false)`)
    /// answer, kept for the session (VS Code writes `git.enableSmartCommit` /
    /// `git.suggestSmartCommit`).
    pub smart_commit: Option<bool>,
    /// A non-modal question about a git operation, waiting for one of its buttons.
    pub(crate) question: Option<crate::git_remote::Question>,
    /// The network operation in flight (one at a time).
    pub(crate) remote_op: Option<crate::git_remote::RemoteOp>,
    /// Network operations asked while `remote_op` runs, in order (C3 M-5).
    pub(crate) queued_remote: std::collections::VecDeque<crate::git_remote::QueuedRemote>,
    /// Clones asked while `clone_op` runs, in order.
    pub(crate) queued_clones: std::collections::VecDeque<crate::git_clone::QueuedClone>,
    /// The clone in flight (one at a time); it has no repository, so it is not a remote op.
    pub(crate) clone_op: Option<crate::git_clone::CloneOp>,
    /// The checked-out branch and its upstream, and the remotes, from the last refresh (the
    /// sync item and the publish / sync button read them).
    pub branch: Option<BranchInfo>,
    pub remotes: Vec<Remote>,
    /// A checkout or commit the window started and is waiting for.
    pub(crate) local_op: Option<crate::scm_sync::LocalOp>,
    /// Index-writing operations the window runs (stage, unstage, discard, the selected-range
    /// commands): they make `operationInProgress` true while they run.
    pub(crate) writes: u32,
    /// How many status refreshes started (a repository was open).
    pub(crate) refreshes: u64,
    /// Local operations waiting for the one in `local_op` (the extension's operation queue).
    pub(crate) queued_ops: std::collections::VecDeque<QueuedOp>,
    /// The autofetch loop, while `git.autofetch` is on.
    pub(crate) autofetch: Option<crate::git_autofetch::AutofetchRun>,
    /// An authentication failure stopped autofetch; only a change of `git.autofetch` itself
    /// starts it again (`AutoFetcher.disable`, `onConfiguration`).
    pub(crate) autofetch_auth_stopped: bool,
    /// `git.autofetch` as the last settings left it.
    pub(crate) autofetch_seen: Option<nv_scm::Autofetch>,
    /// How many times the autofetch loop looked at the window and the repository.
    pub(crate) autofetch_steps: usize,
    /// Wakes the autofetch loop that waits for focus or for an operation to end.
    pub(crate) autofetch_wake: Option<futures::channel::oneshot::Sender<()>>,
    /// The commit input's value, history and checks.
    pub(crate) input: crate::scm_input::ScmInputState,
    /// The system git config the template reads stamp, asked once per repository open
    /// (by root): kept here, not with a read, so a read replaced before it lands does not
    /// ask again.
    pub(crate) system_config: Option<(PathBuf, nv_scm::input::SystemConfig)>,
    /// The first-good-operation question was reached this session (the bundle's `once`).
    pub(crate) autofetch_asked: bool,
    pub(crate) sync: std::cell::RefCell<crate::scm_sync::SyncCache>,
    /// Cancelled when the window goes: a git read that talks to a remote (`ls-remote`) ends
    /// with it, as the remote operations do (G2F1 M-5).
    pub(crate) window_cancel: nv_process::CancelToken,
    /// Bumped whenever the status is replaced, so what is derived from it (the tab
    /// decorations) is recomputed then and only then.
    revision: u64,
}

impl Drop for Scm {
    fn drop(&mut self) {
        self.window_cancel.cancel();
    }
}

impl Scm {
    /// A value that changes whenever the folder or the repository's status does.
    pub(crate) fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn stamp(&self) -> u64 {
        self.generation
            .wrapping_mul(1_000_003)
            .wrapping_add(self.revision)
    }

    pub fn repository(&self) -> Option<&Repository> {
        match &self.status {
            ScmStatus::Open { repo, .. } => Some(repo),
            _ => None,
        }
    }

    pub fn state(&self) -> Option<&RepoState> {
        match &self.status {
            ScmStatus::Open { state, .. } => Some(state),
            _ => None,
        }
    }
}

/// The activity bar badge text (`CompositeBarActionViewItem`): the count, or thousands as
/// `1K` / `1K+`.
pub fn badge_text(count: usize) -> String {
    if count <= 999 {
        return count.to_string();
    }
    let thousands = count as f64 / 1000.;
    let floor = thousands.floor();
    if thousands > floor {
        format!("{floor}K+")
    } else {
        format!("{floor}K")
    }
}

/// What looking for the folder's repository found.
enum Discovered {
    Status(ScmStatus),
    /// A repository whose status git could not read (a corrupt index, a lock): it is kept,
    /// with its last status, and the error shown.
    Unreadable(Repository, ScmError),
}

fn discover(folder: &Path) -> Result<Discovered, ScmError> {
    let Some(repo) = Repository::discover(folder)? else {
        return Ok(Discovered::Status(ScmStatus::NoRepository));
    };
    nv_scm::cached_git_version();
    if repo.is_parent_of(folder) {
        return Ok(Discovered::Status(ScmStatus::ParentRepository(repo)));
    }
    Ok(match repo.state() {
        Ok(state) => Discovered::Status(ScmStatus::Open { repo, state }),
        Err(err) => Discovered::Unreadable(repo, err),
    })
}

impl Workbench {
    /// Put what discovery found in place. A repository that is still there keeps the status
    /// it had when it cannot be read, and so does one the user opened from a parent folder;
    /// only a repository that is really gone is dropped.
    fn apply_discovery(
        &mut self,
        result: Result<Discovered, ScmError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = std::mem::take(&mut self.scm.status);
        let open_root = match &previous {
            ScmStatus::Open { repo, .. } => Some(repo.root().to_path_buf()),
            _ => None,
        };
        let mut refresh = false;
        self.scm.status = match result {
            Ok(Discovered::Status(ScmStatus::ParentRepository(repo)))
                if open_root.as_deref() == Some(repo.root()) =>
            {
                refresh = true;
                previous
            }
            Ok(Discovered::Status(status)) => status,
            Ok(Discovered::Unreadable(repo, err)) => {
                tracing::warn!(%err, "the repository's status cannot be read");
                self.show_error(err.to_string());
                match previous {
                    ScmStatus::Open { repo: kept, state } if kept.root() == repo.root() => {
                        ScmStatus::Open { repo: kept, state }
                    }
                    _ => ScmStatus::Open {
                        repo,
                        state: RepoState::default(),
                    },
                }
            }
            Err(ScmError::GitMissing) => ScmStatus::GitMissing,
            // git could not even look (a transient failure): keep what is shown.
            Err(err) => {
                tracing::warn!(%err, "the folder's repository cannot be read");
                self.show_error(err.to_string());
                match previous {
                    ScmStatus::Scanning => ScmStatus::NoRepository,
                    other => other,
                }
            }
        };
        self.scm.touch();
        if !matches!(self.scm.status, ScmStatus::Open { .. }) {
            self.scm.branch = None;
            self.scm.remotes.clear();
        } else if !refresh {
            self.load_branch_info(window, cx);
        }
        self.autofetch_sync(window, cx);
        self.sync_scm_input(cx);
        self.refresh_quick_diffs(window, cx);
        self.refresh_diffs(window, cx);
        if refresh {
            self.refresh_scm(window, cx);
        }
        cx.notify();
    }

    /// Read the branch and the remotes of a repository that was just found (a refresh reads
    /// them with the status).
    fn load_branch_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let generation = self.scm.generation;
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| (repo.branch_info().ok(), repo.remotes().unwrap_or_default()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (branch, remotes) = task.await;
            update_workbench(&this, cx, |wb, _, cx| {
                if wb.scm.generation != generation {
                    return;
                }
                wb.scm.branch = branch;
                wb.scm.remotes = remotes;
                wb.scm.touch();
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// What belongs to the repository that is going: the operations waiting for it (they
    /// must not reach the next repository).
    fn forget_repository_state(&mut self) {
        self.scm.queued_ops.clear();
        self.scm.queued_remote.clear();
        self.scm.system_config = None;
    }

    /// The folder changed: find its repository on a background thread.
    pub(crate) fn discover_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.generation += 1;
        self.forget_repository_state();
        self.scm_input_sync_enabled(cx);
        self.scm.refreshing = false;
        self.scm.refresh_again = false;
        let Some(folder) = self.folder.clone() else {
            self.scm.status = ScmStatus::NoFolder;
            self.scm.touch();
            return;
        };
        if !self.is_workspace_trusted() {
            self.restrict_scm(window, cx);
            return;
        }
        self.scm.status = ScmStatus::Scanning;
        self.scm.touch();
        self.scm.rediscovering = false;
        let generation = self.scm.generation;
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| discover(&folder)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.scm.generation != generation {
                    return;
                }
                wb.apply_discovery(result, window, cx);
            })
            .await;
        })
        .detach();
    }

    /// Workspace Trust is missing: forget the repository, drop what a running discovery or
    /// status read finds, and stop showing git's data.
    pub(crate) fn restrict_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.generation += 1;
        self.forget_repository_state();
        self.scm.refreshing = false;
        self.scm.refresh_again = false;
        self.scm.rediscovering = false;
        if self.folder.is_none() {
            self.scm.status = ScmStatus::NoFolder;
            self.scm.touch();
        } else {
            self.scm.status = ScmStatus::Restricted;
            self.scm.touch();
        }
        self.sync_scm_input(cx);
        self.refresh_quick_diffs(window, cx);
        self.refresh_diffs(window, cx);
        cx.notify();
    }

    /// Look for the folder's repository again, keeping what is shown while it runs: after a
    /// failed `git status`, a change under a `.git` folder while there is no repository (a
    /// `git init` or `git clone` in the terminal), and on window focus (VS Code's
    /// `onPossibleGitRepositoryChange`). Only one runs at a time.
    pub(crate) fn rediscover_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scm.rediscovering || !self.is_workspace_trusted() {
            return;
        }
        let Some(folder) = self.folder.clone() else {
            return;
        };
        self.scm.rediscovering = true;
        let generation = self.scm.generation;
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| discover(&folder)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.scm.generation != generation {
                    return;
                }
                wb.scm.rediscovering = false;
                wb.apply_discovery(result, window, cx);
            })
            .await;
        })
        .detach();
    }

    /// Files changed on disk: read the status again, or, with no repository open, look for
    /// one when something under a `.git` folder changed.
    pub(crate) fn scm_files_changed(
        &mut self,
        paths: &[PathBuf],
        rescan: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scm.repository().is_some() {
            self.refresh_scm(window, cx);
        } else if rescan
            || paths
                .iter()
                .any(|p| p.components().any(|c| c.as_os_str() == ".git"))
        {
            self.rediscover_repository(window, cx);
        }
    }

    /// How many status refreshes started, for tests.
    #[doc(hidden)]
    pub fn scm_refreshes(&self) -> u64 {
        self.scm.refreshes
    }

    /// Whether a status read is running now. For tests.
    #[doc(hidden)]
    pub fn scm_refreshing_for_test(&self) -> bool {
        self.scm.refreshing
    }

    /// `git.refresh`, and after file changes, window focus and each git operation: read the
    /// open repository's status again. A refresh asked for while one runs runs after it.
    /// Without an open repository, look for one again (it may have been made since).
    pub fn refresh_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            if matches!(
                self.scm.status,
                ScmStatus::NoRepository | ScmStatus::ParentRepository(_) | ScmStatus::GitMissing
            ) {
                self.rediscover_repository(window, cx);
            }
            return;
        };
        self.scm.refreshes += 1;
        if self.scm.refreshing {
            self.scm.refresh_again = true;
            // Git may have changed again since the running refresh confirmed the open files.
            self.begin_quick_diff_status_refresh();
            return;
        }
        self.scm.refreshing = true;
        // From status refresh start until quick diff confirms each file unchanged or re-reads
        // it, index-based commands and format-on-save must not use the pre-refresh index text:
        // a git write (e.g. a first stage range) already replaced the index before this status
        // even started reading. Blame keeps its cached `changes` meanwhile.
        self.begin_quick_diff_status_refresh();
        let generation = self.scm.generation;
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| -> Result<_, ScmError> {
                let state = repo.state()?;
                // The sync item reads these: with the status, never a second hop.
                Ok((
                    state,
                    repo.branch_info().ok(),
                    repo.remotes().unwrap_or_default(),
                ))
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.scm.generation != generation {
                    // Another discovery / restriction owns the repo state; make sure the
                    // pending index originals we marked above are resolved or cleared.
                    wb.refresh_quick_diffs(window, cx);
                    return;
                }
                wb.scm.refreshing = false;
                match result {
                    Ok((new, branch, remotes)) => {
                        if let ScmStatus::Open { state, .. } = &mut wb.scm.status {
                            *state = new;
                        }
                        wb.scm.branch = branch;
                        wb.scm.remotes = remotes;
                    }
                    // The repository may have gone (`.git` deleted, the folder moved), or git
                    // failed once: look again, keeping it unless it is really gone. Still
                    // resolve quick diff's pending index originals (from live `ls-files` /
                    // `git show` or cleared if no repo), in case rediscovery is not started.
                    Err(err) => {
                        tracing::info!(%err, "git status failed; finding the repository again");
                        wb.refresh_quick_diffs(window, cx);
                        wb.rediscover_repository(window, cx);
                        return;
                    }
                }
                wb.scm.touch();
                wb.timeline_status_landed(cx);
                wb.autofetch_sync(window, cx);
                if std::mem::take(&mut wb.scm.refresh_again) {
                    wb.refresh_scm(window, cx);
                }
                wb.sync_scm_input(cx);
                wb.refresh_quick_diffs(window, cx);
                wb.refresh_diffs(window, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// `git.init`: make the open folder a repository. Only when it is in none: with a
    /// repository above it, VS Code asks which folder to use rather than nest one silently.
    pub fn init_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        if self.scm.status != ScmStatus::NoRepository || !self.is_workspace_trusted() {
            return;
        }
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| Repository::init(&folder)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if let Err(err) = result {
                    wb.present_git_error(err, window, cx);
                }
                wb.discover_repository(window, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// `git.openRepositoriesInParentFolders`: open the repository found above the folder.
    pub fn open_parent_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ScmStatus::ParentRepository(repo) = &self.scm.status else {
            return;
        };
        if !self.is_workspace_trusted() {
            return;
        }
        self.scm.status = ScmStatus::Open {
            repo: repo.clone(),
            state: RepoState::default(),
        };
        self.scm.touch();
        self.refresh_scm(window, cx);
        cx.notify();
    }

    /// `workbench.view.scm` (Ctrl+Shift+G): show the Source Control view and focus its
    /// commit input (with a repository open).
    pub fn show_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::Scm;
        self.ensure_scm_view(window, cx);
        if self.scm.repository().is_some()
            && let Some(v) = &self.scm.view
        {
            window.focus(&v.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The status bar's checkout item (`CheckoutStatusBar`): its icon and `headLabel`, with a
    /// repository open.
    pub fn scm_branch(&self) -> Option<(Icon, String)> {
        let state = self.scm.state()?;
        let label = state.head_label();
        if label.is_empty() {
            return None;
        }
        let icon = if state.head.name.is_none() {
            Icon::GitCommit
        } else if state.merge_in_progress {
            Icon::GitBranchConflicts
        } else if !state.index.is_empty() {
            Icon::GitBranchStagedChanges
        } else if !state.working_tree.is_empty() {
            Icon::GitBranchChanges
        } else {
            Icon::GitBranch
        };
        Some((icon, label))
    }

    /// The Source Control badge's count (`scm.countBadge`: `all`); 0 shows none.
    pub fn scm_badge(&self) -> usize {
        self.scm.state().map_or(0, RepoState::count)
    }

    pub(crate) fn write_scm_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        // The Changes view is always registered (its `.active` key), so Ctrl+Shift+G works.
        ctx.set_bool("workbench.scm.active", true);
        // The commit input's scoped key: set while it has focus.
        let input = self.scm.view.as_ref().is_some_and(|v| v.input_focused);
        ctx.set_bool("scmRepository", input && self.scm.repository().is_some());
        // The git extension's palette conditions (`config.git.enabled && !git.missing &&
        // gitOpenRepositoryCount != 0`, and `git.allowForcePush` for the force variants).
        let setting = |key: &str, default: bool| {
            self.settings
                .value(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(default)
        };
        ctx.set_bool("config.git.enabled", setting("git.enabled", true));
        // The Source Control title menu's rows (`scmProvider == git`, `gitState == idle`).
        ctx.set(
            "scmProvider",
            if self.scm.repository().is_some() {
                "git"
            } else {
                ""
            },
        );
        ctx.set(
            "gitState",
            if self.scm_progress_shown() {
                "running"
            } else {
                "idle"
            },
        );
        ctx.set_bool(
            "config.git.allowForcePush",
            setting("git.allowForcePush", false),
        );
        ctx.set_bool(
            "git.missing",
            matches!(self.scm.status, ScmStatus::GitMissing),
        );
        let state = self.scm.state();
        ctx.set_bool(
            "gitMergeInProgress",
            state.is_some_and(|s| s.merge_in_progress),
        );
        ctx.set_bool(
            "gitRebaseInProgress",
            state.is_some_and(|s| s.rebase_in_progress),
        );
        ctx.set_bool(
            "gitCherryPickInProgress",
            state.is_some_and(|s| s.cherry_pick_in_progress),
        );
        // `gitVersion2.35` (`-S` for `git stash push`): git 2.35 or later.
        ctx.set_bool(
            "gitVersion2.35",
            // Git is asked while the repository is looked for: not here, on the window's
            // thread, where the first answer would hold the first frame up.
            self.scm.repository().is_some()
                && nv_scm::cached_git_version().is_some_and(|v| v >= (2, 35, 0)),
        );
        ctx.set(
            "gitOpenRepositoryCount",
            if self.scm.repository().is_some() {
                "1"
            } else {
                "0"
            },
        );
    }
}

pub(crate) fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    category: Option<&'static str>,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        CommandMeta {
            id: CommandId(id),
            title,
            category,
        },
        Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
    )
    .expect("unique");
}

/// The input's keybinding targets, not palette commands.
pub const HIDDEN_SCM_COMMANDS: [&str; 7] = [
    "scm.acceptInput",
    "scm.clearInput",
    "scm.clearValidation",
    "scm.viewNextCommit",
    "scm.viewPreviousCommit",
    "scm.forceViewNextCommit",
    "scm.forceViewPreviousCommit",
];

pub fn register_scm_commands(reg: &mut Registry<AppHandler>) {
    use nv_scm::GroupKind::*;
    crate::git_remote::register_git_remote_commands(reg);
    crate::git_clone::register_git_clone_commands(reg);
    crate::git_history::register_git_history_commands(reg);
    crate::git_blame::register_git_blame_commands(reg);
    register(
        reg,
        "git.stage",
        "Stage Changes",
        Some("Git"),
        |wb, w, cx| {
            let files = wb.scm_targets(&[WorkingTree, Merge]);
            wb.stage_resources(files, w, cx)
        },
    );
    register(
        reg,
        "git.stageAll",
        "Stage All Changes",
        Some("Git"),
        |wb, w, cx| wb.stage_group(WorkingTree, w, cx),
    );
    register(
        reg,
        "git.stageAllMerge",
        "Stage All Merge Changes",
        Some("Git"),
        |wb, w, cx| wb.stage_group(Merge, w, cx),
    );
    register(
        reg,
        "git.unstage",
        "Unstage Changes",
        Some("Git"),
        |wb, w, cx| {
            let files = wb.scm_targets(&[Index]);
            wb.unstage_resources(files, w, cx)
        },
    );
    register(
        reg,
        "git.unstageAll",
        "Unstage All Changes",
        Some("Git"),
        Workbench::unstage_all,
    );
    register(
        reg,
        "git.clean",
        "Discard Changes",
        Some("Git"),
        |wb, w, cx| {
            let files = wb.scm_targets(&[WorkingTree]);
            wb.discard_resources(files, w, cx)
        },
    );
    register(
        reg,
        "git.cleanAll",
        "Discard All Changes",
        Some("Git"),
        Workbench::discard_all,
    );
    register(
        reg,
        "git.commit",
        "Commit",
        Some("Git"),
        Workbench::commit_scm,
    );
    use crate::branch_picker::PickPurpose;
    register(
        reg,
        "git.checkout",
        "Checkout to...",
        Some("Git"),
        |wb, w, cx| wb.pick_ref(PickPurpose::Checkout, w, cx),
    );
    register(
        reg,
        "git.checkoutDetached",
        "Checkout to (Detached)...",
        Some("Git"),
        |wb, w, cx| wb.pick_ref(PickPurpose::Detached, w, cx),
    );
    register(
        reg,
        "git.branch",
        "Create Branch...",
        Some("Git"),
        |wb, w, cx| wb.prompt_branch_name(None, w, cx),
    );
    register(
        reg,
        "git.branchFrom",
        "Create Branch From...",
        Some("Git"),
        |wb, w, cx| wb.pick_ref(PickPurpose::BranchFrom, w, cx),
    );
    register(
        reg,
        "scm.acceptInput",
        "Source Control: Accept Input",
        None,
        Workbench::commit_scm,
    );
    // The input's keybinding commands (WB `registerCommandAndKeybindingRule`): they act on
    // the input of the repository it shows.
    register(reg, "scm.clearInput", "Clear Input", None, |wb, _, cx| {
        wb.scm_input_clear(cx)
    });
    register(
        reg,
        "scm.clearValidation",
        "Clear Validation",
        None,
        |wb, _, cx| wb.scm_input_clear_validation(cx),
    );
    for (id, title) in [
        ("scm.viewNextCommit", "Source Control: View Next Commit"),
        (
            "scm.forceViewNextCommit",
            "Source Control: View Next Commit",
        ),
    ] {
        register(reg, id, title, None, |wb, _, cx| wb.scm_input_show_next(cx));
    }
    for (id, title) in [
        (
            "scm.viewPreviousCommit",
            "Source Control: View Previous Commit",
        ),
        (
            "scm.forceViewPreviousCommit",
            "Source Control: View Previous Commit",
        ),
    ] {
        register(reg, id, title, None, |wb, _, cx| {
            wb.scm_input_show_previous(cx)
        });
    }
    register(
        reg,
        "git.openChange",
        "Open Changes",
        Some("Git"),
        |wb, w, cx| {
            // `vscode.diff` without a `preview` option: a preview tab.
            if let Some((kind, r)) = wb.scm_change_target() {
                wb.open_resource(kind, r, nv_workspace::OpenMode::Preview, w, cx)
            }
        },
    );
    register(
        reg,
        "git.openFile",
        "Open File",
        Some("Git"),
        |wb, w, cx| {
            let files = wb.scm_targets(&[Merge, Index, WorkingTree]);
            wb.open_scm_files(files, w, cx)
        },
    );
    register(
        reg,
        "workbench.view.scm",
        "Show Changes",
        Some("View"),
        Workbench::show_scm,
    );
    register(
        reg,
        "git.refresh",
        "Refresh",
        Some("Git"),
        Workbench::refresh_scm,
    );
    register(
        reg,
        "git.init",
        "Initialize Repository",
        Some("Git"),
        Workbench::init_repository,
    );
    register(
        reg,
        "git.openRepositoriesInParentFolders",
        "Open Repositories In Parent Folders",
        Some("Git"),
        Workbench::open_parent_repository,
    );
}
