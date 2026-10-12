//! Workspace Trust through the folder lifecycle: the startup dialog rules
//! (`security.workspace.trust.startupPrompt`) and the decision on files outside the trusted
//! set (`security.workspace.trust.untrustedFiles`), with the dialog that asks.
use crate::dialog::DialogAnswer;
use crate::folder::{self, update_storage};
use crate::trust::{canonical_folder, canonical_or_self, open_files_dialog_spec};
use crate::workbench::Workbench;
use futures::channel::oneshot;
use gpui::{App, Context, Task, Window};
use nv_settings::{StartupPrompt, UntrustedFiles};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupDecision {
    Indicators,
    Modal,
}

/// `showModalOnStart` minus the trusted case: whether the startup dialog shows, or the
/// status entry (and the banner, if the setting says so) alone tell the user.
pub fn startup_decision(
    can_set: bool,
    transient: bool,
    empty_window: bool,
    prompt: StartupPrompt,
    shown_before: bool,
) -> StartupDecision {
    if !can_set || transient || empty_window {
        return StartupDecision::Indicators;
    }
    match prompt {
        StartupPrompt::Never => StartupDecision::Indicators,
        StartupPrompt::Once if shown_before => StartupDecision::Indicators,
        StartupPrompt::Once | StartupPrompt::Always => StartupDecision::Modal,
    }
}

/// What opening files outside the trusted set comes to (`requestOpenFilesTrust`'s answers
/// 1, 2 and 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenFilesTrust {
    Open,
    NewWindow,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntrustedFilesAction {
    Open,
    NewWindow,
    Prompt,
}

/// The table of `requestOpenFilesTrust` before it asks: an untrusted window opens anything;
/// so does one whose files are all trusted; then `security.workspace.trust.untrustedFiles`
/// decides, and `prompt` is settled by an earlier "Open" (`acceptsOutOfWorkspaceFiles`).
pub fn untrusted_files_action(
    workspace_trusted: bool,
    all_files_trusted: bool,
    setting: UntrustedFiles,
    accepts: bool,
) -> UntrustedFilesAction {
    if !workspace_trusted || all_files_trusted {
        return UntrustedFilesAction::Open;
    }
    match setting {
        UntrustedFiles::NewWindow => UntrustedFilesAction::NewWindow,
        UntrustedFiles::Open => UntrustedFilesAction::Open,
        UntrustedFiles::Prompt if accepts => UntrustedFilesAction::Open,
        UntrustedFiles::Prompt => UntrustedFilesAction::Prompt,
    }
}

impl Workbench {
    /// `showModalOnStart`: once the window has focus, ask the user to trust the folder, when
    /// the rules say so. A trusted window, a folder the user cannot decide, an empty window
    /// and the default `security.workspace.trust.startupPrompt` (`never`, in 1.140.0) leave it
    /// to the status entry.
    pub(crate) fn show_modal_on_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_workspace_trusted() {
            return;
        }
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let folders = self.trust_folders();
        let forced = self.trust.forced();
        let (can_set, shown_before) = match folder::storage(cx) {
            Some(s) => (
                s.workspace_trust.can_set_workspace_trust(&folders, forced),
                s.flags(&canonical_folder(&folder)).trust_prompt_shown,
            ),
            None => (false, false),
        };
        let decision = startup_decision(
            can_set,
            false,
            false,
            self.settings.settings().security.startup_prompt,
            shown_before,
        );
        if decision == StartupDecision::Indicators {
            return;
        }
        if window.is_window_active() {
            self.startup_modal_wait = None;
            self.show_startup_trust_dialog(window, cx);
            return;
        }
        // Not focused yet: wait for the first focus.
        if self.startup_modal_wait.is_none() {
            self.startup_modal_wait =
                Some(cx.observe_window_activation(window, |wb, window, cx| {
                    if window.is_window_active() {
                        wb.startup_modal_wait = None;
                        wb.show_modal_on_start(window, cx);
                    }
                }));
        }
    }

    /// The paths are opened with what the user decided about untrusted files.
    fn open_files_action(&self, paths: &[PathBuf], cx: &App) -> UntrustedFilesAction {
        if self.are_startup_files(paths, cx) {
            return UntrustedFilesAction::Open;
        }
        let store = folder::storage(cx).map(|s| &s.workspace_trust);
        let all_trusted = paths.iter().all(|p| {
            canonical_or_self(p)
                .zip(store)
                .is_some_and(|(p, store)| store.is_path_trusted(&p))
        });
        untrusted_files_action(
            self.is_workspace_trusted() && self.is_workspace_trust_enabled(),
            all_trusted,
            self.settings.settings().security.untrusted_files,
            store.is_some_and(|s| s.accepts_out_of_workspace_files(&self.trust_workspace_id())),
        )
    }

    /// Whether `paths` are files this window without a folder was opened with, while it has
    /// no trust decision of its own. They decide its trust then (VS Code's
    /// `_canonicalStartupFiles`, read with a new window's own empty memento), so they open in
    /// it: sending them on would open another window for them, which they would decide the
    /// same way. A window with a stored decision (a restored one) asks as for any file.
    fn are_startup_files(&self, paths: &[PathBuf], cx: &App) -> bool {
        let absolute = |p: &PathBuf| std::path::absolute(p).unwrap_or_else(|_| p.clone());
        let decided = folder::storage(cx).is_some_and(|s| {
            s.workspace_trust
                .stored_empty_window_trust(&self.session.backup_id)
                .is_some()
        });
        self.folder.is_none()
            && !decided
            && !paths.is_empty()
            && paths.iter().all(|p| {
                self.startup_files
                    .iter()
                    .any(|s| absolute(s) == absolute(p))
            })
    }

    /// `requestOpenFilesTrust`: may these files open in this window? Settled by the rules at
    /// once when they can be; otherwise one dialog (shared by requests made while it is open).
    pub fn request_open_files_trust(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<OpenFilesTrust> {
        match self.open_files_action(&paths, cx) {
            UntrustedFilesAction::Open => return Task::ready(OpenFilesTrust::Open),
            UntrustedFilesAction::NewWindow => return Task::ready(OpenFilesTrust::NewWindow),
            UntrustedFilesAction::Prompt => {}
        }
        let (tx, rx) = oneshot::channel();
        if let Some(waiters) = &mut self.trust_prompts.open_files {
            waiters.push(tx);
        } else {
            self.trust_prompts.open_files = Some(vec![tx]);
            let empty_window = self.folder.is_none();
            let answer = self.show_dialog(open_files_dialog_spec(empty_window), window, cx);
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                this.update_in(cx, |wb, _, cx| wb.complete_open_files_trust(&answer, cx))
                    .ok();
            })
            .detach();
        }
        cx.spawn(async move |_, _| rx.await.unwrap_or(OpenFilesTrust::Cancel))
    }

    /// `completeOpenFilesTrustRequest`: Open remembers the acceptance for this workspace;
    /// with "Remember my decision" the choice goes into the user's settings.
    fn complete_open_files_trust(&mut self, answer: &DialogAnswer, cx: &mut Context<Self>) {
        let choice = match answer.button {
            Some(1) => OpenFilesTrust::Open,
            Some(2) => OpenFilesTrust::NewWindow,
            _ => OpenFilesTrust::Cancel,
        };
        if choice == OpenFilesTrust::Open {
            let ws = self.trust_workspace_id();
            update_storage(cx, |s| {
                s.workspace_trust
                    .set_accepts_out_of_workspace_files(&ws, true)
            });
        }
        let remembered = match choice {
            OpenFilesTrust::Open => Some("\"open\""),
            OpenFilesTrust::NewWindow => Some("\"newWindow\""),
            OpenFilesTrust::Cancel => None,
        };
        if let (true, Some(value)) = (answer.checkbox, remembered)
            && let Err(err) = crate::settings::write_user_setting(
                cx,
                "security.workspace.trust.untrustedFiles",
                value,
            )
        {
            self.show_error(err);
        }
        for waiter in self.trust_prompts.open_files.take().unwrap_or_default() {
            waiter.send(choice).ok();
        }
    }

    /// Open `files` in the window once the trust rules allow it: at once when they do, after
    /// the dialog when they ask.
    pub(crate) fn open_files_with_trust(
        &mut self,
        files: Vec<PathBuf>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.open_files_action(&files, cx) {
            UntrustedFilesAction::Open => {
                self.open_trusted_files(files, create_missing, window, cx)
            }
            UntrustedFilesAction::NewWindow => self.open_files_in_new_window(files, window, cx),
            UntrustedFilesAction::Prompt => {
                let task = self.request_open_files_trust(files.clone(), window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let outcome = task.await;
                    crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                        match outcome {
                            OpenFilesTrust::Open => {
                                wb.open_trusted_files(files, create_missing, window, cx)
                            }
                            OpenFilesTrust::NewWindow => {
                                wb.open_files_in_new_window(files, window, cx)
                            }
                            OpenFilesTrust::Cancel => {}
                        }
                    })
                    .await;
                })
                .detach();
            }
        }
    }

    fn open_trusted_files(
        &mut self,
        files: Vec<PathBuf>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for file in &files {
            let file = file.clone();
            update_storage(cx, |s| s.add_recent_file(file));
        }
        self.open_paths(files, create_missing, window, cx);
    }
}
