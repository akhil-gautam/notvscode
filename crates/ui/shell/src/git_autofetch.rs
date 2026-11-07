//! `git.autofetch` and `git.autofetchPeriod` (git ext 1.141.0 `AutoFetcher`,
//! `extensions/git/dist/main.js` offset 451175): while `git.autofetch` is `true` or `"all"`, a
//! silent `git fetch` (`fetch --all` for `"all"`) runs when the window is focused and no git
//! operation runs (an unfocused window or a busy repository is looked at again when the focus
//! changes or the operation ends, never on a timer), then waits `git.autofetchPeriod` seconds
//! (default 180). An authentication
//! failure stops it until `git.autofetch` itself changes (`AutoFetcher.disable`); a status
//! refresh, another setting or a focus change does not start it again. Off by default.
//!
//! After the first successful remote operation of a window's session with `git.autofetch` off,
//! (once: the bundle's `once`, so "Ask Me Later" means the next session) an information message
//! asks whether to turn it on ("Yes" writes the user setting; "No", or closing the message,
//! and "Yes" remember the answer; "Ask Me Later" does not).
//!
//! Deviations: a setting of `false` still asks (as the bundle does) but "No" writes nothing; a
//! changed period applies after the wait in progress; the period is at least one second.
use crate::{documents::update_workbench, git_remote::RemoteKind, workbench::Workbench};
use gpui::{Context, Task, Window};
use nv_scm::{Autofetch, FetchOptions, GitErrorCode};
use nv_workspace::notifications::Severity;
use std::time::Duration;

pub mod strings {
    pub const QUESTION: &str = "Would you like {0} to [periodically run \"git fetch\"]({1})?";
    pub const LINK: &str = "https://go.microsoft.com/fwlink/?linkid=865294";
    pub const YES: &str = "Yes";
    pub const NO: &str = "No";
    pub const ASK_ME_LATER: &str = "Ask Me Later";
}

/// The default `git.autofetchPeriod` is 180 seconds; below one second it is one.
pub fn period(secs: u64) -> Duration {
    Duration::from_secs(secs.max(1))
}

/// The running autofetch loop of a window; dropping it stops the loop.
pub struct AutofetchRun {
    _task: Task<()>,
}

/// What the loop does next.
enum Step {
    /// Autofetch is off or there is no repository: the loop ends.
    Stop,
    /// Not focused or busy: look again when the receiver fires (the window's focus changes or
    /// an operation ends; see [`Workbench::wake_autofetch`]), not on a timer.
    Wait(futures::channel::oneshot::Receiver<()>),
    /// A fetch started; the receiver fires when it ends (with whether git refused the login).
    Fetching(futures::channel::oneshot::Receiver<bool>),
}

impl Workbench {
    /// Start or stop the autofetch loop to match `git.autofetch` and the repository. Called
    /// when the settings apply and when the repository opens.
    pub fn autofetch_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.git_settings().autofetch != Autofetch::Off
            && !self.scm.autofetch_auth_stopped
            && self.git_allowed()
            && self.scm.repository().is_some();
        if !wanted {
            self.scm.autofetch = None;
            return;
        }
        if self.scm.autofetch.is_some() {
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                let step =
                    update_workbench(&this, cx, |wb, window, cx| wb.autofetch_step(window, cx))
                        .await;
                match step {
                    None | Some(Step::Stop) => return,
                    // Woken (or the sender replaced) either way: look again.
                    Some(Step::Wait(wake)) => {
                        let _ = wake.await;
                    }
                    Some(Step::Fetching(done)) => {
                        // Cancelled (the sender dropped) counts as finished.
                        if done.await == Ok(true) {
                            update_workbench(&this, cx, |wb, _, _| {
                                wb.scm.autofetch = None;
                                wb.scm.autofetch_auth_stopped = true;
                            })
                            .await;
                            return;
                        }
                        let secs = update_workbench(&this, cx, |wb, _, _| {
                            wb.git_settings().autofetch_period_secs
                        })
                        .await;
                        let Some(secs) = secs else { return };
                        executor.timer(period(secs)).await;
                    }
                }
            }
        });
        self.scm.autofetch = Some(AutofetchRun { _task: task });
    }

    /// `onConfiguration`: a changed `git.autofetch` (and only that) lifts an authentication
    /// stop. Called when the settings apply, before [`autofetch_sync`](Self::autofetch_sync).
    pub(crate) fn autofetch_setting_applied(&mut self) {
        let now = self.git_settings().autofetch;
        if self.scm.autofetch_seen != Some(now) {
            self.scm.autofetch_seen = Some(now);
            self.scm.autofetch_auth_stopped = false;
        }
    }

    fn autofetch_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Step {
        self.scm.autofetch_steps += 1;
        let settings = self.git_settings();
        if settings.autofetch == Autofetch::Off
            || !self.git_allowed()
            || self.scm.repository().is_none()
        {
            self.scm.autofetch = None;
            return Step::Stop;
        }
        // `whenIdleAndFocused`.
        if !window.is_window_active()
            || self.scm.remote_op.is_some()
            || self.scm.local_op.is_some()
            || self.scm.clone_op.is_some()
        {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.scm.autofetch_wake = Some(tx);
            return Step::Wait(rx);
        }
        let all = settings.autofetch == Autofetch::All;
        let prune = settings.prune_on_fetch;
        let (tx, rx) = futures::channel::oneshot::channel();
        self.start_remote_op(
            RemoteKind::Fetch,
            "Fetching".to_string(),
            true,
            // `fetchDefault({silent: true})` (or `fetchAll`); it never waits in the queue.
            Some(if all { "fetchAll" } else { "fetchDefault" }),
            move |repo, p| {
                repo.fetch(
                    &FetchOptions {
                        all,
                        prune,
                        ..FetchOptions::default()
                    },
                    p,
                )
            },
            move |_, result, _, _| {
                let denied = result
                    .err()
                    .is_some_and(|e| e.code() == Some(GitErrorCode::AuthenticationFailed));
                let _ = tx.send(denied);
            },
            window,
            cx,
        );
        Step::Fetching(rx)
    }

    /// `whenIdleAndFocused`'s events (`onDidFocus`, `onDidRunOperation`): the window's focus
    /// changed or an operation ended, so a waiting autofetch loop looks again.
    pub(crate) fn wake_autofetch(&mut self) {
        if let Some(tx) = self.scm.autofetch_wake.take() {
            let _ = tx.send(());
        }
    }

    /// How many times the autofetch loop has looked at the window and the repository.
    #[doc(hidden)]
    pub fn autofetch_steps_for_test(&self) -> usize {
        self.scm.autofetch_steps
    }

    /// `onFirstGoodRemoteOperation`: a remote operation succeeded.
    pub(crate) fn autofetch_first_good_operation(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.scm.autofetch_asked, true) {
            return;
        }
        let informed = crate::folder::storage(cx).is_some_and(|s| s.git_autofetch_informed);
        let enabled = self.git_settings().autofetch != Autofetch::Off;
        if enabled && !informed {
            crate::folder::update_storage(cx, |s| s.git_autofetch_informed = true);
        }
        if enabled || informed || self.scm.question.is_some() {
            return;
        }
        let message = strings::QUESTION
            .replace("{0}", crate::trust::strings::APP_NAME)
            .replace("{1}", strings::LINK);
        self.ask_notification(
            Severity::Info,
            &message,
            &[strings::YES, strings::NO, strings::ASK_ME_LATER],
            1,
            |wb, index, window, cx| {
                if index == 0 {
                    wb.write_git_setting("git.autofetch", true, window, cx);
                }
                if index != 2 {
                    crate::folder::update_storage(cx, |s| s.git_autofetch_informed = true);
                }
            },
            cx,
        );
    }
}
