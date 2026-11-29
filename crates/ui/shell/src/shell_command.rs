//! "Shell Command: Install 'notvscode' command in PATH" and "Uninstall 'notvscode' command
//! from PATH" (plan 7E Task 8; VS Code `installActions`, 1.143.0 `workbench.desktop.main.js`
//! ~19859420, nls 27348–27352). macOS only, as in VS Code.
//!
//! The work is `nv_launch::install`'s; this runs it on the active window: success is an info
//! notification, a failure an error notification, a cancelled privileges box nothing (T8-02).
//! Where the link goes, where the bundle is and how privileges are asked for come from the
//! [`ShellCommandEnv`] global (T8-07). The app sets the production one at startup; nothing
//! here has a default, so a test that forgets its own fails loudly instead of running
//! `osascript` or writing `/usr/local/bin`.
use crate::{
    dialog::{DialogButton, DialogIcon, DialogSpec},
    documents::update_workbench,
    globals::AppHandler,
    workbench::Workbench,
};
use gpui::{App, AppContext, Context, Global, Window};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_launch::install::{self, Elevate, InstallError, InstallPaths, Step};
use std::{path::PathBuf, rc::Rc, sync::Arc};

pub const INSTALL: &str = "workbench.action.installCommandLine";
pub const UNINSTALL: &str = "workbench.action.uninstallCommandLine";
/// `productService.applicationName` (the link's name) and `nameShort` (the box's `{0}`).
pub const APPLICATION_NAME: &str = "notvscode";
const NAME_SHORT: &str = "notvscode";

/// Where the shell command goes and how it gets privileges.
#[derive(Clone)]
pub struct ShellCommandEnv {
    /// `/usr/local/bin` in production.
    pub link_dir: PathBuf,
    /// The `.app` the running binary is in; outside a bundle the binary's directory (the
    /// commands then report `Unable to find shell script in '…'`).
    pub app_root: PathBuf,
    /// `osascript` in production.
    pub elevate: Arc<dyn Elevate>,
}

impl Global for ShellCommandEnv {}

/// Sets the environment the two commands use (the app at startup; each test its own).
pub fn set_env(env: ShellCommandEnv, cx: &mut App) {
    cx.set_global(env);
}

fn env(cx: &App) -> ShellCommandEnv {
    cx.try_global::<ShellCommandEnv>()
        .cloned()
        .expect("ShellCommandEnv is not set: the app sets it at startup, a test sets its own")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Install,
    Uninstall,
}

impl Action {
    fn success(self) -> String {
        match self {
            Action::Install => {
                format!("Shell command '{APPLICATION_NAME}' successfully installed in PATH.")
            }
            Action::Uninstall => {
                format!("Shell command '{APPLICATION_NAME}' successfully uninstalled from PATH.")
            }
        }
    }

    fn attempt(self, p: &InstallPaths) -> Result<Step, InstallError> {
        match self {
            Action::Install => install::install(p),
            Action::Uninstall => install::uninstall(p),
        }
    }

    fn elevated(self, p: &InstallPaths, e: &dyn Elevate) -> Result<(), InstallError> {
        match self {
            Action::Install => install::install_elevated(p, e),
            Action::Uninstall => install::uninstall_elevated(p, e),
        }
    }
}

/// `warnEscalation` / `warnEscalationUninstall` (nls 4189, 4190): a `type: "info"` box with
/// `&&OK` (4181) and `Cancel` (4177).
pub fn privileges_dialog(uninstall: bool) -> DialogSpec {
    let button = |id: u32, label: &str| DialogButton {
        label: label.to_string(),
        sublabel: None,
        id,
    };
    let verb = if uninstall { "uninstall" } else { "install" };
    DialogSpec {
        message: format!(
            "{NAME_SHORT} will now prompt with 'osascript' for Administrator privileges to {verb} the shell command."
        ),
        details: Vec::new(),
        icon: Some(DialogIcon::Info),
        buttons: vec![button(0, "&&OK"), button(1, "Cancel")],
        cancel: Some(button(1, "Cancel")),
        checkbox: None,
        disable_close: false,
    }
}

pub fn register(reg: &mut Registry<AppHandler>) {
    for (id, title, action) in [
        (
            INSTALL,
            "Install 'notvscode' command in PATH",
            Action::Install,
        ),
        (
            UNINSTALL,
            "Uninstall 'notvscode' command from PATH",
            Action::Uninstall,
        ),
    ] {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: Some("Shell Command"),
            },
            Rc::new(move |_, _window, cx| {
                let env = env(cx);
                Workbench::update_active(cx, move |wb, window, cx| {
                    run(action, env, wb, window, cx)
                });
            }),
        )
        .expect("unique");
    }
}

fn run(
    action: Action,
    env: ShellCommandEnv,
    wb: &mut Workbench,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let p = match install::paths(&env.app_root, &env.link_dir, APPLICATION_NAME) {
        Ok(p) => p,
        Err(e) => {
            wb.notify_error(e.to_string(), cx);
            return;
        }
    };
    match action.attempt(&p) {
        Ok(Step::Done | Step::AlreadyInstalled) => {
            wb.notify_info(action.success(), cx);
        }
        Ok(Step::NeedsPrivileges) => {
            let answer = wb.show_dialog(privileges_dialog(action == Action::Uninstall), window, cx);
            cx.spawn_in(window, async move |this, cx| {
                if answer.await.button != Some(0) {
                    // Cancel: silent (`CancellationError`).
                    return;
                }
                let elevate = env.elevate.clone();
                // osascript waits for the password: off the main thread.
                let result = cx
                    .background_spawn(async move { action.elevated(&p, &*elevate) })
                    .await;
                update_workbench(&this, cx, move |wb, _, cx| match result {
                    Ok(()) => {
                        wb.notify_info(action.success(), cx);
                    }
                    Err(e) => {
                        wb.notify_error(e.to_string(), cx);
                    }
                })
                .await;
            })
            .detach();
        }
        Err(e) => {
            wb.notify_error(e.to_string(), cx);
        }
    }
}
