//! Save failures (the bundle's `TextFileSaveErrorHandler.onSaveError`), Revert File and
//! Toggle Auto Save. A failed save shows an error notification, one per file (keyed, so a
//! second failure replaces it, and closed when the file is saved or reverted), whose buttons
//! are, in order: for a read-only file Overwrite, Save As..., Revert; otherwise Retry,
//! Save As..., Revert. The "Retry as Admin/Sudo..." variants are not offered (there is no
//! privileged writer here: documented deviation).
use crate::{
    documents::DocId,
    workbench::{MessageSource, Workbench},
};
use gpui::{Context, Window};
use nv_fs::FsError;
use nv_workspace::notifications::{
    Action, ActionRun, Actions, DocumentAction, NotificationSpec, Severity,
};
use std::path::Path;

/// nls: "Failed to save '{0}': File is read-only. Select 'Overwrite' to attempt to make it
/// writeable."
pub const READ_ONLY: &str =
    "File is read-only. Select 'Overwrite' to attempt to make it writeable.";
pub const OVERWRITE: &str = "Overwrite";
pub const RETRY: &str = "Retry";
pub const SAVE_AS: &str = "Save As...";
pub const REVERT: &str = "Revert";

/// Why a save failed, as far as the notification cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveFailure {
    /// `FILE_READ_ONLY`: the file (or its file system) is read-only.
    ReadOnly,
    /// `FILE_PERMISSION_DENIED`: reported like any other error here (no admin retry).
    PermissionDenied,
    /// Any other error, with the system's text.
    Other(String),
    /// A save that no retry changes (the text does not fit the encoding, the file is open
    /// read-only because it did not decode, it was renamed): the reason, and no Retry.
    Refused(String),
}

/// A failure from the error alone: a read-only file system is `ReadOnly`, a denied write is
/// `PermissionDenied`. A read-only file's mode is told by [`classify_file`].
pub fn classify(err: &std::io::Error) -> SaveFailure {
    match err.kind() {
        std::io::ErrorKind::ReadOnlyFilesystem => SaveFailure::ReadOnly,
        std::io::ErrorKind::PermissionDenied => SaveFailure::PermissionDenied,
        _ => SaveFailure::Other(os_text(err)),
    }
}

/// [`classify`] for a failed write of `path`: a denied write of a file whose mode says
/// read-only is `ReadOnly`.
pub fn classify_file(err: &std::io::Error, path: &Path) -> SaveFailure {
    match classify(err) {
        SaveFailure::PermissionDenied
            if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) =>
        {
            SaveFailure::ReadOnly
        }
        other => other,
    }
}

/// The system's text for `err` ("Permission denied (os error 13)" without the code).
fn os_text(err: &std::io::Error) -> String {
    let text = err.to_string();
    match text.rfind(" (os error") {
        Some(at) => text[..at].to_string(),
        None => text,
    }
}

/// nls: "Failed to save '{0}': File is read-only. ..." or "Failed to save '{0}': {1}".
pub fn save_error_message(name: &str, failure: &SaveFailure) -> String {
    match failure {
        SaveFailure::ReadOnly => format!("Failed to save '{name}': {READ_ONLY}"),
        SaveFailure::PermissionDenied => {
            format!("Failed to save '{name}': Permission denied")
        }
        SaveFailure::Other(text) | SaveFailure::Refused(text) => {
            format!("Failed to save '{name}': {text}")
        }
    }
}

/// The notification's buttons, in order.
pub fn save_error_actions(failure: &SaveFailure) -> Vec<&'static str> {
    match failure {
        SaveFailure::ReadOnly => vec![OVERWRITE, SAVE_AS, REVERT],
        SaveFailure::Refused(_) => vec![SAVE_AS, REVERT],
        _ => vec![RETRY, SAVE_AS, REVERT],
    }
}

/// What a failed write of the document says to the user.
fn failure_of(err: &FsError) -> SaveFailure {
    match err {
        FsError::Io { path, source } => classify_file(source, path),
        other => SaveFailure::Refused(other.reason()),
    }
}

impl Workbench {
    /// Shows the failed save of document `id` (`onSaveError`).
    pub(crate) fn show_save_error(&mut self, id: DocId, err: &FsError, cx: &mut Context<Self>) {
        let Some(name) = self.doc(id).map(|d| d.file_name()) else {
            return;
        };
        let failure = failure_of(err);
        let run = |action| Some(ActionRun::Document { doc: id, action });
        let primary = save_error_actions(&failure)
            .into_iter()
            .map(|label| Action {
                id: label.to_string(),
                label: label.to_string(),
                command: None,
                run: run(match label {
                    OVERWRITE => DocumentAction::Overwrite,
                    RETRY => DocumentAction::Retry,
                    SAVE_AS => DocumentAction::SaveAs,
                    _ => DocumentAction::Revert,
                }),
            })
            .collect();
        self.notify(
            NotificationSpec {
                id: Some(MessageSource::Save(id).key()),
                severity: Some(Severity::Error),
                message: save_error_message(&name, &failure),
                actions: Actions {
                    primary,
                    secondary: Vec::new(),
                },
                sticky: true,
                ..NotificationSpec::default()
            },
            cx,
        );
    }

    /// A button of a document notification.
    pub(crate) fn run_document_action(
        &mut self,
        id: DocId,
        action: DocumentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            DocumentAction::SkipSaveParticipants { save } => self.skip_save_participants(id, save),
            DocumentAction::Retry => {
                self.save_document(id, false, window, cx).detach();
            }
            DocumentAction::Overwrite => {
                self.unlock_next_write(id);
                self.save_document(id, false, window, cx).detach();
            }
            DocumentAction::SaveAs => {
                self.save_document(id, true, window, cx).detach();
            }
            DocumentAction::Revert => self.revert_document(id, window, cx),
        }
    }

    /// `workbench.action.files.revert`: the active editor's unsaved edits are dropped and
    /// its file is read again. Untitled editors are left out (`hasCapability(Untitled)`).
    pub fn revert_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document().map(|d| d.id) {
            self.revert_document(id, window, cx);
        }
    }

    /// Reverts document `id` (`revert(editors, {force: true})`).
    pub(crate) fn revert_document(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc(id).is_none_or(|d| d.path.is_none()) {
            return;
        }
        self.clear_message(&MessageSource::Save(id));
        self.reload_document(id, true, window, cx);
    }

    /// `workbench.action.toggleAutoSave`: `afterDelay`, `onFocusChange` and `onWindowChange`
    /// turn it `off`; anything else turns it `afterDelay`. Written to the user's settings.
    pub fn toggle_auto_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let now = self
            .settings
            .value("files.autoSave")
            .and_then(|v| v.as_str().map(str::to_string));
        let next = match now.as_deref() {
            Some("afterDelay" | "onFocusChange" | "onWindowChange") => "off",
            _ => "afterDelay",
        };
        if let Err(err) =
            crate::settings::write_user_setting(cx, "files.autoSave", &format!("\"{next}\""))
        {
            self.show_error(format!("Unable to write to user settings. {err}"));
            cx.notify();
        }
    }

    /// Whether `files.autoSave` may save document `id` now: not outside the folder with
    /// `autoSaveWorkspaceFilesOnly`, not while it has errors with `autoSaveWhenNoErrors`
    /// (`getAutoSaveMode`).
    pub(crate) fn auto_save_allowed(&self, id: DocId) -> bool {
        let files = &self.settings.settings().files;
        let Some(doc) = self.doc(id) else {
            return false;
        };
        let Some(path) = &doc.path else { return false };
        if files.auto_save_workspace_files_only
            && !self.folder.as_deref().is_some_and(|f| path.starts_with(f))
        {
            return false;
        }
        if files.auto_save_when_no_errors
            && self.diagnostics().is_some_and(|store| {
                store
                    .markers(path)
                    .iter()
                    .any(|m| m.severity == nv_lsp::diagnostics::Severity::Error)
            })
        {
            return false;
        }
        true
    }
}
