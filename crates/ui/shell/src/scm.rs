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
use nv_scm::{RepoState, Repository, ScmError};
use std::rc::Rc;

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
    /// The repository and its last status.
    Open { repo: Repository, state: RepoState },
}

#[derive(Default)]
pub struct Scm {
    pub status: ScmStatus,
    /// Bumped when the folder changes, so a discovery or status that finishes for an older
    /// folder is dropped.
    generation: u64,
    /// A `git status` is running; `refresh_again` asks for another one when it ends.
    refreshing: bool,
    refresh_again: bool,
    /// The Changes view's widgets, made when the view first shows.
    pub view: Option<crate::scm_view::ScmView>,
    /// The smart commit question's "Always" (`Some(true)`) or "Never" (`Some(false)`)
    /// answer, kept for the session (VS Code writes `git.enableSmartCommit` /
    /// `git.suggestSmartCommit`).
    pub smart_commit: Option<bool>,
}

impl Scm {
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

impl Workbench {
    /// The folder changed: find its repository on a background thread.
    pub(crate) fn discover_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.generation += 1;
        self.scm.refreshing = false;
        self.scm.refresh_again = false;
        let Some(folder) = self.folder.clone() else {
            self.scm.status = ScmStatus::NoFolder;
            return;
        };
        self.scm.status = ScmStatus::Scanning;
        let generation = self.scm.generation;
        let task = cx.background_executor().spawn(async move {
            let Some(repo) = Repository::discover(&folder)? else {
                return Ok(ScmStatus::NoRepository);
            };
            if repo.is_parent_of(&folder) {
                return Ok(ScmStatus::ParentRepository(repo));
            }
            let state = repo.state()?;
            Ok::<_, ScmError>(ScmStatus::Open { repo, state })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.scm.generation != generation {
                    return;
                }
                wb.scm.status = match result {
                    Ok(status) => status,
                    Err(ScmError::GitMissing) => ScmStatus::GitMissing,
                    Err(err) => {
                        tracing::warn!(%err, "the folder's repository cannot be read");
                        ScmStatus::NoRepository
                    }
                };
                wb.sync_scm_input(cx);
                wb.refresh_quick_diffs(window, cx);
                wb.refresh_diffs(window, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// `git.refresh`, and after file changes, window focus and each git operation: read the
    /// open repository's status again. A refresh asked for while one runs runs after it.
    pub fn refresh_scm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        if self.scm.refreshing {
            self.scm.refresh_again = true;
            return;
        }
        self.scm.refreshing = true;
        let generation = self.scm.generation;
        let task = cx.background_executor().spawn(async move { repo.state() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.scm.generation != generation {
                    return;
                }
                wb.scm.refreshing = false;
                match result {
                    Ok(new) => {
                        if let ScmStatus::Open { state, .. } = &mut wb.scm.status {
                            *state = new;
                        }
                    }
                    // The repository went away (`.git` deleted, the folder moved): look again.
                    Err(err) => {
                        tracing::info!(%err, "git status failed; finding the repository again");
                        wb.discover_repository(window, cx);
                        return;
                    }
                }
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

    /// `git.init`: make the open folder a repository.
    pub fn init_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { Repository::init(&folder) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if let Err(err) = result {
                    wb.show_error(err.to_string());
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
        self.scm.status = ScmStatus::Open {
            repo: repo.clone(),
            state: RepoState::default(),
        };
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

/// `scm.acceptInput` is the input's keybinding target, not a palette command.
pub const HIDDEN_SCM_COMMANDS: [&str; 1] = ["scm.acceptInput"];

pub fn register_scm_commands(reg: &mut Registry<AppHandler>) {
    use nv_scm::GroupKind::*;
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
        "Accept",
        None,
        Workbench::commit_scm,
    );
    register(
        reg,
        "git.openChange",
        "Open Changes",
        Some("Git"),
        |wb, w, cx| {
            if let Some((kind, r)) = wb.scm_change_target() {
                wb.open_resource(kind, r, nv_workspace::OpenMode::Pinned, w, cx)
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
        "Show Source Control",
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
