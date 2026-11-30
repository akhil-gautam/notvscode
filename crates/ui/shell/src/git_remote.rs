//! The Git extension's remote commands (`CommandCenter` of the 1.141.0 bundle, extensions/git/dist/main.js:
//! `fetch` at 668120, `pullFrom` 669291, `_push` 670497, `addRemote` 673553, `_sync` 674383,
//! `publish` 675482, `createCommand` 693378) over `nv_scm`'s remote operations: their prompts,
//! pickers and error table. A network operation runs on the background executor in its own
//! process group ([`Workbench::run_remote_result`]), one at a time, with its progress in the
//! Source Control view's bar and on the spinning sync item (no toast, except the cancellable
//! notification of a sync with `git.supportCancellation` on, AM-7D-C2-1), and every git
//! command it runs logged to this window's Git channel.
//!
//! There is no credential prompt: an authentication failure is an error with a button that runs
//! the failed command in the integrated terminal.
use crate::{
    documents::update_workbench,
    globals::AppHandler,
    output_view::{GIT_CHANNEL, SharedHub},
    pickers::{ItemsPick, PickAction, PickItem},
    quick_input::{InputPurpose, QuickKind},
    scm::{ScmStatus, register},
    workbench::Workbench,
};
use gpui::{Context, PromptLevel, Window};
use nv_command::Registry;
use nv_keymap::WhenExpr;
use nv_output::{ChannelId, LogLevel};
use nv_process::CancelToken;
use nv_scm::{
    BranchInfo, CommandLog, CommandLogLine, FetchOptions, ForceMode, GitErrorCode, Progress,
    PullOptions, PushOptions, Remote, Repository, ScmError, SyncOptions, sanitize_remote_name,
    with_scoped_log,
};
use nv_workspace::notifications::{
    Action, Actions, NotificationId, NotificationSpec, Progress as NotifyProgress, Severity,
};
use regex::Regex;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
};

/// The bundle's strings, verbatim.
pub mod strings {
    pub const NO_REMOTES_FETCH: &str = "This repository has no remotes configured to fetch from.";
    pub const NO_REMOTES_PULL: &str = "Your repository has no remotes configured to pull from.";
    pub const NO_REMOTES_PUSH: &str = "Your repository has no remotes configured to push to.";
    pub const NO_REMOTES_PUBLISH: &str = "Your repository has no remotes configured to publish to.";
    pub const NO_REMOTES: &str = "Your repository has no remotes.";
    pub const ADD_REMOTE: &str = "Add Remote";
    pub const SELECT_FETCH_REMOTE: &str = "Select a remote to fetch";
    pub const FETCH_ALL_REMOTES: &str = "$(cloud-download) Fetch all remotes";
    pub const PICK_PULL_REMOTE: &str = "Pick a remote to pull the branch from";
    pub const PICK_PULL_BRANCH: &str = "Pick a branch to pull from";
    pub const PICK_REMOTE_REMOVE: &str = "Pick a remote to remove";
    pub const ADD_NEW_REMOTE: &str = "$(plus) Add a new remote...";
    pub const URL_PLACEHOLDER: &str = "Provide repository URL";
    pub const URL_ITEM: &str = "Add remote from URL";
    pub const NAME_PLACEHOLDER: &str = "Remote name";
    pub const NAME_PROMPT: &str = "Please provide a remote name";
    pub const NAME_INVALID: &str = "Remote name format invalid";
    pub const FORCE_NOT_ALLOWED: &str =
        "Force push is not allowed, please enable it with the \"git.allowForcePush\" setting.";
    pub const FORCE_CONFIRM: &str = "You are about to force push your changes, this can be destructive and could inadvertently overwrite changes made by others.\n\nAre you sure to continue?";
    pub const CHECKOUT_BRANCH: &str = "Please check out a branch to push to a remote.";
    pub const OK: &str = "OK";
    pub const OK_DONT_ASK: &str = "OK, Don't Ask Again";
    pub const OK_DONT_SHOW: &str = "OK, Don't Show Again";
    pub const CANCEL: &str = "Cancel";
    pub const PUSHED: &str = "Successfully pushed.";
    pub const SYNC_CANCELLABLE: &str =
        "Syncing. Cancelling may cause serious damages to the repository";
    pub const ALWAYS_PULL: &str = "Always Pull";
    pub const PULL: &str = "Pull";
    pub const DONT_PULL: &str = "Don't Pull";
    pub const REPLACE_TAGS: &str = "Replace Local Tag(s)";
    pub const ALWAYS_REPLACE_TAGS: &str = "Always Replace Local Tag(s)";
    pub const OPEN_GIT_LOG: &str = "Open Git Log";
    pub const SHOW_COMMAND_OUTPUT: &str = "Show Command Output";
    pub const SHOW_CHANGES: &str = "Show Changes";
    pub const OPEN_IN_TERMINAL: &str = "Open in Terminal";
    pub const LEARN_MORE: &str = "Learn More";
    pub const LEARN_MORE_URL: &str = "https://aka.ms/vscode-setup-git";

    pub fn pick_publish_remote(branch: &str) -> String {
        format!("Pick a remote to publish the branch \"{branch}\" to:")
    }
    pub fn remote_exists(name: &str) -> String {
        format!("Remote \"{name}\" already exists.")
    }
    pub fn confirm_sync(remote: &str, branch: &str) -> String {
        format!("This action will pull and push commits from and to \"{remote}/{branch}\".")
    }
    pub fn rebased(branch: Option<&str>) -> String {
        match branch {
            Some(b) => format!("It looks like the current branch \"{b}\" might have been rebased. Are you sure you still want to pull into it?"),
            None => "It looks like the current branch might have been rebased. Are you sure you still want to pull into it?".into(),
        }
    }
    pub fn confirm_publish(branch: &str) -> String {
        format!(
            "The branch \"{branch}\" has no remote branch. Would you like to publish this branch?"
        )
    }
    pub fn tag_conflict(tags: &str) -> String {
        format!(
            "Unable to pull from remote repository due to conflicting tag(s): {tags}. Would you like to resolve the conflict by replacing the local tag(s)?"
        )
    }
}

/// The settings this module writes (the user's `settings.json`).
const IGNORE_REBASE_WARNING: &str = "git.ignoreRebaseWarning";
const CONFIRM_FORCE_PUSH: &str = "git.confirmForcePush";
const CONFIRM_SYNC: &str = "git.confirmSync";
const REPLACE_TAGS_WHEN_PULL: &str = "git.replaceTagsWhenPull";

/// The command that cancels the remote operation in flight (the Cancel button of the sync
/// notification).
pub const CANCEL_COMMAND: &str = "nv.git.cancelRemoteOperation";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteKind {
    Fetch,
    Pull,
    Push,
    Sync,
    Publish,
    /// `git push <remote> --delete <ref>`: a remote branch or tag deleted.
    DeleteRef,
}

/// The remote operation in flight (at most one per window).
pub struct RemoteOp {
    pub kind: RemoteKind,
    pub title: String,
    pub cancel: CancelToken,
    /// An autofetch (`{ silent: true }`): the Source Control view shows no progress for it.
    pub silent: bool,
    notification: Option<NotificationId>,
    /// [`Workbench::remote_progress_tick`] has decided whether a notification shows.
    notice_decided: bool,
}

/// A remote operation asked while another runs (C3 M-5): it runs when the ones before it
/// have ended, as the extension's operations do (they never refuse).
pub(crate) struct QueuedRemote {
    silent: bool,
    /// The extension's `@throttle` method it is (`fetchDefault`, `pull`, `sync`, ...): a
    /// repeat of a waiting one is that one.
    throttle: Option<&'static str>,
    run: StartRemote,
}

type StartRemote = Box<dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

/// A window that goes with an operation running cancels it: git and its children are killed
/// (the operation's process group), so nothing outlives the window.
impl Drop for RemoteOp {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// A warning notification with buttons that a git operation waits on (the extension's
/// `showWarningMessage(msg, ...buttons)` without `modal`): the button's index goes to `then`.
pub(crate) struct Question {
    notification: Option<NotificationId>,
    /// The answer a closed notification gives: the index of the close-affordance button.
    dismissed: usize,
    then: Answer,
}

type Answer = Box<dyn FnOnce(&mut Workbench, usize, &mut Window, &mut Context<Workbench>)>;

/// The answer a closed question gives unless it names another: the index of its last button.
const DISMISSED: usize = 2;

/// The commands the question's buttons run, by button index.
const ANSWER_COMMANDS: [&str; 3] = ["nv.git.answer.0", "nv.git.answer.1", "nv.git.answer.2"];

// ---- the error table ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Information,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorButton {
    OpenGitLog,
    ShowCommandOutput,
    ShowChanges,
    OpenInTerminal,
    LearnMore,
}

impl ErrorButton {
    pub fn label(self) -> &'static str {
        match self {
            ErrorButton::OpenGitLog => strings::OPEN_GIT_LOG,
            ErrorButton::ShowCommandOutput => strings::SHOW_COMMAND_OUTPUT,
            ErrorButton::ShowChanges => strings::SHOW_CHANGES,
            ErrorButton::OpenInTerminal => strings::OPEN_IN_TERMINAL,
            ErrorButton::LearnMore => strings::LEARN_MORE,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorUi {
    pub message: String,
    pub level: Level,
    pub modal: bool,
    pub buttons: Vec<ErrorButton>,
}

static AUTH_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Authentication failed for '(.*)'").expect("a regex"));

/// What to show for a failed git command (`createCommand`'s `catch`, bundle offset 693378):
/// `None` for a cancelled one.
pub fn error_presentation(err: &ScmError) -> Option<ErrorUi> {
    if matches!(err, ScmError::Cancelled { .. }) {
        return None;
    }
    let stderr = match err {
        ScmError::Git { stderr, .. } => stderr.as_str(),
        _ => "",
    };
    let mut buttons = vec![ErrorButton::OpenGitLog];
    if !stderr.is_empty() {
        buttons.push(ErrorButton::ShowCommandOutput);
    }
    let mut ui = ErrorUi {
        message: err.to_string(),
        level: Level::Error,
        modal: true,
        buttons,
    };
    let conflict = |ui: &mut ErrorUi, message: &str| {
        ui.message = message.into();
        ui.level = Level::Warning;
        ui.modal = false;
        ui.buttons = vec![ErrorButton::ShowChanges];
    };
    match err.code() {
        Some(GitErrorCode::DirtyWorkTree) => {
            ui.message = "Please clean your repository working tree before checkout.".into();
        }
        Some(GitErrorCode::PushRejected) => {
            ui.message =
                "Can't push refs to remote. Try running \"Pull\" first to integrate your changes."
                    .into();
        }
        Some(
            GitErrorCode::ForcePushWithLeaseRejected
            | GitErrorCode::ForcePushWithLeaseIfIncludesRejected,
        ) => {
            ui.message = "Can't force push refs to remote. The tip of the remote-tracking branch has been updated since the last checkout. Try running \"Pull\" first to pull the latest changes from the remote branch first.".into();
        }
        Some(GitErrorCode::Conflict) => conflict(
            &mut ui,
            "There are merge conflicts. Please resolve them before committing your changes.",
        ),
        Some(GitErrorCode::CherryPickEmpty) => {
            ui.message = "The changes are already present in the current branch.".into();
            ui.level = Level::Information;
            ui.modal = false;
            ui.buttons.clear();
        }
        Some(GitErrorCode::CherryPickConflict) => {
            ui.message = "There were merge conflicts while cherry picking the changes. Resolve the conflicts before committing them.".into();
            ui.level = Level::Warning;
            ui.modal = false;
            ui.buttons.push(ErrorButton::ShowChanges);
        }
        Some(GitErrorCode::StashConflict) => conflict(
            &mut ui,
            "There are merge conflicts while applying the stash. Please resolve them before committing your changes.",
        ),
        Some(GitErrorCode::AuthenticationFailed) => {
            ui.message = match AUTH_URL.captures(stderr) {
                Some(c) => format!("Failed to authenticate to git remote:\n\n{}", &c[1]),
                None => "Failed to authenticate to git remote.".into(),
            };
            ui.buttons.insert(0, ErrorButton::OpenInTerminal);
        }
        Some(GitErrorCode::NoUserNameConfigured) => {
            ui.message =
                "Make sure you configure your \"user.name\" and \"user.email\" in git.".into();
            ui.buttons.push(ErrorButton::LearnMore);
        }
        _ => {}
    }
    Some(ui)
}

/// `git push origin 'a b'`: `args` as one shell command line, each argument single-quoted
/// (POSIX) unless it is made of safe characters only.
pub fn shell_command(args: &[String]) -> String {
    let mut out = String::from("git");
    for arg in args {
        out.push(' ');
        let safe = !arg.is_empty()
            && arg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
        if safe {
            out.push_str(arg);
        } else {
            out.push('\'');
            out.push_str(&arg.replace('\'', "'\\''"));
            out.push('\'');
        }
    }
    out
}

/// What "Show Command Output" shows (`> git ${args.join(" ")}\n${stderr}`).
pub fn command_output_text(args: &[String], stderr: &str) -> String {
    format!("> git {}\n{stderr}", args.join(" "))
}

// ---- the commands ----

/// `config.git.enabled && !git.missing && gitOpenRepositoryCount != 0`: when the Command
/// Palette lists the git commands.
pub const PALETTE_WHEN: &str = "config.git.enabled && !git.missing && gitOpenRepositoryCount != 0";
/// `git.showOutput` needs the git setting only (it explains why no repository opened).
pub const PALETTE_WHEN_ENABLED: &str = "config.git.enabled";
/// The four force variants also need `git.allowForcePush`.
pub const PALETTE_WHEN_FORCE: &str = "config.git.enabled && !git.missing && gitOpenRepositoryCount != 0 && config.git.allowForcePush";

/// Id, title (the extension's `package.nls.json`) and whether it is a force variant.
pub const COMMANDS: [(&str, &str, bool); 19] = [
    ("git.fetch", "Fetch", false),
    ("git.fetchPrune", "Fetch (Prune)", false),
    ("git.fetchAll", "Fetch From All Remotes", false),
    ("git.pull", "Pull", false),
    ("git.pullRebase", "Pull (Rebase)", false),
    ("git.pullFrom", "Pull from...", false),
    ("git.push", "Push", false),
    ("git.pushForce", "Push (Force)", true),
    ("git.pushTo", "Push to...", false),
    ("git.pushToForce", "Push to... (Force)", true),
    ("git.pushWithTags", "Push (Follow Tags)", false),
    ("git.pushWithTagsForce", "Push (Follow Tags, Force)", true),
    ("git.pushTags", "Push Tags", false),
    ("git.sync", "Sync", false),
    ("git.syncRebase", "Sync (Rebase)", false),
    ("git.publish", "Publish Branch...", false),
    ("git.addRemote", "Add Remote...", false),
    ("git.removeRemote", "Remove Remote", false),
    ("git.showOutput", "Show Git Output", false),
];

/// Whether the palette lists `id` under `ctx` (the git extension's commands, which the bundle's
/// palette table does not carry).
pub fn palette_lists(id: &str, ctx: &nv_keymap::ContextKeys) -> bool {
    static PARSED: OnceLock<HashMap<&'static str, WhenExpr>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        COMMANDS
            .iter()
            .filter_map(|(id, _, force)| {
                let when = if *id == "git.showOutput" {
                    PALETTE_WHEN_ENABLED
                } else if *force {
                    PALETTE_WHEN_FORCE
                } else {
                    PALETTE_WHEN
                };
                Some((*id, WhenExpr::parse(when).ok()?))
            })
            .collect()
    });
    parsed.get(id).is_some_and(|e| e.eval(ctx))
        || crate::git_clone::palette_lists(id, ctx)
        || crate::git_history::palette_lists(id, ctx)
        || crate::git_blame::palette_lists(id, ctx)
        || crate::git_palette::palette_lists(id, ctx)
}

/// Whether `id` is one of the git extension's commands, whose palette conditions are
/// [`palette_lists`]'s rather than the workbench's.
pub fn is_git_extension_command(id: &str) -> bool {
    COMMANDS.iter().any(|(c, _, _)| *c == id)
        || crate::git_clone::COMMANDS.iter().any(|(c, _)| *c == id)
        || crate::git_history::is_history_command(id)
        || crate::git_blame::is_blame_command(id)
        || crate::git_palette::is_command(id)
}

/// The remotes and the checked-out branch, read before a command decides what to do.
pub struct RepoView {
    pub remotes: Vec<Remote>,
    pub branch: BranchInfo,
}

/// A row of a git picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteChoice {
    /// `git.fetch`: fetch this remote.
    Fetch(String),
    FetchAll,
    /// `git.pullFrom`: the remote picked; then its branch.
    PullRemote(String),
    PullBranch {
        remote: String,
        branch: String,
    },
    PushTo {
        remote: String,
        branch: String,
        force: ForceMode,
        set_upstream: bool,
    },
    AddRemote(AddRemoteThen),
    RemoveRemote(String),
}

/// What happens after `git.addRemote` made a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddRemoteThen {
    Nothing,
    PushTo {
        branch: String,
        force: ForceMode,
        set_upstream: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushType {
    Push,
    PushTo,
    FollowTags,
    Tags,
}

/// The Git channel as this window's git calls feed it.
#[derive(Clone)]
pub(crate) struct GitLogScope {
    hub: SharedHub,
    commands: Vec<String>,
}

impl GitLogScope {
    pub(crate) fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        let hub = self.hub.clone();
        let log: CommandLog = Arc::new(move |line: CommandLogLine| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            let id = ChannelId(GIT_CHANNEL.into());
            let mut hub = hub.lock().unwrap_or_else(|e| e.into_inner());
            for entry in line.entries() {
                hub.append_log(&id, LogLevel::Info, &entry, now);
            }
        });
        with_scoped_log(log, self.commands.clone(), f)
    }
}

impl Workbench {
    /// The scope that sends this window's git commands to its Git channel.
    pub(crate) fn git_log_scope(&self) -> GitLogScope {
        GitLogScope {
            hub: self.output_hub(),
            commands: self.git_settings().commands_to_log,
        }
    }

    /// 7C's trust gate: no git runs in a window that is not trusted.
    pub(crate) fn git_allowed(&self) -> bool {
        !matches!(self.scm.status, ScmStatus::Restricted)
    }

    /// Whether the Source Control view shows its progress bar (`withProgress` with
    /// `ProgressLocation.SourceControl`): a network operation or a checkout or commit runs.
    pub fn scm_progress_shown(&self) -> bool {
        self.scm.remote_op.as_ref().is_some_and(|op| !op.silent)
            || self.scm.queued_remote.iter().any(|q| !q.silent)
            || self.scm.local_op.is_some()
    }

    /// `operationInProgress`: the repository runs an operation (`!operations.isIdle()`).
    pub fn git_operation_in_progress(&self) -> bool {
        self.scm.remote_op.is_some() || self.scm.local_op.is_some() || self.scm.writes > 0
    }

    /// Hold (or release) an index write open without a git call behind it, for a test that
    /// asks a command while one runs.
    #[doc(hidden)]
    pub fn hold_git_write_for_test(&mut self, held: bool) {
        if held {
            self.scm.writes += 1;
        } else {
            self.scm.writes = self.scm.writes.saturating_sub(1);
        }
    }

    /// Hold a remote operation open without git behind it (`Some((kind, silent))`), or end
    /// the held one (`None`), for a test that asks a command while one runs.
    #[doc(hidden)]
    pub fn hold_remote_op_for_test(
        &mut self,
        held: Option<(RemoteKind, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match held {
            Some((kind, silent)) => {
                self.scm.remote_op = Some(RemoteOp {
                    kind,
                    title: String::new(),
                    cancel: CancelToken::new(),
                    silent,
                    notification: None,
                    notice_decided: true,
                })
            }
            None => {
                self.end_remote_op();
                self.run_queued_remote_ops(window, cx);
            }
        }
        cx.notify();
    }

    /// Whether a network operation is running (a test hook, like the others here).
    #[doc(hidden)]
    pub fn remote_running(&self) -> bool {
        self.scm.remote_op.is_some()
    }

    /// The running operation's token, for a test that cancels it from another thread (the
    /// background executor of a test runs the operation on the thread that waits for it).
    #[doc(hidden)]
    pub fn remote_cancel_token(&self) -> Option<CancelToken> {
        self.scm.remote_op.as_ref().map(|op| op.cancel.clone())
    }

    /// Cancel the running operation (the notification's and the status item's button): git
    /// is asked to stop and the operation ends as cancelled, showing nothing.
    pub fn cancel_remote_op(&mut self) {
        if let Some(op) = &self.scm.remote_op {
            op.cancel.cancel();
        }
    }

    /// Run a network operation on the background executor, one at a time per window; one
    /// asked while another runs waits its turn (FIFO). `throttle` names the extension's
    /// `@throttle` method it is, if any: a repeat of a waiting one is dropped. `done` gets the
    /// result unless it was cancelled; a status refresh follows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_remote_result<T: Send + 'static>(
        &mut self,
        kind: RemoteKind,
        title: String,
        throttle: Option<&'static str>,
        op: impl FnOnce(&Repository, &mut Progress) -> Result<T, ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, Result<T, ScmError>, &mut Window, &mut Context<Workbench>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_remote_op(kind, title, false, throttle, op, done, window, cx);
    }

    /// [`run_remote_result`](Self::run_remote_result); `silent` is the extension's
    /// `{ silent: true }` (autofetch): no progress in the view (the autofetch loop waits for
    /// a running operation instead of queueing).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_remote_op<T: Send + 'static>(
        &mut self,
        kind: RemoteKind,
        title: String,
        silent: bool,
        throttle: Option<&'static str>,
        op: impl FnOnce(&Repository, &mut Progress) -> Result<T, ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, Result<T, ScmError>, &mut Window, &mut Context<Workbench>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_allowed() || self.scm.repository().is_none() {
            return;
        }
        if self.scm.remote_op.is_some() {
            // The throttle (GE 455300): a repeat of a waiting call is that call.
            if throttle.is_some()
                && self
                    .scm
                    .queued_remote
                    .iter()
                    .any(|q| q.throttle == throttle)
            {
                return;
            }
            self.scm.queued_remote.push_back(QueuedRemote {
                silent,
                throttle,
                run: Box::new(move |wb, window, cx| {
                    wb.start_remote_op(kind, title, silent, throttle, op, done, window, cx)
                }),
            });
            // A waiting operation shows the view's progress at once.
            cx.notify();
            return;
        }
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let cancel = CancelToken::new();
        let scope = self.git_log_scope();
        let progress_cancel = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| {
                // The progress lines go to the Git channel (the log); nothing else shows them.
                let mut on_line = |_: &str| {};
                let mut progress = Progress {
                    cancel: progress_cancel,
                    on_line: &mut on_line,
                };
                op(&repo, &mut progress)
            })
        });
        self.scm.remote_op = Some(RemoteOp {
            kind,
            title,
            cancel,
            silent,
            notification: None,
            notice_decided: false,
        });
        // C2 N-3: the sync's cancellable notification shows at once (GE 542076).
        self.remote_progress_tick(cx);
        // The Source Control view's progress bar starts.
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.end_remote_op();
                let good = result.is_ok();
                if !matches!(result, Err(ScmError::Cancelled { .. })) {
                    done(wb, result, window, cx);
                }
                if good {
                    wb.autofetch_first_good_operation(window, cx);
                }
                wb.refresh_scm(window, cx);
                // `done` may have started the next phase of its own operation (a sync's
                // pull and push): that one goes first.
                wb.run_queued_remote_ops(window, cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// The next waiting remote operations, now that none runs. An entry that starts nothing
    /// (the repository went, trust was lost) leaves the next one its turn.
    fn run_queued_remote_ops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.scm.remote_op.is_none()
            && let Some(next) = self.scm.queued_remote.pop_front()
        {
            (next.run)(self, window, cx);
        }
    }

    /// [`run_remote_result`](Self::run_remote_result) with an error shown the way the
    /// extension shows it.
    pub fn run_remote<T: Send + 'static>(
        &mut self,
        kind: RemoteKind,
        title: &str,
        op: impl FnOnce(&Repository, &mut Progress) -> Result<T, ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, T, &mut Window, &mut Context<Workbench>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_remote_throttled(None, kind, title, op, done, window, cx)
    }

    /// [`run_remote`](Self::run_remote) for an extension method with `@throttle`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_remote_throttled<T: Send + 'static>(
        &mut self,
        throttle: Option<&'static str>,
        kind: RemoteKind,
        title: &str,
        op: impl FnOnce(&Repository, &mut Progress) -> Result<T, ScmError> + Send + 'static,
        done: impl FnOnce(&mut Workbench, T, &mut Window, &mut Context<Workbench>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_remote_result(
            kind,
            title.to_string(),
            throttle,
            op,
            move |wb, result, window, cx| match result {
                Ok(value) => done(wb, value, window, cx),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// Decide, once, when the operation starts, whether it shows a notification (C2 N-3: at
    /// once, not after a delay). VS Code shows an operation's
    /// progress in the Source Control view and on the spinning sync item, and raises a
    /// notification only for a sync with `git.supportCancellation` on ("Syncing. Cancelling
    /// may cause serious damages to the repository", with Cancel; `_sync`, bundle offset
    /// ~540914). git's progress lines are not displayed anywhere, so they redraw nothing.
    /// Returns whether anything changed, so the window is redrawn only then.
    pub fn remote_progress_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let wants_notification = self
            .scm
            .remote_op
            .as_ref()
            .is_some_and(|op| op.kind == RemoteKind::Sync && !op.notice_decided)
            && self.git_settings().support_cancellation;
        let Some(op) = self.scm.remote_op.as_mut() else {
            return false;
        };
        let mut changed = false;
        op.notice_decided = true;
        if wants_notification {
            let spec = NotificationSpec {
                severity: Some(Severity::Info),
                message: strings::SYNC_CANCELLABLE.into(),
                progress: Some(NotifyProgress::Infinite),
                actions: Actions {
                    primary: vec![Action {
                        id: "cancel".into(),
                        label: strings::CANCEL.into(),
                        command: Some(CANCEL_COMMAND.into()),
                        run: None,
                    }],
                    secondary: Vec::new(),
                },
                ..NotificationSpec::default()
            };
            let id = self.notify(spec, cx);
            if let Some(op) = self.scm.remote_op.as_mut() {
                op.notification = id;
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
        changed
    }

    /// The pull phase of the sync whose token is `op_token` is over: its cancellable
    /// notification closes (the push that follows is not cancellable). A wake that comes after
    /// that sync ended finds another operation (or none) running and closes nothing (G2F1 M-4).
    fn end_sync_notice(&mut self, op_token: &CancelToken, cx: &mut Context<Self>) {
        let Some(op) = self.scm.remote_op.as_mut() else {
            return;
        };
        if op.kind == RemoteKind::Sync
            && op.cancel.same(op_token)
            && let Some(id) = op.notification.take()
        {
            self.notif.model.close(id);
            self.notif.dirty = true;
            cx.notify();
        }
    }

    /// [`end_sync_notice`](Self::end_sync_notice) for a test.
    #[doc(hidden)]
    pub fn end_sync_notice_for_test(&mut self, op_token: &CancelToken, cx: &mut Context<Self>) {
        self.end_sync_notice(op_token, cx)
    }

    fn end_remote_op(&mut self) {
        if let Some(id) = self.scm.remote_op.take().and_then(|op| op.notification) {
            self.notif.model.close(id);
            self.notif.dirty = true;
        }
        self.wake_autofetch();
    }

    // ---- errors ----

    /// Show a failed git command: a modal prompt with the buttons the error table gives, or a
    /// notification when it is not modal.
    pub fn present_git_error(
        &mut self,
        err: ScmError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ui) = error_presentation(&err) else {
            return;
        };
        let (args, stderr) = match &err {
            ScmError::Git { args, stderr, .. } => (Some(args.clone()), stderr.clone()),
            _ => (None, String::new()),
        };
        let level = match ui.level {
            Level::Error => PromptLevel::Critical,
            Level::Warning => PromptLevel::Warning,
            Level::Information => PromptLevel::Info,
        };
        if !ui.modal {
            let actions = ui
                .buttons
                .iter()
                .filter_map(|b| {
                    let command = match b {
                        ErrorButton::OpenGitLog => "git.showOutput",
                        ErrorButton::ShowChanges => "workbench.view.scm",
                        _ => return None,
                    };
                    Some(Action {
                        id: command.into(),
                        label: b.label().into(),
                        command: Some(command.into()),
                        run: None,
                    })
                })
                .collect();
            let severity = match ui.level {
                Level::Error => Severity::Error,
                Level::Warning => Severity::Warning,
                Level::Information => Severity::Info,
            };
            self.notify(
                NotificationSpec {
                    severity: Some(severity),
                    message: ui.message,
                    actions: Actions {
                        primary: actions,
                        secondary: Vec::new(),
                    },
                    ..NotificationSpec::default()
                },
                cx,
            );
            return;
        }
        let mut labels: Vec<&str> = ui.buttons.iter().map(|b| b.label()).collect();
        labels.push(strings::CANCEL);
        let answer = window.prompt(level, &ui.message, None, &labels, cx);
        let buttons = ui.buttons;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(ix) = answer.await else { return };
            let Some(button) = buttons.get(ix).copied() else {
                return;
            };
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.run_error_button(button, args, stderr, window, cx)
            })
            .await;
        })
        .detach();
    }

    fn run_error_button(
        &mut self,
        button: ErrorButton,
        args: Option<Vec<String>>,
        stderr: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match button {
            ErrorButton::OpenGitLog => {
                self.show_output_channel(&ChannelId(GIT_CHANNEL.into()), window, cx)
            }
            ErrorButton::ShowChanges => self.show_scm(window, cx),
            ErrorButton::LearnMore => cx.open_url(strings::LEARN_MORE_URL),
            ErrorButton::ShowCommandOutput => {
                let text = match args {
                    Some(a) => command_output_text(&a, &stderr),
                    None => format!("> \n{stderr}"),
                };
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                self.open_virtual_document(
                    &format!("git-error-{now}"),
                    text,
                    nv_editor::PLAIN_TEXT.id,
                    window,
                    cx,
                );
            }
            ErrorButton::OpenInTerminal => {
                let Some(args) = args else { return };
                let line = format!("{}\r", shell_command(&args));
                if self.create_terminal(false, window, cx).is_some() {
                    self.with_active_terminal(cx, |v, cx| v.send_text(&line, cx));
                }
            }
        }
    }

    // ---- prompts and settings ----

    /// A modal question: `then` gets the index of the button chosen (not a Cancel).
    pub(crate) fn ask(
        &mut self,
        level: PromptLevel,
        message: &str,
        buttons: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let answer = window.prompt(level, message, None, buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(ix) = answer.await else { return };
            update_workbench(&this, cx, move |wb, window, cx| then(wb, ix, window, cx)).await;
        })
        .detach();
    }

    pub(crate) fn write_git_setting(
        &mut self,
        key: &str,
        value: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_user_setting(key, value.into(), window, cx).ok();
    }

    /// Read the remotes and the branch on the background executor, then `then`.
    pub(crate) fn with_repo_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workbench, RepoView, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        if !self.git_allowed() {
            return;
        }
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| -> Result<RepoView, ScmError> {
                Ok(RepoView {
                    remotes: repo.remotes()?,
                    branch: repo.branch_info()?,
                })
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| match result {
                Ok(view) => then(wb, view, window, cx),
                Err(err) => wb.present_git_error(err, window, cx),
            })
            .await;
        })
        .detach();
    }

    pub(crate) fn pick(
        &mut self,
        placeholder: &str,
        items: Vec<PickItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pick = ItemsPick::new(items, None, Some(0));
        self.show_quick(placeholder, QuickKind::Items(pick), window, cx);
    }

    /// A picked row of a git picker.
    pub(crate) fn run_remote_choice(
        &mut self,
        choice: RemoteChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            RemoteChoice::Fetch(remote) => self.run_fetch(Some(remote), false, false, window, cx),
            RemoteChoice::FetchAll => self.run_fetch(None, true, false, window, cx),
            RemoteChoice::PullRemote(remote) => self.pick_pull_branch(remote, window, cx),
            RemoteChoice::PullBranch { remote, branch } => {
                self.start_pull(None, false, Some(remote), Some(branch), None, window, cx)
            }
            RemoteChoice::PushTo {
                remote,
                branch,
                force,
                set_upstream,
            } => self.do_push(
                PushOptions {
                    remote: Some(remote),
                    refspec: Some(branch),
                    set_upstream,
                    force,
                    ..PushOptions::default()
                },
                window,
                cx,
            ),
            RemoteChoice::AddRemote(then) => self.add_remote(then, window, cx),
            RemoteChoice::RemoveRemote(name) => {
                self.run_git(move |r| r.remove_remote(&name), |_, _, _| {}, window, cx);
            }
        }
    }

    // ---- fetch ----

    fn run_fetch(
        &mut self,
        remote: Option<String>,
        all: bool,
        prune: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // `fetchDefault`, `fetchPrune` and `fetchAll` are throttled; `fetch(remote)` is not.
        let throttle = match (&remote, all, prune) {
            (None, false, false) => Some("fetchDefault"),
            (None, false, true) => Some("fetchPrune"),
            (None, true, _) => Some("fetchAll"),
            (Some(_), ..) => None,
        };
        let prune = prune || self.git_settings().prune_on_fetch;
        self.run_remote_throttled(
            throttle,
            RemoteKind::Fetch,
            "Fetching",
            move |repo, p| {
                repo.fetch(
                    &FetchOptions {
                        remote,
                        all,
                        prune,
                        ..FetchOptions::default()
                    },
                    p,
                )
            },
            |_, (), _, _| {},
            window,
            cx,
        );
    }

    /// `git.fetch`.
    pub fn git_fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, |wb, view, window, cx| {
            match view.remotes.len() {
                0 => {
                    wb.notify_warning(strings::NO_REMOTES_FETCH, cx);
                }
                1 => wb.run_fetch(None, false, false, window, cx),
                _ => {
                    let mut remotes = view.remotes.clone();
                    if let Some(up) = view.branch.upstream.as_ref()
                        && let Some(ix) = remotes.iter().position(|r| r.name == up.remote)
                    {
                        let first = remotes.remove(ix);
                        remotes.insert(0, first);
                    }
                    let mut items: Vec<PickItem> = remotes
                        .iter()
                        .map(|r| {
                            PickItem::new(
                                format!("$(cloud) {}", r.name),
                                PickAction::Remote(RemoteChoice::Fetch(r.name.clone())),
                            )
                            .described(r.fetch_url.clone())
                        })
                        .collect();
                    let mut all = PickItem::new(
                        strings::FETCH_ALL_REMOTES,
                        PickAction::Remote(RemoteChoice::FetchAll),
                    );
                    all.separator = Some(String::new());
                    items.push(all);
                    wb.pick(strings::SELECT_FETCH_REMOTE, items, window, cx);
                }
            }
        });
    }

    /// `git.fetchPrune` and `git.fetchAll`.
    pub fn git_fetch_all(&mut self, prune: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, move |wb, view, window, cx| {
            if view.remotes.is_empty() {
                wb.notify_warning(strings::NO_REMOTES_FETCH, cx);
            } else if prune {
                // `fetchPrune`: `git fetch --prune` (the default remote).
                wb.run_fetch(None, false, true, window, cx)
            } else {
                wb.run_fetch(None, true, false, window, cx)
            }
        });
    }

    // ---- pull ----

    /// `git.pull` and `git.pullRebase`.
    pub fn git_pull(&mut self, rebase: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, move |wb, view, window, cx| {
            if view.remotes.is_empty() {
                wb.notify_warning(strings::NO_REMOTES_PULL, cx);
                return;
            }
            let (remote, branch) = match (&view.branch.name, &view.branch.upstream) {
                (Some(_), Some(up)) => (Some(up.remote.clone()), Some(up.name.clone())),
                _ => (None, None),
            };
            let throttle = Some(if rebase { "pullWithRebase" } else { "pull" });
            wb.start_pull(
                throttle,
                rebase,
                remote,
                branch,
                view.branch.name,
                window,
                cx,
            );
        });
    }

    /// `git.pullFrom`.
    pub fn git_pull_from(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, |wb, view, window, cx| {
            match view.remotes.len() {
                0 => {
                    wb.notify_warning(strings::NO_REMOTES_PULL, cx);
                }
                1 => wb.pick_pull_branch(view.remotes[0].name.clone(), window, cx),
                _ => {
                    let items = view
                        .remotes
                        .iter()
                        .filter(|r| r.fetch_url.is_some())
                        .map(|r| {
                            PickItem::new(
                                r.name.clone(),
                                PickAction::Remote(RemoteChoice::PullRemote(r.name.clone())),
                            )
                            .described(r.fetch_url.clone())
                        })
                        .collect();
                    wb.pick(strings::PICK_PULL_REMOTE, items, window, cx);
                }
            }
        });
    }

    fn pick_pull_branch(&mut self, remote: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let scope = self.git_log_scope();
        let task = cx
            .background_executor()
            .spawn(async move { scope.run(|| repo.refs()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| match result {
                Err(err) => wb.present_git_error(err, window, cx),
                Ok(refs) => {
                    let prefix = format!("{remote}/");
                    let items = refs
                        .into_iter()
                        .filter(|r| r.kind == nv_scm::RefKind::RemoteHead)
                        .filter_map(|r| {
                            let branch = r.name.strip_prefix(&prefix)?.to_string();
                            Some(
                                PickItem::new(
                                    format!("$(cloud) {remote}/{branch}"),
                                    PickAction::Remote(RemoteChoice::PullBranch {
                                        remote: remote.clone(),
                                        branch,
                                    }),
                                )
                                .described(Some(format!(
                                    "Remote branch at {}",
                                    r.commit.chars().take(7).collect::<String>()
                                ))),
                            )
                        })
                        .collect();
                    wb.pick(strings::PICK_PULL_BRANCH, items, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// `Repository.pullFrom`: `fetch --all` when `git.fetchOnPull`, the question about a
    /// branch that looks rebased, then the pull.
    #[allow(clippy::too_many_arguments)]
    fn start_pull(
        &mut self,
        throttle: Option<&'static str>,
        rebase: bool,
        remote: Option<String>,
        branch: Option<String>,
        branch_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.git_settings();
        let (fetch, prune, ignore) = (
            settings.fetch_on_pull,
            settings.prune_on_fetch,
            settings.ignore_rebase_warning,
        );
        self.run_remote_throttled(
            throttle,
            RemoteKind::Pull,
            "Pulling",
            move |repo, p| {
                if fetch {
                    repo.fetch(
                        &FetchOptions {
                            all: true,
                            prune,
                            ..FetchOptions::default()
                        },
                        p,
                    )?;
                }
                if ignore {
                    Ok(false)
                } else {
                    repo.maybe_rebased()
                }
            },
            move |wb, rebased, window, cx| {
                if !rebased {
                    return wb.pull_now(rebase, remote, branch, window, cx);
                }
                wb.ask_rebased(
                    branch_name,
                    move |wb, ix, window, cx| match ix {
                        0 => {
                            wb.write_git_setting(IGNORE_REBASE_WARNING, true, window, cx);
                            wb.pull_now(rebase, remote, branch, window, cx)
                        }
                        1 => wb.pull_now(rebase, remote, branch, window, cx),
                        _ => {}
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    /// The question of `checkIfMaybeRebased` (a non-modal warning): "Always Pull", "Pull" or
    /// "Don't Pull"; `then` gets the button's index.
    fn ask_rebased(
        &mut self,
        branch: Option<String>,
        then: impl FnOnce(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.ask_warning(
            &strings::rebased(branch.as_deref()),
            &[strings::ALWAYS_PULL, strings::PULL, strings::DONT_PULL],
            then,
            cx,
        );
    }

    /// A warning notification with `buttons` (at most three); the answer goes to `then`. A
    /// question still open is dropped.
    fn ask_warning(
        &mut self,
        message: &str,
        buttons: &[&str],
        then: impl FnOnce(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.ask_notification(Severity::Warning, message, buttons, DISMISSED, then, cx);
    }

    /// [`ask_warning`](Self::ask_warning) with a severity and the button a closed notification
    /// answers with (`isCloseAffordance`).
    pub(crate) fn ask_notification(
        &mut self,
        severity: Severity,
        message: &str,
        buttons: &[&str],
        dismissed: usize,
        then: impl FnOnce(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.scm.question.take()
            && let Some(id) = old.notification
        {
            self.notif.model.close(id);
        }
        let spec = NotificationSpec {
            severity: Some(severity),
            message: message.into(),
            actions: Actions {
                primary: buttons
                    .iter()
                    .zip(ANSWER_COMMANDS)
                    .map(|(label, command)| Action {
                        id: command.into(),
                        label: (*label).into(),
                        command: Some(command.into()),
                        run: None,
                    })
                    .collect(),
                secondary: Vec::new(),
            },
            ..NotificationSpec::default()
        };
        let id = self.notify(spec, cx);
        self.scm.question = Some(Question {
            notification: id,
            dismissed,
            then: Box::new(then),
        });
    }

    pub(crate) fn open_question_notification(&self) -> Option<NotificationId> {
        self.scm.question.as_ref().and_then(|q| q.notification)
    }

    /// The notification `id` was closed without a button: if it is the open question, it is
    /// answered with its last button (for the rebased question "Don't Pull", as the extension
    /// takes a dismissed message for `false`).
    pub(crate) fn question_dismissed(
        &mut self,
        id: NotificationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dismissed = self
            .scm
            .question
            .as_ref()
            .filter(|q| q.notification == Some(id))
            .map(|q| q.dismissed);
        if let Some(index) = dismissed {
            self.answer_question(index, window, cx);
        }
    }

    /// A button of the open question was pressed.
    fn answer_question(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = self.scm.question.take() {
            (q.then)(self, index, window, cx);
        }
    }

    fn pull_now(
        &mut self,
        rebase: bool,
        remote: Option<String>,
        branch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.git_settings();
        let (tags, auto_stash) = (settings.pull_tags, settings.auto_stash);
        let retry = (rebase, remote.clone(), branch.clone());
        self.run_remote_result(
            RemoteKind::Pull,
            "Pulling".into(),
            None,
            move |repo, p| {
                repo.pull(
                    &PullOptions {
                        rebase,
                        remote,
                        branch,
                        tags,
                        auto_stash,
                        ..PullOptions::default()
                    },
                    p,
                )
            },
            move |wb, result, window, cx| match result {
                Ok(_) => {}
                Err(err) if err.code() == Some(GitErrorCode::TagConflict) => wb
                    .handle_tag_conflict(
                        err,
                        retry.1.clone(),
                        window,
                        cx,
                        move |wb, window, cx| wb.pull_now(retry.0, retry.1, retry.2, window, cx),
                    ),
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `handleTagConflict`: the conflicting tags are read from git's message; the user
    /// (or `git.replaceTagsWhenPull`) lets them be replaced, then `again` runs.
    fn handle_tag_conflict(
        &mut self,
        err: ScmError,
        remote: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        again: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        static CLOBBER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?m)^ ! \[rejected\]\s+(\S+)\s+->\s+(\S+)\s+\(would clobber existing tag\)$",
            )
            .expect("a regex")
        });
        let ScmError::Git { stderr, .. } = &err else {
            return self.present_git_error(err, window, cx);
        };
        let tags: Vec<String> = CLOBBER
            .captures_iter(stderr)
            .map(|c| c[1].to_string())
            .collect();
        let (Some(remote), false) = (remote, tags.is_empty()) else {
            return self.present_git_error(err, window, cx);
        };
        let message = strings::tag_conflict(&tags.join(", "));
        let replace =
            move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                let tags2 = tags.clone();
                wb.run_remote(
                    RemoteKind::Pull,
                    "Fetching tags",
                    move |repo, p| repo.fetch_tags(&remote, &tags2, true, p),
                    move |wb, (), window, cx| again(wb, window, cx),
                    window,
                    cx,
                )
            };
        if self.git_settings().replace_tags_when_pull {
            return replace(self, window, cx);
        }
        self.ask(
            PromptLevel::Critical,
            &message,
            &[
                strings::REPLACE_TAGS,
                strings::ALWAYS_REPLACE_TAGS,
                strings::CANCEL,
            ],
            window,
            cx,
            move |wb, ix, window, cx| match ix {
                0 => replace(wb, window, cx),
                1 => {
                    wb.write_git_setting(REPLACE_TAGS_WHEN_PULL, true, window, cx);
                    replace(wb, window, cx)
                }
                _ => {}
            },
        );
    }

    // ---- push ----

    /// `git.push`, `git.pushForce`, `git.pushTo`, `git.pushToForce`, `git.pushWithTags`,
    /// `git.pushWithTagsForce` and `git.pushTags` (`_push`).
    pub fn git_push(
        &mut self,
        kind: PushType,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_repo_view(window, cx, move |wb, view, window, cx| {
            wb.push_flow(kind, force, view, window, cx)
        });
    }

    fn push_flow(
        &mut self,
        kind: PushType,
        force: bool,
        view: RepoView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if view.remotes.is_empty() {
            self.notify(
                NotificationSpec {
                    severity: Some(Severity::Warning),
                    message: strings::NO_REMOTES_PUSH.into(),
                    actions: Actions {
                        primary: vec![Action {
                            id: "addRemote".into(),
                            label: strings::ADD_REMOTE.into(),
                            command: Some("git.addRemote".into()),
                            run: None,
                        }],
                        secondary: Vec::new(),
                    },
                    ..NotificationSpec::default()
                },
                cx,
            );
            return;
        }
        let settings = self.git_settings();
        let mut mode = ForceMode::None;
        if force {
            if !settings.allow_force_push {
                self.notify_error(strings::FORCE_NOT_ALLOWED, cx);
                return;
            }
            mode = if settings.use_force_push_with_lease {
                ForceMode::Lease {
                    if_includes: settings.use_force_push_if_includes,
                }
            } else {
                ForceMode::Force
            };
            if settings.confirm_force_push {
                self.ask(
                    PromptLevel::Warning,
                    strings::FORCE_CONFIRM,
                    &[strings::OK, strings::OK_DONT_ASK, strings::CANCEL],
                    window,
                    cx,
                    move |wb, ix, window, cx| match ix {
                        0 => wb.push_confirmed(kind, mode, view, window, cx),
                        1 => {
                            wb.write_git_setting(CONFIRM_FORCE_PUSH, false, window, cx);
                            wb.push_confirmed(kind, mode, view, window, cx)
                        }
                        _ => {}
                    },
                );
                return;
            }
        }
        self.push_confirmed(kind, mode, view, window, cx);
    }

    fn push_confirmed(
        &mut self,
        kind: PushType,
        mode: ForceMode,
        view: RepoView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PushType::FollowTags => self.do_push(
                PushOptions {
                    follow_tags: true,
                    force: mode,
                    ..PushOptions::default()
                },
                window,
                cx,
            ),
            // `pushTags` runs first; then, as in the extension, the branch is looked at and a
            // remote picked (the `else` of `pushType === 0`).
            PushType::Tags => {
                let options = PushOptions {
                    tags: true,
                    force: mode,
                    ..PushOptions::default()
                };
                let notify = self.git_settings().show_push_success_notification;
                self.run_remote(
                    RemoteKind::Push,
                    "Pushing",
                    move |repo, p| repo.push(&options, p),
                    move |wb, (), window, cx| {
                        if notify {
                            wb.notify_info(strings::PUSHED, cx);
                        }
                        wb.push_branch(kind, mode, view, window, cx)
                    },
                    window,
                    cx,
                );
            }
            _ => self.push_branch(kind, mode, view, window, cx),
        }
    }

    /// The part of `_push` that needs a branch.
    fn push_branch(
        &mut self,
        kind: PushType,
        mode: ForceMode,
        view: RepoView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(branch) = view.branch.name.clone() else {
            self.notify_warning(strings::CHECKOUT_BRANCH, cx);
            return;
        };
        if kind == PushType::Push {
            let (remote, refspec) = match &view.branch.upstream {
                Some(up) => (
                    Some(up.remote.clone()),
                    Some(format!("{branch}:{}", up.name)),
                ),
                None => (None, None),
            };
            self.push_head(remote, refspec, mode, branch, window, cx);
            return;
        }
        let mut items: Vec<PickItem> = view
            .remotes
            .iter()
            .filter(|r| r.push_url.is_some())
            .map(|r| {
                PickItem::new(
                    r.name.clone(),
                    PickAction::Remote(RemoteChoice::PushTo {
                        remote: r.name.clone(),
                        branch: branch.clone(),
                        force: mode,
                        set_upstream: false,
                    }),
                )
                .described(r.push_url.clone())
            })
            .collect();
        items.push(PickItem::new(
            strings::ADD_NEW_REMOTE,
            PickAction::Remote(RemoteChoice::AddRemote(AddRemoteThen::PushTo {
                branch: branch.clone(),
                force: mode,
                set_upstream: false,
            })),
        ));
        self.pick(&strings::pick_publish_remote(&branch), items, window, cx);
    }

    /// `push(HEAD)`: to the upstream; a branch without one offers to publish.
    fn push_head(
        &mut self,
        remote: Option<String>,
        refspec: Option<String>,
        mode: ForceMode,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = PushOptions {
            remote,
            refspec,
            force: mode,
            ..PushOptions::default()
        };
        let notify = self.git_settings().show_push_success_notification;
        self.run_remote_result(
            RemoteKind::Push,
            "Pushing".into(),
            // `push` is throttled; `pushTo` and the others are not.
            Some("push"),
            move |repo, p| repo.push(&options, p),
            move |wb, result, window, cx| match result {
                Ok(()) => {
                    if notify {
                        wb.notify_info(strings::PUSHED, cx);
                    }
                }
                Err(err) if err.code() == Some(GitErrorCode::NoUpstreamBranch) => {
                    wb.offer_publish(branch, window, cx)
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// A push of a branch without a remote branch: the question, then the publish flow.
    fn offer_publish(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        // `globalState.get("confirmBranchPublish", true)`.
        let confirm = crate::folder::storage(cx)
            .and_then(|s| s.git_confirm_branch_publish)
            .unwrap_or(true);
        if !confirm {
            return self.git_publish(window, cx);
        }
        self.ask(
            PromptLevel::Warning,
            &strings::confirm_publish(&branch),
            &[strings::OK, strings::OK_DONT_ASK, strings::CANCEL],
            window,
            cx,
            |wb, ix, window, cx| {
                if ix == 1 {
                    crate::folder::update_storage(cx, |s| {
                        s.git_confirm_branch_publish = Some(false)
                    });
                }
                if ix <= 1 {
                    wb.git_publish(window, cx);
                }
            },
        );
    }

    fn do_push(&mut self, options: PushOptions, window: &mut Window, cx: &mut Context<Self>) {
        let notify = self.git_settings().show_push_success_notification;
        self.run_remote(
            RemoteKind::Push,
            "Pushing",
            move |repo, p| repo.push(&options, p),
            move |wb, (), _, cx| {
                if notify {
                    wb.notify_info(strings::PUSHED, cx);
                }
            },
            window,
            cx,
        );
    }

    // ---- publish ----

    /// `git.publish`.
    pub fn git_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, |wb, view, window, cx| {
            let branch = view.branch.name.clone().unwrap_or_default();
            match view.remotes.len() {
                0 => {
                    wb.notify_warning(strings::NO_REMOTES_PUBLISH, cx);
                }
                1 => wb.run_choice_publish(view.remotes[0].name.clone(), branch, window, cx),
                _ => {
                    let mut items: Vec<PickItem> = view
                        .remotes
                        .iter()
                        .map(|r| {
                            PickItem::new(
                                r.name.clone(),
                                PickAction::Remote(RemoteChoice::PushTo {
                                    remote: r.name.clone(),
                                    branch: branch.clone(),
                                    force: ForceMode::None,
                                    set_upstream: true,
                                }),
                            )
                            .described(r.push_url.clone())
                        })
                        .collect();
                    items.push(PickItem::new(
                        strings::ADD_NEW_REMOTE,
                        PickAction::Remote(RemoteChoice::AddRemote(AddRemoteThen::PushTo {
                            branch: branch.clone(),
                            force: ForceMode::None,
                            set_upstream: true,
                        })),
                    ));
                    wb.pick(&strings::pick_publish_remote(&branch), items, window, cx);
                }
            }
        });
    }

    fn run_choice_publish(
        &mut self,
        remote: String,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_remote_choice(
            RemoteChoice::PushTo {
                remote,
                branch,
                force: ForceMode::None,
                set_upstream: true,
            },
            window,
            cx,
        );
    }

    // ---- sync ----

    /// `git.sync` and `git.syncRebase` (`_sync`).
    pub fn git_sync(&mut self, rebase: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, move |wb, view, window, cx| {
            let Some(up) = view.branch.upstream.clone() else {
                // No upstream (or none checked out): the push flow, which offers to publish.
                return wb.push_flow(PushType::Push, false, view, window, cx);
            };
            let read_only = view
                .remotes
                .iter()
                .find(|r| r.name == up.remote)
                .is_some_and(|r| r.is_read_only);
            let settings = wb.git_settings();
            let rebase = rebase || settings.rebase_when_sync;
            let branch = view.branch.name.clone();
            let up = up.clone();
            if !read_only && settings.confirm_sync {
                wb.ask(
                    PromptLevel::Warning,
                    &strings::confirm_sync(&up.remote, &up.name),
                    &[strings::OK, strings::OK_DONT_SHOW, strings::CANCEL],
                    window,
                    cx,
                    move |wb, ix, window, cx| match ix {
                        0 => wb.start_sync(rebase, branch, up.remote.clone(), window, cx),
                        1 => {
                            wb.write_git_setting(CONFIRM_SYNC, false, window, cx);
                            wb.start_sync(rebase, branch, up.remote.clone(), window, cx)
                        }
                        _ => {}
                    },
                );
            } else {
                wb.start_sync(rebase, branch, up.remote.clone(), window, cx);
            }
        });
    }

    /// `Repository._sync`: `fetch --all` when asked, the question about a rebased branch, then
    /// the pull and the push.
    fn start_sync(
        &mut self,
        rebase: bool,
        branch_name: Option<String>,
        remote: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.git_settings();
        let (fetch, prune, ignore) = (
            settings.fetch_on_pull,
            settings.prune_on_fetch,
            settings.ignore_rebase_warning,
        );
        self.run_remote_throttled(
            Some("sync"),
            RemoteKind::Sync,
            "Syncing",
            move |repo, p| {
                if fetch {
                    repo.fetch(
                        &FetchOptions {
                            all: true,
                            prune,
                            ..FetchOptions::default()
                        },
                        p,
                    )?;
                }
                if ignore {
                    Ok(false)
                } else {
                    repo.maybe_rebased()
                }
            },
            move |wb, rebased, window, cx| {
                if !rebased {
                    return wb.sync_now(rebase, false, remote.clone(), window, cx);
                }
                wb.ask_rebased(
                    branch_name,
                    move |wb, ix, window, cx| match ix {
                        0 => {
                            wb.write_git_setting(IGNORE_REBASE_WARNING, true, window, cx);
                            wb.sync_now(rebase, false, remote.clone(), window, cx)
                        }
                        1 => wb.sync_now(rebase, false, remote.clone(), window, cx),
                        // "Don't Pull": the push still runs.
                        _ => wb.sync_now(rebase, true, remote.clone(), window, cx),
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn sync_now(
        &mut self,
        rebase: bool,
        skip_pull: bool,
        remote: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.git_settings();
        let options = SyncOptions {
            rebase,
            fetch_on_pull: false,
            prune_on_fetch: settings.prune_on_fetch,
            pull_tags: settings.pull_tags,
            follow_tags: settings.follow_tags_when_sync,
            auto_stash: settings.auto_stash,
            skip_pull,
        };
        let retry = (options.clone(), remote);
        // C2 N-3: the cancellable notification wraps the pull phase only (GE 542076).
        let (pulled_tx, pulled) = futures::channel::oneshot::channel::<CancelToken>();
        cx.spawn_in(window, async move |this, cx| {
            // Sent from the operation's thread when its pull is over, with the operation's
            // token; dropped unsent when it never got that far, and then the operation's end
            // closes the notification. Only that operation's notification closes.
            if let Ok(op_token) = pulled.await {
                update_workbench(&this, cx, |wb, _, cx| wb.end_sync_notice(&op_token, cx)).await;
            }
        })
        .detach();
        self.run_remote_result(
            RemoteKind::Sync,
            "Syncing".into(),
            None,
            move |repo, p| {
                let op_token = p.cancel.clone();
                repo.sync_with(&options, p, move || {
                    let _ = pulled_tx.send(op_token);
                })
            },
            move |wb, result, window, cx| match result {
                Ok(_) => {}
                Err(err) if err.code() == Some(GitErrorCode::TagConflict) => {
                    let again_remote = retry.1.clone();
                    wb.handle_tag_conflict(err, Some(retry.1), window, cx, move |wb, window, cx| {
                        wb.sync_now(retry.0.rebase, retry.0.skip_pull, again_remote, window, cx)
                    })
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    // ---- remotes ----

    /// `git.addRemote`: the URL, then the name, then `remote add` and a fetch of it.
    pub fn git_add_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_remote(AddRemoteThen::Nothing, window, cx);
    }

    fn add_remote(&mut self, then: AddRemoteThen, window: &mut Window, cx: &mut Context<Self>) {
        self.show_input_box(
            strings::URL_PLACEHOLDER,
            strings::URL_PLACEHOLDER,
            InputPurpose::RemoteUrl { then },
            window,
            cx,
        );
    }

    /// The URL box was submitted: ask for the name.
    pub(crate) fn remote_url_entered(
        &mut self,
        url: String,
        then: AddRemoteThen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = url.trim().to_string();
        if url.is_empty() {
            return;
        }
        let existing: Vec<String> = self
            .scm
            .repository()
            .cloned()
            .and_then(|r| r.remotes().ok())
            .map(|r| r.into_iter().map(|r| r.name).collect())
            .unwrap_or_default();
        self.show_input_box(
            strings::NAME_PLACEHOLDER,
            strings::NAME_PROMPT,
            InputPurpose::RemoteName {
                url,
                existing,
                then,
            },
            window,
            cx,
        );
    }

    /// The name box was submitted: `remote add`, `fetch <remote>`, then what was asked after.
    pub(crate) fn remote_name_entered(
        &mut self,
        name: &str,
        url: String,
        existing: &[String],
        then: AddRemoteThen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sanitized = sanitize_remote_name(name);
        if sanitized.is_empty() || existing.iter().any(|e| e == name) {
            return;
        }
        let remote = sanitized.clone();
        self.run_remote(
            RemoteKind::Fetch,
            "Adding remote",
            move |repo, p| {
                repo.add_remote(&sanitized, &url)?;
                repo.fetch(
                    &FetchOptions {
                        remote: Some(sanitized.clone()),
                        ..FetchOptions::default()
                    },
                    p,
                )
            },
            move |wb, (), window, cx| {
                if let AddRemoteThen::PushTo {
                    branch,
                    force,
                    set_upstream,
                } = then
                {
                    wb.run_remote_choice(
                        RemoteChoice::PushTo {
                            remote,
                            branch,
                            force,
                            set_upstream,
                        },
                        window,
                        cx,
                    );
                }
            },
            window,
            cx,
        );
    }

    /// `git.removeRemote`.
    pub fn git_remove_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_repo_view(window, cx, |wb, view, window, cx| {
            if view.remotes.is_empty() {
                wb.notify_error(strings::NO_REMOTES, cx);
                return;
            }
            let items = view
                .remotes
                .iter()
                .map(|r| {
                    PickItem::new(
                        format!("$(cloud) {}", r.name),
                        PickAction::Remote(RemoteChoice::RemoveRemote(r.name.clone())),
                    )
                    .described(r.fetch_url.clone())
                })
                .collect();
            wb.pick(strings::PICK_REMOTE_REMOVE, items, window, cx);
        });
    }

    /// `git.showOutput`.
    pub fn git_show_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_output_channel(&ChannelId(GIT_CHANNEL.into()), window, cx);
    }
}

/// The text of a remote name box for `text`: VS Code's validation, else the prompt.
pub fn remote_name_message(text: &str, existing: &[String]) -> String {
    if text.is_empty() {
        strings::NAME_PROMPT.into()
    } else if sanitize_remote_name(text).is_empty() {
        strings::NAME_INVALID.into()
    } else if existing.iter().any(|e| e == text) {
        strings::remote_exists(text)
    } else {
        strings::NAME_PROMPT.into()
    }
}

pub fn register_git_remote_commands(reg: &mut Registry<AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let rows: [(&str, Run); 19] = [
        ("git.fetch", |wb, w, cx| wb.git_fetch(w, cx)),
        ("git.fetchPrune", |wb, w, cx| wb.git_fetch_all(true, w, cx)),
        ("git.fetchAll", |wb, w, cx| wb.git_fetch_all(false, w, cx)),
        ("git.pull", |wb, w, cx| wb.git_pull(false, w, cx)),
        ("git.pullRebase", |wb, w, cx| wb.git_pull(true, w, cx)),
        ("git.pullFrom", |wb, w, cx| wb.git_pull_from(w, cx)),
        ("git.push", |wb, w, cx| {
            wb.git_push(PushType::Push, false, w, cx)
        }),
        ("git.pushForce", |wb, w, cx| {
            wb.git_push(PushType::Push, true, w, cx)
        }),
        ("git.pushTo", |wb, w, cx| {
            wb.git_push(PushType::PushTo, false, w, cx)
        }),
        ("git.pushToForce", |wb, w, cx| {
            wb.git_push(PushType::PushTo, true, w, cx)
        }),
        ("git.pushWithTags", |wb, w, cx| {
            wb.git_push(PushType::FollowTags, false, w, cx)
        }),
        ("git.pushWithTagsForce", |wb, w, cx| {
            wb.git_push(PushType::FollowTags, true, w, cx)
        }),
        ("git.pushTags", |wb, w, cx| {
            wb.git_push(PushType::Tags, false, w, cx)
        }),
        ("git.sync", |wb, w, cx| wb.git_sync(false, w, cx)),
        ("git.syncRebase", |wb, w, cx| wb.git_sync(true, w, cx)),
        ("git.publish", |wb, w, cx| wb.git_publish(w, cx)),
        ("git.addRemote", |wb, w, cx| wb.git_add_remote(w, cx)),
        ("git.removeRemote", |wb, w, cx| wb.git_remove_remote(w, cx)),
        ("git.showOutput", |wb, w, cx| wb.git_show_output(w, cx)),
    ];
    for (id, run) in rows {
        let title = COMMANDS
            .iter()
            .find(|(c, _, _)| *c == id)
            .map(|(_, t, _)| *t)
            .expect("a listed command");
        register(reg, id, title, Some("Git"), run);
    }
    for (ix, command) in ANSWER_COMMANDS.into_iter().enumerate() {
        register(
            reg,
            command,
            "Answer Git Question",
            None,
            move |wb, window, cx| wb.answer_question(ix, window, cx),
        );
    }
    register(
        reg,
        CANCEL_COMMAND,
        "Cancel Git Operation",
        None,
        |wb, _, _| wb.cancel_remote_op(),
    );
    register(
        reg,
        crate::git_clone::CANCEL_CLONE_COMMAND,
        "Cancel Git Clone",
        None,
        |wb, _, _| wb.cancel_clone(),
    );
}
