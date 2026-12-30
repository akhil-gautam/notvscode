//! The large-file warner (`editor.contrib.largeFileOptimizationsWarner`): when an editor gets
//! a model that is too large for tokenization, an info notification says which features are
//! off and offers "Forcefully Enable Features" and "Don't Show Again".
use crate::{documents::DocId, workbench::Workbench};
use gpui::{App, Context};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use nv_workspace::notifications::{Action, Actions, NotificationId, NotificationSpec, Severity};
use std::rc::Rc;

use crate::globals::AppHandler;

/// The `neverShowAgain.id` of the notice: its key in the storage (the notice itself has no id,
/// so two files get two notices).
pub const NOTICE_ID: &str = "editor.contrib.largeFileOptimizationsWarner";
/// nls 1150: `FindReplaceController.replaceAll` when `isTooLargeForHeapOperation` (WB 2980024).
pub const REPLACE_ALL_TOO_LARGE: &str = "The file is too large to perform a replace all operation.";
pub const FORCE_ENABLE_COMMAND: &str = "_editor.contrib.largeFileOptimizationsWarner.forceEnable";
pub const NEVER_SHOW_AGAIN_COMMAND: &str =
    "_editor.contrib.largeFileOptimizationsWarner.neverShowAgain";

/// nls 16970 (the bundle's 1.141.0 index; the plan's 16021 is stale).
pub fn notice_message(file_name: &str) -> String {
    format!(
        "{file_name}: tokenization, wrapping, folding, codelens, word highlighting and sticky scroll have been turned off for this large file in order to reduce memory usage and avoid freezing or crashing."
    )
}

pub fn large_file_notification(file_name: &str) -> NotificationSpec {
    let action = |id: &str, label: &str, command: &str| Action {
        id: id.to_string(),
        label: label.to_string(),
        command: Some(command.to_string()),
        run: None,
    };
    NotificationSpec {
        severity: Some(Severity::Info),
        message: notice_message(file_name),
        actions: Actions {
            primary: vec![
                action(
                    "neverShowAgain",
                    "Don't Show Again",
                    NEVER_SHOW_AGAIN_COMMAND,
                ),
                action(
                    "forceEnable",
                    "Forcefully Enable Features",
                    FORCE_ENABLE_COMMAND,
                ),
            ],
            secondary: Vec::new(),
        },
        ..NotificationSpec::default()
    }
}

/// "Don't Show Again" was chosen, now or in an earlier launch (`storageService.getBoolean`).
fn dismissed(cx: &App) -> bool {
    crate::folder::storage(cx).is_some_and(|s| s.is_never_show_again(NOTICE_ID))
}

impl Workbench {
    /// Shows the notice for `file_name`; `None` after "Don't Show Again".
    pub fn show_large_file_notice(
        &mut self,
        file_name: &str,
        cx: &mut Context<Self>,
    ) -> Option<NotificationId> {
        if dismissed(cx) {
            return None;
        }
        self.notify(large_file_notification(file_name), cx)
    }

    /// The warner's notice for the document an editor event came from.
    pub(crate) fn warn_large_file(&mut self, id: DocId, cx: &mut Context<Self>) {
        // Never mid-load (a streamed file's head is already marked large).
        if self.doc(id).is_none_or(|d| d.loading) {
            return;
        }
        let name = self.doc(id).map(|d| d.file_name());
        if let Some(name) = name {
            self.show_large_file_notice(&name, cx);
        }
    }
}

/// `_editor.contrib.largeFileOptimizationsWarner.*`: the two buttons of the notice. They are
/// internal (the id starts with `_`), so they are not in the palette.
pub fn register_large_file_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        CommandMeta {
            id: CommandId(NEVER_SHOW_AGAIN_COMMAND),
            title: "Don't Show Again",
            category: None,
        },
        Rc::new(|_: &Args, _window, cx| {
            // `storageService.store(id, true, APPLICATION, MACHINE)`.
            crate::folder::update_storage(cx, |s| s.set_never_show_again(NOTICE_ID));
        }),
    )
    .expect("the never-show-again command is unique");
    reg.register(
        CommandMeta {
            id: CommandId(FORCE_ENABLE_COMMAND),
            title: "Forcefully Enable Features",
            category: None,
        },
        Rc::new(|_: &Args, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                if wb
                    .write_user_setting("editor.largeFileOptimizations", false.into(), window, cx)
                    .is_ok()
                {
                    wb.notify_info(
                        "Please reopen file in order for this setting to take effect.",
                        cx,
                    );
                }
            })
        }),
    )
    .expect("the force-enable command is unique");
}
