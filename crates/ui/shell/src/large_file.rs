//! The large-file warner (`editor.contrib.largeFileOptimizationsWarner`): when an editor gets
//! a model that is too large for tokenization, an info notification says which features are
//! off and offers "Forcefully Enable Features" and "Don't Show Again".
use crate::{documents::DocId, workbench::Workbench};
use gpui::{App, Context, Global};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use nv_workspace::notifications::{Action, Actions, NotificationId, NotificationSpec, Severity};
use std::{collections::HashSet, rc::Rc};

use crate::globals::AppHandler;

pub const NOTICE_ID: &str = "editor.contrib.largeFileOptimizationsWarner";
pub const FORCE_ENABLE_COMMAND: &str = "_editor.contrib.largeFileOptimizationsWarner.forceEnable";
pub const NEVER_SHOW_AGAIN_COMMAND: &str =
    "_editor.contrib.largeFileOptimizationsWarner.neverShowAgain";

/// The ids of the notices "Don't Show Again" was chosen for. VS Code keeps them in the
/// application storage; here they last for the session.
#[derive(Default)]
struct Dismissed(HashSet<String>);
impl Global for Dismissed {}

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
        id: Some(NOTICE_ID.to_string()),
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

fn dismissed(cx: &App) -> bool {
    cx.try_global::<Dismissed>()
        .is_some_and(|d| d.0.contains(NOTICE_ID))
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
            cx.default_global::<Dismissed>()
                .0
                .insert(NOTICE_ID.to_string());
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
            Workbench::update_active(cx, |wb, _, cx| {
                match crate::settings::write_user_setting(
                    cx,
                    "editor.largeFileOptimizations",
                    "false",
                ) {
                    Ok(()) => {
                        wb.notify_info(
                            "Please reopen file in order for this setting to take effect.",
                            cx,
                        );
                    }
                    Err(err) => {
                        wb.notify_error(err, cx);
                    }
                }
            })
        }),
    )
    .expect("the force-enable command is unique");
}
