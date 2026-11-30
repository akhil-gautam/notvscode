//! `git.clone` and `git.cloneRecursive` (git ext 1.141.0 `CommandCenter.clone`, `cloneRecursive`
//! and the clone manager `Ly`, `extensions/git/dist/main.js` offsets 622483 and 753464): the
//! repository URL, the folder to clone into, a cancellable progress notification, and what
//! `git.openAfterClone` does with the result. The clone runs on the background executor in its
//! own process group ([`nv_scm::clone::clone`]); cancelling it kills the group.
//!
//! Deviations: gpui's folder panel has no title and no starting folder, so
//! `git.defaultCloneDirectory` and "Choose a folder to clone {0} into" are not used; "Add to
//! Workspace" waits for multi-root workspaces, so the prompt never offers it; one clone runs at a
//! time in a window.
use crate::{
    documents::update_workbench, git_remote::strings as remote_strings, globals::AppHandler,
    quick_input::InputPurpose, scm::register, workbench::Workbench,
};
use futures::StreamExt;
use gpui::{Context, PathPromptOptions, PromptLevel, Task, Window};
use nv_command::Registry;
use nv_keymap::WhenExpr;
use nv_process::CancelToken;
use nv_scm::{
    OpenAfterClone, Progress, ScmError,
    clone::{CloneOptions, clone, progress_of},
};
use nv_workspace::notifications::{
    Action, Actions, NotificationId, NotificationSpec, Progress as NotifyProgress, Severity,
};
use regex::Regex;
use std::{
    path::PathBuf,
    sync::{LazyLock, OnceLock},
    time::{Duration, Instant},
};

/// The bundle's strings, verbatim.
pub mod strings {
    /// git-base `pickRemoteSource`'s row for the typed text (`urlLabel` of the clone call).
    pub const URL_ITEM: &str = "Clone from URL";
    /// The folder panel's button (`openLabel`).
    pub const SELECT_DESTINATION: &str = "Select as Repository Destination";
    pub const OPEN_REPOSITORY: &str = "Would you like to open the repository?";
    pub const OPEN: &str = "Open";
    pub const OPEN_IN_NEW_WINDOW: &str = "Open in New Window";

    pub fn cloning(url: &str) -> String {
        format!("Cloning git repository \"{url}\"...")
    }
}

/// How long a progress notification stays at least (`Promise.all([Bi(800), promise])` of the
/// workbench's `withNotificationProgress`, for a progress with no `delay`).
pub const NOTIFICATION_MIN: Duration = Duration::from_millis(800);

/// `git.clone` and `git.cloneRecursive`, with the palette's `when` (git ext `package.json`).
pub const COMMANDS: [(&str, &str); 2] = [
    ("git.clone", "Clone"),
    ("git.cloneRecursive", "Clone (Recursive)"),
];
pub const PALETTE_WHEN: &str = "config.git.enabled && !git.missing";

/// The command behind the Cancel button of the clone's progress notification (the sync
/// notification's is `git_remote::CANCEL_COMMAND`: each cancels only its own operation).
pub const CANCEL_CLONE_COMMAND: &str = "nv.git.cancelClone";

/// A clone asked while another runs.
pub(crate) struct QueuedClone {
    url: String,
    parent: PathBuf,
    recursive: bool,
    /// Its progress notification, shown while it waits.
    notification: Option<NotificationId>,
}

/// The clone in flight (at most one per window).
pub struct CloneOp {
    cancel: CancelToken,
    notification: Option<NotificationId>,
    started: Instant,
    /// Takes the progress up for the notification; dropped with the operation.
    _progress: Task<()>,
}

/// A window that goes with a clone running cancels it: git and its children are killed.
impl Drop for CloneOp {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// What `git.openAfterClone` decides (`doPostCloneAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostClone {
    ThisWindow,
    NewWindow,
    /// The setting says nothing: ask.
    Ask,
}

/// The action for `setting` when a folder is, or is not, open in this window.
pub fn post_clone_action(setting: OpenAfterClone, folder_open: bool) -> PostClone {
    match setting {
        OpenAfterClone::Always => PostClone::ThisWindow,
        OpenAfterClone::AlwaysNewWindow => PostClone::NewWindow,
        OpenAfterClone::WhenNoFolderOpen if !folder_open => PostClone::ThisWindow,
        OpenAfterClone::WhenNoFolderOpen | OpenAfterClone::Prompt => PostClone::Ask,
    }
}

static GIT_CLONE_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^git\s+clone\s+").expect("fixed"));

/// What was typed as a URL: trimmed, with a leading `git clone ` removed (`e.trim().replace(
/// /^git\s+clone\s+/, "")`); empty means nothing was asked for.
pub fn clean_url(text: &str) -> String {
    GIT_CLONE_PREFIX.replace(text.trim(), "").into_owned()
}

impl Workbench {
    /// `git.clone` / `git.cloneRecursive`: ask for the URL.
    pub fn git_clone(&mut self, recursive: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_url_box(InputPurpose::CloneUrl { recursive }, window, cx);
    }

    /// The URL box was submitted: ask for the folder to clone into.
    pub(crate) fn clone_url_entered(
        &mut self,
        text: &str,
        recursive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = clean_url(text);
        if url.is_empty() || !self.git_allowed() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(strings::SELECT_DESTINATION.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(parent) = paths.into_iter().next() else {
                return;
            };
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.start_clone(url, parent, recursive, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Clone `url` into a folder of `parent`, with the progress notification and its Cancel
    /// button; then `git.openAfterClone`.
    #[doc(hidden)]
    pub fn start_clone(
        &mut self,
        url: String,
        parent: PathBuf,
        recursive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scm.clone_op.is_some() {
            // It waits its turn (the extension refuses nothing; see FW-4), with its progress
            // notification shown at once, as each clone of the extension shows its own
            // (G2F1 M-7). Its Cancel takes it out of the queue.
            let notification = self.clone_notification(&url, cx);
            self.scm.queued_clones.push_back(QueuedClone {
                url,
                parent,
                recursive,
                notification,
            });
            cx.notify();
            return;
        }
        self.run_clone(url, parent, recursive, None, window, cx)
    }

    /// The clone's "Cloning git repository" progress notification, with its Cancel button.
    fn clone_notification(&mut self, url: &str, cx: &mut Context<Self>) -> Option<NotificationId> {
        // Shown at once, with a bar that fills as git reports (the extension's first report
        // has no increment, so the bar is indeterminate until the first one).
        self.notify(
            NotificationSpec {
                severity: Some(Severity::Info),
                message: strings::cloning(url),
                progress: Some(NotifyProgress::Infinite),
                actions: Actions {
                    primary: vec![Action {
                        id: "cancel".into(),
                        label: remote_strings::CANCEL.into(),
                        command: Some(CANCEL_CLONE_COMMAND.into()),
                        run: None,
                    }],
                    secondary: Vec::new(),
                },
                ..NotificationSpec::default()
            },
            cx,
        )
    }

    /// Start the clone; `notification` is the one it showed while it waited.
    fn run_clone(
        &mut self,
        url: String,
        parent: PathBuf,
        recursive: bool,
        notification: Option<NotificationId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = CancelToken::new();
        let options = CloneOptions {
            url: url.clone(),
            parent,
            recursive,
            ..CloneOptions::default()
        };
        let scope = self.git_log_scope();
        let (percent, mut percents) = futures::channel::mpsc::unbounded::<u32>();
        let git_cancel = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| {
                let mut previous = 0;
                let mut on_line = |line: &str| {
                    let now = progress_of(line, previous);
                    if now != previous {
                        previous = now;
                        // The window may be gone: nobody reads the percentage then.
                        let _ = percent.unbounded_send(now);
                    }
                };
                clone(
                    &options,
                    &mut Progress {
                        cancel: git_cancel,
                        on_line: &mut on_line,
                    },
                )
            })
        });
        let notification = match notification {
            Some(id) => Some(id),
            None => self.clone_notification(&url, cx),
        };
        let progress = cx.spawn_in(window, async move |this, cx| {
            while let Some(percent) = percents.next().await {
                update_workbench(&this, cx, move |wb, _, cx| wb.clone_progress(percent, cx)).await;
            }
        });
        self.scm.clone_op = Some(CloneOp {
            cancel,
            notification,
            started: Instant::now(),
            _progress: progress,
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.end_clone(cx);
                match result {
                    Ok(dir) => wb.after_clone(dir, window, cx),
                    // The user cancelled: nothing to say.
                    Err(ScmError::Cancelled { .. }) => {}
                    Err(err) => wb.present_git_error(err, window, cx),
                }
                if let Some(next) = wb.scm.queued_clones.pop_front() {
                    wb.run_clone(
                        next.url,
                        next.parent,
                        next.recursive,
                        next.notification,
                        window,
                        cx,
                    );
                }
            })
            .await;
        })
        .detach();
        cx.notify();
    }

    /// The bar of the notification, from git's phases.
    #[doc(hidden)]
    pub fn clone_progress(&mut self, percent: u32, cx: &mut Context<Self>) {
        let Some(id) = self.scm.clone_op.as_ref().and_then(|op| op.notification) else {
            return;
        };
        self.notif.model.update_progress(
            id,
            NotifyProgress::Total {
                total: 100,
                worked: u64::from(percent),
            },
        );
        self.pump_notifications(cx);
        cx.notify();
    }

    /// The running clone's token, for a test that cancels it from another thread (the background
    /// executor of a test runs the clone on the thread that waits for it).
    #[doc(hidden)]
    pub fn clone_cancel_token(&self) -> Option<CancelToken> {
        self.scm.clone_op.as_ref().map(|op| op.cancel.clone())
    }

    /// Stop the clone in flight (the notification's Cancel button): git is asked to stop and
    /// the operation ends as cancelled, showing nothing.
    pub fn cancel_clone(&mut self) {
        if let Some(op) = &self.scm.clone_op {
            op.cancel.cancel();
        }
    }

    /// The Cancel button of clone notification `id`: the clone it belongs to, the running one
    /// or one that waits (which leaves the queue, its notification closed).
    pub(crate) fn cancel_clone_of(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .scm
            .queued_clones
            .iter()
            .position(|q| q.notification == Some(id))
        {
            self.scm.queued_clones.remove(ix);
            self.notif.model.close(id);
            self.pump_notifications(cx);
            cx.notify();
        } else if self
            .scm
            .clone_op
            .as_ref()
            .is_some_and(|op| op.notification == Some(id))
        {
            self.cancel_clone();
        }
    }

    /// The clone is over: its notification closes, after [`NOTIFICATION_MIN`] at the least.
    fn end_clone(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.scm.clone_op.take() else {
            return;
        };
        self.wake_autofetch();
        let Some(id) = op.notification else { return };
        let left = NOTIFICATION_MIN.saturating_sub(op.started.elapsed());
        if left.is_zero() {
            self.notif.model.close(id);
            self.pump_notifications(cx);
            return;
        }
        let executor = cx.background_executor().clone();
        let window = self.window;
        cx.spawn(async move |this, cx| {
            executor.timer(left).await;
            crate::documents::update_workbench_app(&this, window, cx, |wb, cx| {
                wb.notif.model.close(id);
                wb.pump_notifications(cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// `doPostCloneAction`.
    fn after_clone(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let setting = self.git_settings().open_after_clone;
        match post_clone_action(setting, self.folder.is_some()) {
            PostClone::ThisWindow => self.open_folder(dir, window, cx),
            PostClone::NewWindow => self.open_clone_in_new_window(dir, window, cx),
            PostClone::Ask => {
                // `showInformationMessage(.., {modal: true}, "Open", "Open in New Window")`.
                let answer = window.prompt(
                    PromptLevel::Info,
                    strings::OPEN_REPOSITORY,
                    None,
                    &[
                        strings::OPEN,
                        strings::OPEN_IN_NEW_WINDOW,
                        remote_strings::CANCEL,
                    ],
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(ix) = answer.await else { return };
                    update_workbench(&this, cx, move |wb, window, cx| match ix {
                        0 => wb.open_folder(dir, window, cx),
                        1 => wb.open_clone_in_new_window(dir, window, cx),
                        _ => {}
                    })
                    .await;
                })
                .detach();
            }
        }
    }

    fn open_clone_in_new_window(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = Some(window.window_bounds());
        self.open_folder_in_new_window(dir, anchor, window, cx);
    }
}

/// Whether the palette lists `id` under `ctx`.
pub fn palette_lists(id: &str, ctx: &nv_keymap::ContextKeys) -> bool {
    static WHEN: OnceLock<Option<WhenExpr>> = OnceLock::new();
    COMMANDS.iter().any(|(c, _)| *c == id)
        && WHEN
            .get_or_init(|| WhenExpr::parse(PALETTE_WHEN).ok())
            .as_ref()
            .is_some_and(|w| w.eval(ctx))
}

pub fn register_git_clone_commands(reg: &mut Registry<AppHandler>) {
    for (id, title) in COMMANDS {
        let recursive = id == "git.cloneRecursive";
        register(reg, id, title, Some("Git"), move |wb, w, cx| {
            wb.git_clone(recursive, w, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_url_loses_a_leading_git_clone() {
        assert_eq!(
            clean_url("  git clone https://x/y.git  "),
            "https://x/y.git"
        );
        assert_eq!(clean_url("git   clone\thttps://x/y.git"), "https://x/y.git");
        assert_eq!(clean_url("https://x/git clone"), "https://x/git clone");
        assert_eq!(clean_url("git clone "), "git clone");
        assert_eq!(clean_url("   "), "");
    }

    #[test]
    fn open_after_clone_decides_by_setting_and_open_folder() {
        use OpenAfterClone::*;
        for (setting, folder_open, want) in [
            (Always, false, PostClone::ThisWindow),
            (Always, true, PostClone::ThisWindow),
            (AlwaysNewWindow, false, PostClone::NewWindow),
            (AlwaysNewWindow, true, PostClone::NewWindow),
            (WhenNoFolderOpen, false, PostClone::ThisWindow),
            (WhenNoFolderOpen, true, PostClone::Ask),
            (Prompt, false, PostClone::Ask),
            (Prompt, true, PostClone::Ask),
        ] {
            assert_eq!(
                post_clone_action(setting, folder_open),
                want,
                "{setting:?} {folder_open}"
            );
        }
    }
}
