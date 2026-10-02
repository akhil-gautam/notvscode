//! Workspace Trust in the workbench (VS Code's `workbench.contrib.workspaceTrust`, class `FFt`,
//! and `WorkspaceTrustManagementService`, class `cUe`): the trust state of the window, its two
//! context keys, the Restricted Mode status entry and banner (data; the status bar and the
//! banner row render them), the `workbench.trust.*` commands and the one transition function,
//! [`Workbench::apply_trust`], that everything workspace-controlled follows.
//!
//! The invariant that governs this module: **trust is decided before anything
//! workspace-controlled starts**, and "not decided" is "not trusted". A window starts
//! restricted, a missing or damaged `storage.json` leaves it restricted, and a folder that
//! cannot be resolved is restricted.
use crate::dialog::{DialogAnswer, DialogButton, DialogIcon, DialogSpec};
use crate::{
    commands::register_on_workbench,
    folder::{self, update_storage},
    globals::AppHandler,
    workbench::Workbench,
};
use crate::{globals::ThemeExt, theme_ext::color};
use futures::channel::oneshot;
use gpui::{AnyElement, App, Context, Global, Hsla, Task, Window, div, prelude::*, px};
use nv_agent_host::{AgentSession, Input};
use nv_agent_panel::Launcher;
use nv_agents::Detected;
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_settings::{BannerMode, SettingsStore, StartupPrompt, UntrustedFiles};
use nv_threads::{Thread, ThreadStore};
use nv_workspace::TrustStore;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The bundle's nls strings used by Workspace Trust, verbatim (`out/nls.messages.json`).
pub mod strings {
    /// The product's short name, for `{0}` in the bundle's strings.
    pub const APP_NAME: &str = "notvscode";

    pub const CATEGORY: &str = "Workspaces"; // nls 24655
    pub const MANAGE_TITLE: &str = "Manage Workspace Trust"; // nls 24604
    pub const CONFIGURE_TITLE: &str = "Configure Workspace Trust Settings"; // nls 24594

    pub const STATUS_NAME: &str = "Workspace Trust"; // nls 24635
    pub const RESTRICTED_MODE: &str = "Restricted Mode"; // nls 24640
    pub const RESTRICTED_ARIA_FOLDER: &str =
        "Restricted Mode: Some features are disabled because this folder is not trusted."; // nls 24629
    pub const RESTRICTED_ARIA_WINDOW: &str =
        "Restricted Mode: Some features are disabled because this window is not trusted."; // nls 24630
    pub const RESTRICTED_ARIA_WORKSPACE: &str =
        "Restricted Mode: Some features are disabled because this workspace is not trusted."; // nls 24631
    pub const RESTRICTED_TOOLTIP_FOLDER: &str = "Running in Restricted Mode\n\nSome [features are disabled]({0}) because this [folder is not trusted]({1})."; // nls 24632
    pub const RESTRICTED_TOOLTIP_WINDOW: &str = "Running in Restricted Mode\n\nSome [features are disabled]({0}) because this [window is not trusted]({1})."; // nls 24633
    pub const RESTRICTED_TOOLTIP_WORKSPACE: &str = "Running in Restricted Mode\n\nSome [features are disabled]({0}) because this [workspace is not trusted]({1})."; // nls 24634

    pub const BANNER_MESSAGE_FOLDER: &str = "Restricted Mode is intended for safe code browsing. Trust this folder to enable all features."; // nls 24623
    pub const BANNER_MESSAGE_WINDOW: &str = "Restricted Mode is intended for safe code browsing. Trust this window to enable all features."; // nls 24624
    pub const BANNER_MESSAGE_WORKSPACE: &str = "Restricted Mode is intended for safe code browsing. Trust this workspace to enable all features."; // nls 24625
    pub const BANNER_ARIA_FOLDER: &str = "Restricted Mode is intended for safe code browsing. Trust this folder to enable all features. Use navigation keys to access banner actions."; // nls 24618
    pub const BANNER_ARIA_WINDOW: &str = "Restricted Mode is intended for safe code browsing. Trust this window to enable all features. Use navigation keys to access banner actions."; // nls 24619
    pub const BANNER_ARIA_WORKSPACE: &str = "Restricted Mode is intended for safe code browsing. Trust this workspace to enable all features. Use navigation keys to access banner actions."; // nls 24620
    pub const BANNER_MANAGE: &str = "Manage"; // nls 24622
    pub const BANNER_LEARN_MORE: &str = "Learn More"; // nls 24621

    // The prompts (Task 4).
    pub const PROMPT_MESSAGE: &str = "Do you trust the authors of the files in this folder?"; // nls 24599
    pub const STARTUP_DETAIL: &str =
        "{0} provides features that may automatically execute files in this folder."; // nls 24598
    pub const STARTUP_DETAIL_RECOMMEND: &str = "If you don't trust the authors of these files, we recommend to continue in restricted mode as the files may be malicious. See [our docs](https://aka.ms/vscode-workspace-trust) to learn more."; // nls 24628
    pub const STARTUP_PARENT_CHECKBOX: &str =
        "Trust the authors of all files in the parent folder '{0}'"; // nls 24593
    pub const STARTUP_YES: &str = "&&Yes, I trust the authors"; // nls 24637
    pub const STARTUP_YES_DETAIL: &str = "Trust folder and enable all features"; // nls 24636
    pub const STARTUP_NO: &str = "&&No, I don't trust the authors"; // nls 24596
    pub const STARTUP_NO_DETAIL: &str = "Open folder in restricted mode"; // nls 24595
    pub const REQUEST_DETAIL: &str = "A feature you are trying to use may be a security risk if you do not trust the source of the files or folders you currently have open."; // nls 24603
    pub const REQUEST_DETAIL_WARN: &str = "If you don't trust the authors of these files, we do not recommend continuing as the files may be malicious. See [our docs](https://aka.ms/vscode-workspace-trust) to learn more."; // nls 24602
    pub const REQUEST_TRUST: &str = "&&Trust Folder & Continue"; // nls 24600
    pub const REQUEST_MANAGE: &str = "&&Manage"; // nls 24605
    pub const CANCEL: &str = "Cancel"; // nls 24592
    pub const RESOURCE_MESSAGE: &str = "Do you trust the authors of the files in this folder?"; // nls 24617
    pub const RESOURCE_DETAIL: &str =
        "You are trying to open an untrusted folder. Do you trust the authors of this content?"; // nls 24615
    pub const RESOURCE_DETAIL_WARN: &str = "If you don't trust the authors of these files, we recommend not continuing as the files may be malicious. See [our docs](https://aka.ms/vscode-workspace-trust) to learn more."; // nls 24616
    pub const RESOURCE_TRUST: &str = "&&Trust Folder & Continue"; // nls 24638
    pub const OPEN_FILES_MESSAGE_WORKSPACE: &str =
        "Do you want to allow untrusted files in this workspace?"; // nls 24614
    pub const OPEN_FILES_MESSAGE_WINDOW: &str =
        "Do you want to allow untrusted files in this window?"; // nls 24611
    pub const OPEN_FILES_DETAIL_WORKSPACE: &str =
        "You are trying to open untrusted files in a workspace which is trusted."; // nls 24613
    pub const OPEN_FILES_DETAIL_WINDOW: &str =
        "You are trying to open untrusted files in a window which is trusted."; // nls 24610
    pub const OPEN_FILES_DETAIL_WARN: &str = "If you don't want to open untrusted files, we recommend to open them in Restricted Mode in a new window as the files may be malicious. See [our docs](https://aka.ms/vscode-workspace-trust) to learn more."; // nls 24609
    pub const OPEN_FILES_REMEMBER: &str = "Remember my decision for all workspaces"; // nls 24612
    pub const OPEN_FILES_OPEN: &str = "&&Open"; // nls 24608
    pub const OPEN_FILES_RESTRICTED: &str = "Open in &&Restricted Mode"; // nls 24606
    pub const TERMINAL_TRUST: &str = "Creating a terminal process requires executing code"; // nls 22342
    pub const TERMINAL_DENIED: &str = "Cannot launch a terminal process in an untrusted workspace"; // nls 22351
    pub const AI_TRUST: &str = "AI features are currently only supported in trusted workspaces."; // nls 10220

    // The Manage Workspace Trust editor (Task 6).
    pub const EDITOR_INPUT_NAME: &str = "Workspace Trust"; // nls 26125
    pub const EDITOR_TITLE: &str = "Workspace Trust Editor"; // nls 24658
    pub const TRUSTED_TITLE_FOLDER: &str = "You trust this folder"; // nls 24690
    pub const TRUSTED_TITLE_WINDOW: &str = "You trust this window"; // nls 24691
    pub const TRUSTED_TITLE_WORKSPACE: &str = "You trust this workspace"; // nls 24692
    pub const TRUSTED_TITLE_FORCED: &str = "This window is trusted"; // nls 24695
    pub const TRUSTED_DESCRIPTION: &str =
        "All features are enabled because trust has been granted to the workspace."; // nls 24681
    pub const RESTRICTED_TITLE: &str = "You are in Restricted Mode"; // nls 24707
    pub const RESTRICTED_DESCRIPTION: &str =
        "{0} is in a restricted mode intended for safe code browsing."; // nls 24703
    pub const RESTRICTED_CONFIGURE: &str =
        "[Configure your settings]({0}) or [learn more](https://aka.ms/vscode-workspace-trust)."; // nls 24714
    pub const TRUST_BOX_TITLE_FOLDER: &str = "In a Trusted Folder"; // nls 24683
    pub const TRUST_BOX_TITLE_WINDOW: &str = "In a Trusted Window"; // nls 24696
    pub const TRUST_BOX_TITLE_WORKSPACE: &str = "In a Trusted Workspace"; // nls 24698
    pub const TRUST_BOX_SUBTITLE_FOLDER: &str =
        "You trust the authors of the files in the current folder. All features are enabled:"; // nls 24687
    pub const TRUST_BOX_SUBTITLE_WINDOW: &str =
        "You trust the authors of the files in the current window. All features are enabled:"; // nls 24697
    pub const TRUST_BOX_SUBTITLE_WORKSPACE: &str =
        "You trust the authors of the files in the current workspace. All features are enabled:"; // nls 24699
    pub const TRUST_ROW_TASKS: &str = "Tasks are allowed to run"; // nls 24694
    pub const TRUST_ROW_DEBUG: &str = "Debugging is enabled"; // nls 24680
    pub const TRUST_ROW_SETTINGS: &str = "All workspace settings are applied"; // nls 24693
    pub const TRUST_BUTTON: &str = "Trust"; // nls 24679
    pub const DISTRUST_BOX_TITLE: &str = "In Restricted Mode"; // nls 24711
    pub const DISTRUST_BOX_SUBTITLE_FOLDER: &str = "You do not trust the authors of the files in the current folder. The following features are disabled:"; // nls 24706
    pub const DISTRUST_BOX_SUBTITLE_WINDOW: &str = "You do not trust the authors of the files in the current window. The following features are disabled:"; // nls 24710
    pub const DISTRUST_BOX_SUBTITLE_WORKSPACE: &str = "You do not trust the authors of the files in the current workspace. The following features are disabled:"; // nls 24713
    pub const DISTRUST_ROW_TASKS: &str = "Tasks are not allowed to run"; // nls 24709
    pub const DISTRUST_ROW_DEBUG: &str = "Debugging is disabled"; // nls 24702
    pub const DISTRUST_ROW_SETTINGS: &str = "[{0} workspace settings]({1}) are not applied"; // nls 24708
    pub const DISTRUST_ROW_SETTINGS_UNKNOWN: &str =
        "Workspace settings requiring trust are not applied"; // nls 24670
    pub const DISTRUST_BUTTON: &str = "Don't Trust"; // nls 24662
    pub const TRUSTED_VIA_PARENT_FOLDER: &str =
        "This folder is trusted via the bolded entries in the trusted folders below."; // nls 24705
    pub const TRUSTED_VIA_PARENT_WORKSPACE: &str =
        "This workspace is trusted via the bolded entries in the trusted folders below."; // nls 24712
    pub const TRUSTED_BY_NATURE: &str =
        "This window is trusted by nature of the workspace that is opened."; // nls 24689
    pub const FOLDERS_TITLE: &str = "Trusted Folders & Workspaces"; // nls 24685
    pub const FOLDERS_DESCRIPTION: &str =
        "You trust the following folders, their subfolders, and workspace files."; // nls 24686
    pub const FOLDERS_EMPTY: &str = "You haven't trusted any folders or workspace files yet."; // nls 24671
    pub const COLUMN_HOST: &str = "Host"; // nls 24666
    pub const COLUMN_PATH: &str = "Path"; // nls 24672
    pub const HOST_LOCAL: &str = "Local"; // nls 24669
    pub const EDIT_PATH: &str = "Edit Path"; // nls 24664
    pub const OPEN_FILE_PICKER: &str = "Open File Picker"; // nls 24673
    pub const DELETE_PATH: &str = "Delete Path"; // nls 24661
    pub const ADD_FOLDER: &str = "Add Folder"; // nls 24659
    pub const PICKER_TITLE: &str = "Select Folder To Trust"; // nls 24676
    pub const PICKER_OPEN_LABEL: &str = "Trust Folder"; // nls 24701
    pub const ROW_ARIA: &str = "{0}, trusted"; // nls 24684
}

/// The command a link or button runs to open the Manage Workspace Trust editor.
pub const MANAGE_LINK: &str = "command:workbench.trust.manage";
/// The documentation the banner's "Learn More" opens.
pub const LEARN_MORE: &str = "https://aka.ms/vscode-workspace-trust";

/// `--disable-workspace-trust`: set by the app before the first window opens.
pub struct TrustDisabled;
impl Global for TrustDisabled {}

/// Turn Workspace Trust off for every window opened after this (`--disable-workspace-trust`).
pub fn disable_workspace_trust(cx: &mut App) {
    cx.set_global(TrustDisabled);
}

/// Whether the window is trusted, and whether trust applies at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustModel {
    /// Workspace Trust applies: not forced off by the command line, and
    /// `security.workspace.trust.enabled` (user layer) is on.
    enabled: bool,
    trusted: bool,
    /// `Some(true)`: trust is forced on by `--disable-workspace-trust`, and not the user's to
    /// change.
    forced: Option<bool>,
}

impl TrustModel {
    /// Enabled and untrusted: the value before anything is decided.
    pub fn restricted() -> Self {
        Self {
            enabled: true,
            trusted: false,
            forced: None,
        }
    }

    /// `--disable-workspace-trust`.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            trusted: true,
            forced: Some(true),
        }
    }

    pub fn is_trusted(&self) -> bool {
        !self.enabled || self.trusted
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Trust is forced and not the user's to change.
    pub fn forced(&self) -> Option<bool> {
        self.forced
    }

    /// The model for the window as it is now: from the store, the open folder (canonicalised,
    /// so a case or symlink alias resolves to the real path), the empty-window setting and the
    /// files the window was started with. Every failure is "not trusted".
    pub(crate) fn evaluate(
        &self,
        settings: &SettingsStore,
        folder: Option<&Path>,
        startup_files: &[PathBuf],
        cx: &App,
    ) -> TrustModel {
        let security = &settings.settings().security;
        // Forced off, or off in the user's settings (the workspace cannot set this key).
        if self.forced.is_some() || !security.trust_enabled {
            return TrustModel {
                enabled: false,
                trusted: true,
                forced: self.forced,
            };
        }
        let empty = TrustStore::default();
        let store = folder::storage(cx)
            .map(|s| &s.workspace_trust)
            .unwrap_or(&empty);
        let trusted = match folder {
            Some(folder) => match folder.canonicalize() {
                Ok(real) => store.is_path_trusted(&real),
                Err(_) => false,
            },
            None => {
                let startup = (!startup_files.is_empty()).then(|| {
                    startup_files
                        .iter()
                        .all(|f| canonical_or_self(f).is_some_and(|f| store.is_path_trusted(&f)))
                });
                store.empty_window_trusted(startup, security.empty_window)
            }
        };
        TrustModel {
            enabled: true,
            trusted,
            forced: None,
        }
    }
}

/// What the language servers' hub asks about a directory outside the workspace folder: is it
/// trusted? A snapshot of the trust store (and whether trust applies at all) that the
/// window refreshes whenever trust is decided again.
#[derive(Clone, Default)]
pub(crate) struct RootTrustState(std::sync::Arc<std::sync::Mutex<(bool, TrustStore)>>);

impl RootTrustState {
    pub(crate) fn set(&self, all_trusted: bool, store: TrustStore) {
        if let Ok(mut state) = self.0.lock() {
            *state = (all_trusted, store);
        }
    }

    /// Whether `dir` is trusted: by the store (the real path, as `evaluate` looks it up), or
    /// because trust is off. Closed when the state cannot be read.
    pub(crate) fn allows(&self, dir: &Path) -> bool {
        let Ok(state) = self.0.lock() else {
            return false;
        };
        let (all_trusted, store) = &*state;
        *all_trusted || store.is_path_trusted(&canonical_folder(dir))
    }
}

/// `path` as the trust store knows it: canonical when it can be, else as given.
fn canonical_folder(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// `path` canonicalised; a file that does not exist yet (a new file named on the command
/// line) by its canonical folder and file name. `None` when that fails too.
fn canonical_or_self(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    match path.canonicalize() {
        Ok(real) => Some(real),
        Err(_) => Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)),
    }
}

/// How the Restricted Mode status entry looks (`kind: "prominent"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Prominent,
}

/// The `status.workspaceTrust` entry (left, first, priority `+Infinity`); the status bar
/// renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub text: String,
    pub kind: StatusKind,
    pub command: &'static str,
    pub tooltip: String,
    pub aria_label: &'static str,
}

/// The Restricted Mode entry while the window is untrusted; `None` while trusted or when
/// trust is off.
pub fn status_entry(wb: &Workbench) -> Option<StatusEntry> {
    if wb.is_workspace_trusted() {
        return None;
    }
    let (aria_label, tooltip) = if wb.folder.is_some() {
        (
            strings::RESTRICTED_ARIA_FOLDER,
            strings::RESTRICTED_TOOLTIP_FOLDER,
        )
    } else {
        (
            strings::RESTRICTED_ARIA_WINDOW,
            strings::RESTRICTED_TOOLTIP_WINDOW,
        )
    };
    // `{0}` is the extensions list in VS Code; notvscode has no extensions, so both links
    // open the Manage Workspace Trust editor.
    Some(StatusEntry {
        id: "status.workspaceTrust",
        name: strings::STATUS_NAME,
        text: format!("$(shield) {}", strings::RESTRICTED_MODE),
        kind: StatusKind::Prominent,
        command: "workbench.trust.manage",
        tooltip: tooltip
            .replace("{0}", MANAGE_LINK)
            .replace("{1}", MANAGE_LINK),
        aria_label,
    })
}

/// The Restricted Mode banner: a shield, a message and two actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub message: &'static str,
    pub aria_label: &'static str,
    pub icon: &'static str,
    pub actions: [(&'static str, &'static str); 2],
}

/// The banner while untrusted. On desktop anything but `"always"` means `"never"` (the
/// bundle: `e !== "always" && Kt && !remote ? "never" : e`), so `untilDismissed`, the
/// default, shows none and the dismissed flag only matters to a mode desktop never reaches.
pub fn banner(wb: &Workbench, _cx: &App) -> Option<Banner> {
    if wb.is_workspace_trusted() || wb.settings.settings().security.banner != BannerMode::Always {
        return None;
    }
    let (message, aria_label) = if wb.folder.is_some() {
        (strings::BANNER_MESSAGE_FOLDER, strings::BANNER_ARIA_FOLDER)
    } else {
        (strings::BANNER_MESSAGE_WINDOW, strings::BANNER_ARIA_WINDOW)
    };
    Some(Banner {
        message,
        aria_label,
        icon: "shield",
        actions: [
            (strings::BANNER_MANAGE, MANAGE_LINK),
            (strings::BANNER_LEARN_MORE, LEARN_MORE),
        ],
    })
}

impl Workbench {
    /// The window is trusted (or trust is off).
    pub fn is_workspace_trusted(&self) -> bool {
        self.trust.is_trusted()
    }

    /// Workspace Trust applies: not forced off, and `security.workspace.trust.enabled` (user
    /// layer) is on.
    pub fn is_workspace_trust_enabled(&self) -> bool {
        self.trust.is_enabled()
    }

    /// The folders the trust store is asked about: the open folder, or none (an empty window).
    ///
    /// The store is keyed by real paths: the folder is canonicalised as `evaluate` does, so
    /// what the user trusts is what is looked up (a symlink or case alias of it included).
    pub(crate) fn trust_folders(&self) -> Vec<PathBuf> {
        self.folder.iter().map(|f| canonical_folder(f)).collect()
    }

    /// The window's trust model at creation: an empty window, decided from the store.
    pub(crate) fn initial_trust(settings: &SettingsStore, cx: &App) -> TrustModel {
        let base = if cx.has_global::<TrustDisabled>() {
            TrustModel::disabled()
        } else {
            TrustModel::restricted()
        };
        base.evaluate(settings, None, &[], cx)
    }

    /// Recompute from `Storage::workspace_trust`, the open folder (canonicalised), the
    /// empty-window setting and the forced flag. Any failure (no storage loaded, canonicalise
    /// error) is untrusted. Applies a change through `apply_trust`.
    pub fn refresh_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.trust.evaluate(
            &self.settings,
            self.folder.as_deref(),
            &self.startup_files,
            cx,
        );
        self.trust.enabled = next.enabled;
        self.write_trust_context();
        // The servers' roots follow the store whether or not this window's own trust moved.
        self.sync_root_trust(cx);
        self.apply_trust(next.trusted, window, cx);
        if let Some(lsp) = &mut self.lsp {
            lsp.hub.recheck_roots();
        }
        self.lsp_drain(cx);
        self.sync_trust_editor(cx);
    }

    /// Hand the language servers the trust store as it is now.
    pub(crate) fn sync_root_trust(&mut self, cx: &App) {
        let all = !self.trust.is_enabled() || self.trust.forced == Some(true);
        let store = folder::storage(cx)
            .map(|s| s.workspace_trust.clone())
            .unwrap_or_default();
        if let Some(lsp) = &self.lsp {
            lsp.root_trust.set(all, store);
        }
    }

    /// The user's decision: writes `Storage::workspace_trust`, then recomputes (a folder that
    /// stays trusted through its parent stays trusted). Does nothing when trust is forced or
    /// off: it is not the user's to change.
    pub fn set_workspace_trust(
        &mut self,
        trusted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trust.forced.is_some() || !self.trust.enabled {
            return;
        }
        let folders = self.trust_folders();
        update_storage(cx, |s| {
            s.workspace_trust.set_workspace_trust(&folders, trusted)
        });
        self.refresh_trust(window, cx);
    }

    /// The files the window was started with, for the trust of an empty window (VS Code
    /// `_canonicalStartupFiles`): a file opened from the command line decides it, until a
    /// folder opens.
    pub fn set_startup_files(
        &mut self,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.startup_files = files;
        self.refresh_trust(window, cx);
    }

    /// The one transition: sets the model, the settings layer's view of the workspace, the
    /// context keys, re-applies the settings, and tells the gates (language servers, Git,
    /// terminals, agents). Does nothing when the value did not change.
    fn apply_trust(&mut self, trusted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.trust.trusted == trusted && self.settings.workspace_trusted() == trusted {
            return;
        }
        self.trust.trusted = trusted;
        self.settings.set_workspace_trusted(trusted);
        self.write_trust_context();
        self.apply_settings(window, cx);
        self.trust_changed(trusted, window, cx);
        self.lsp_settings_changed();
        cx.notify();
    }

    /// Close every gate: the model says untrusted whatever the store says, until
    /// [`Workbench::refresh_trust`] decides again.
    pub(crate) fn apply_trust_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_trust(false, window, cx);
    }

    /// The gates of everything workspace-controlled follow the one transition: language
    /// servers (and, through them, `workspace/configuration`), Git, and agents. Terminals
    /// already open stay open (VS Code leaves them; new ones are gated).
    fn trust_changed(&mut self, trusted: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.trust_flag.set(trusted);
        if let Some(lsp) = &mut self.lsp {
            lsp.hub.set_trusted(trusted);
        }
        self.lsp_drain(cx);
        self.agent_panel
            .update(cx, |panel, cx| panel.set_trusted(trusted, cx));
        if trusted {
            self.discover_repository(window, cx);
        } else {
            self.restrict_scm(window, cx);
        }
    }

    /// `isWorkspaceTrustEnabled` and `isWorkspaceTrusted`.
    pub(crate) fn write_trust_context(&mut self) {
        self.context
            .set_bool("isWorkspaceTrustEnabled", self.trust.is_enabled());
        self.context
            .set_bool("isWorkspaceTrusted", self.trust.is_trusted());
    }

    /// `workbench.trust.manage`: the Manage Workspace Trust editor.
    pub fn manage_workspace_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trust_prompts.manage_calls += 1;
        self.open_pane(crate::documents::PaneKind::WorkspaceTrust, window, cx);
        cx.notify();
    }

    /// `workbench.trust.configure`: the settings of Workspace Trust. Opens `settings.json`
    /// until the Settings editor exists (it opens with the query `@tag:workspaceTrust`).
    pub fn configure_workspace_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_user_settings(window, cx);
    }
}

pub fn register_trust_commands(reg: &mut Registry<AppHandler>) {
    register_on_workbench(
        reg,
        "workbench.trust.manage",
        strings::MANAGE_TITLE,
        Some(strings::CATEGORY),
        |wb, window, cx| wb.manage_workspace_trust(window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.trust.configure",
        strings::CONFIGURE_TITLE,
        Some(strings::CATEGORY),
        |wb, window, cx| wb.configure_workspace_trust(window, cx),
    );
}

/// The banner row (`.monaco-workbench .part.banner`): a shield, the message and two
/// underlined actions.
pub const BANNER_FONT: f32 = 12.;
pub const BANNER_LINE_HEIGHT: f32 = 26.;
/// The icon's padding `0 6px 0 10px`.
pub const BANNER_ICON_PADDING: (f32, f32) = (6., 10.);
pub const BANNER_ACTION_PADDING: f32 = 3.;
pub const BANNER_ACTION_MARGIN_LEFT: f32 = 12.;
/// The actions' container padding `0 10px 0 6px`.
pub const BANNER_ACTIONS_PADDING: (f32, f32) = (10., 6.);

impl Workbench {
    /// The banner row above the title bar, while [`banner`] has one.
    pub(crate) fn render_restricted_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let banner = banner(self, cx)?;
        let theme = cx.theme();
        let (bg, fg, icon_fg) = (
            color(theme, "banner.background"),
            color(theme, "banner.foreground"),
            color(theme, "banner.iconForeground"),
        );
        let actions = banner
            .actions
            .into_iter()
            .enumerate()
            .map(|(i, (label, target))| {
                div()
                    .id(("restricted-banner-action", i))
                    .debug_selector(move || format!("restricted-banner-action-{i}"))
                    .p(px(BANNER_ACTION_PADDING))
                    .ml(px(BANNER_ACTION_MARGIN_LEFT))
                    .underline()
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        match target.strip_prefix("command:") {
                            Some(id) => wb.run_command(id, window, cx),
                            None => cx.open_url(target),
                        }
                    }))
            });
        Some(
            div()
                .id("restricted-banner")
                .debug_selector(|| "restricted-banner".into())
                .flex_none()
                .w_full()
                .h(px(BANNER_LINE_HEIGHT))
                .flex()
                .items_center()
                .bg(bg)
                .text_color(fg)
                .text_size(px(BANNER_FONT))
                .line_height(px(BANNER_LINE_HEIGHT))
                .child(
                    div()
                        .pl(px(BANNER_ICON_PADDING.1))
                        .pr(px(BANNER_ICON_PADDING.0))
                        .child(icon(Icon::Shield, px(16.), icon_fg)),
                )
                .child(div().flex_1().child(banner.message))
                .child(
                    div()
                        .flex()
                        .pl(px(BANNER_ACTIONS_PADDING.1))
                        .pr(px(BANNER_ACTIONS_PADDING.0))
                        .children(actions),
                )
                .into_any_element(),
        )
    }

    /// The Restricted Mode entry of the status bar, with its background.
    pub(crate) fn restricted_status(&self, cx: &Context<Self>) -> Option<(AnyElement, Hsla)> {
        let entry = status_entry(self)?;
        let theme = cx.theme();
        let fg = color(theme, "statusBarItem.prominentForeground");
        let bg = color(theme, "statusBarItem.prominentBackground");
        let text = entry
            .text
            .strip_prefix("$(shield) ")
            .unwrap_or(&entry.text)
            .to_string();
        let command = entry.command;
        Some((
            div()
                .id("status-restricted-mode")
                .debug_selector(|| "status-restricted-mode".into())
                .flex()
                .items_center()
                .text_color(fg)
                .cursor_pointer()
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)))
                .child(icon(Icon::Shield, px(crate::layout::STATUS_ICON), fg))
                .child(format!(" {text}"))
                .into_any_element(),
            bg,
        ))
    }
}

// The prompts (Task 4): VS Code's `workbench.contrib.workspaceTrustRequestHandler` and the
// request service (`Qft`). They use the custom dialog even though `window.dialogStyle` is
// `native`.

/// What a feature asks of `request_workspace_trust`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustRequest {
    /// Replaces the first detail ("A feature you are trying to use ...").
    pub message: Option<String>,
    /// Replaces the default buttons.
    pub buttons: Option<Vec<RequestButton>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestButton {
    pub label: String,
    pub kind: RequestButtonKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestButtonKind {
    ContinueWithTrust,
    ContinueWithoutTrust,
    Manage,
    Cancel,
}

/// The waiters of the prompts on screen, so a second request shares the first one's dialog.
#[derive(Default)]
pub(crate) struct TrustPrompts {
    /// Waiting on the workspace request dialog (`Some` while one is open).
    workspace: Option<Vec<oneshot::Sender<bool>>>,
    /// Waiting on a resource dialog, one dialog per path.
    resources: HashMap<PathBuf, Vec<oneshot::Sender<bool>>>,
    /// How often Manage Workspace Trust was asked for.
    manage_calls: u32,
    /// Waiting on the untrusted files dialog (`Some` while one is open).
    open_files: Option<Vec<oneshot::Sender<OpenFilesTrust>>>,
    /// The startup dialog is on screen or queued.
    startup_open: bool,
}

fn button(id: u32, label: &str, sublabel: Option<&str>) -> DialogButton {
    DialogButton {
        label: label.to_string(),
        sublabel: sublabel.map(str::to_string),
        id,
    }
}

/// The path as a Markdown code span, as `getWorkspaceLabel` is shown.
fn code_span(path: &Path) -> String {
    format!("`{}`", path.display())
}

/// The startup dialog (`FFt.doShowModal`): ids 0 (yes) and 1 (no).
pub fn startup_dialog_spec(folder: &Path, app_name: &str) -> DialogSpec {
    let checkbox = TrustStore::can_set_parent_folder_trust(folder)
        .then(|| folder.parent())
        .flatten()
        .map(|parent| {
            let name = parent
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| parent.display().to_string());
            (
                strings::STARTUP_PARENT_CHECKBOX.replace("{0}", &name),
                false,
            )
        });
    DialogSpec {
        message: strings::PROMPT_MESSAGE.to_string(),
        details: vec![
            strings::STARTUP_DETAIL.replace("{0}", app_name),
            strings::STARTUP_DETAIL_RECOMMEND.to_string(),
            code_span(folder),
        ],
        icon: Some(DialogIcon::Shield),
        buttons: vec![
            button(0, strings::STARTUP_YES, Some(strings::STARTUP_YES_DETAIL)),
            button(1, strings::STARTUP_NO, Some(strings::STARTUP_NO_DETAIL)),
        ],
        cancel: None,
        checkbox,
        disable_close: true,
    }
}

/// The request's buttons: the regular ones, and the one Cancel answers with.
fn request_buttons(req: &TrustRequest) -> (Vec<RequestButton>, RequestButton) {
    let cancel = RequestButton {
        label: strings::CANCEL.to_string(),
        kind: RequestButtonKind::Cancel,
    };
    let Some(buttons) = &req.buttons else {
        return (
            vec![
                RequestButton {
                    label: strings::REQUEST_TRUST.to_string(),
                    kind: RequestButtonKind::ContinueWithTrust,
                },
                RequestButton {
                    label: strings::REQUEST_MANAGE.to_string(),
                    kind: RequestButtonKind::Manage,
                },
            ],
            cancel,
        );
    };
    let own = buttons
        .iter()
        .find(|b| b.kind == RequestButtonKind::Cancel)
        .cloned();
    let regular = buttons
        .iter()
        .filter(|b| b.kind != RequestButtonKind::Cancel)
        .cloned()
        .collect();
    (regular, own.unwrap_or(cancel))
}

/// The on-demand request dialog (`onDidInitiateWorkspaceTrustRequest`): the regular buttons
/// have ids 0.., the cancel button the next one.
pub fn request_dialog_spec(req: &TrustRequest) -> DialogSpec {
    let (regular, cancel) = request_buttons(req);
    let cancel_id = regular.len() as u32;
    DialogSpec {
        message: strings::PROMPT_MESSAGE.to_string(),
        details: vec![
            req.message
                .clone()
                .unwrap_or_else(|| strings::REQUEST_DETAIL.to_string()),
            strings::REQUEST_DETAIL_WARN.to_string(),
        ],
        icon: Some(DialogIcon::Shield),
        buttons: regular
            .iter()
            .enumerate()
            .map(|(i, b)| button(i as u32, &b.label, None))
            .collect(),
        cancel: Some(button(cancel_id, &cancel.label, None)),
        checkbox: None,
        disable_close: false,
    }
}

/// Which of the request's buttons `answer` pressed (a dismissed dialog is Cancel).
fn request_outcome(req: &TrustRequest, answer: &DialogAnswer) -> RequestButtonKind {
    let (regular, _) = request_buttons(req);
    answer
        .button
        .and_then(|id| regular.get(id as usize))
        .map_or(RequestButtonKind::Cancel, |b| b.kind)
}

/// The resource dialog (`onDidInitiateResourcesTrustRequest`): id 0 trusts, Cancel is 1.
pub fn resource_dialog_spec(path: &Path, message: Option<&str>) -> DialogSpec {
    DialogSpec {
        message: strings::RESOURCE_MESSAGE.to_string(),
        details: vec![
            message.unwrap_or(strings::RESOURCE_DETAIL).to_string(),
            strings::RESOURCE_DETAIL_WARN.to_string(),
            code_span(path),
        ],
        icon: Some(DialogIcon::Shield),
        buttons: vec![button(0, strings::RESOURCE_TRUST, None)],
        cancel: Some(button(1, strings::CANCEL, None)),
        checkbox: None,
        disable_close: false,
    }
}

/// The open-files dialog (`onDidInitiateOpenFilesTrustRequest`): Open is 1, Open in
/// Restricted Mode 2, Cancel 3 (the bundle's answers).
pub fn open_files_dialog_spec(empty_window: bool) -> DialogSpec {
    let (message, detail) = if empty_window {
        (
            strings::OPEN_FILES_MESSAGE_WINDOW,
            strings::OPEN_FILES_DETAIL_WINDOW,
        )
    } else {
        (
            strings::OPEN_FILES_MESSAGE_WORKSPACE,
            strings::OPEN_FILES_DETAIL_WORKSPACE,
        )
    };
    DialogSpec {
        message: message.to_string(),
        details: vec![
            detail.to_string(),
            strings::OPEN_FILES_DETAIL_WARN.to_string(),
        ],
        icon: Some(DialogIcon::Shield),
        buttons: vec![
            button(1, strings::OPEN_FILES_OPEN, None),
            button(2, strings::OPEN_FILES_RESTRICTED, None),
        ],
        cancel: Some(button(3, strings::CANCEL, None)),
        checkbox: Some((strings::OPEN_FILES_REMEMBER.to_string(), false)),
        disable_close: false,
    }
}

impl Workbench {
    /// How often Manage Workspace Trust was asked for (the editor itself is a later task).
    pub fn trust_manage_calls(&self) -> u32 {
        self.trust_prompts.manage_calls
    }

    /// `requestWorkspaceTrust`: true at once when the window is trusted; otherwise one dialog
    /// (a second request while it is open shares it). Resolves true when trust was granted,
    /// false when the user cancelled, chose Manage, or the window went away.
    pub fn request_workspace_trust(
        &mut self,
        req: TrustRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if self.is_workspace_trusted() {
            return Task::ready(true);
        }
        let (tx, rx) = oneshot::channel();
        if let Some(waiters) = &mut self.trust_prompts.workspace {
            waiters.push(tx);
        } else {
            self.trust_prompts.workspace = Some(vec![tx]);
            let answer = self.show_dialog(request_dialog_spec(&req), window, cx);
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                let kind = request_outcome(&req, &answer);
                // The window may be gone: the waiters are dropped with it and read "false".
                this.update_in(cx, |wb, window, cx| {
                    wb.finish_workspace_request(kind, window, cx)
                })
                .ok();
            })
            .detach();
        }
        cx.spawn(async move |_, _| rx.await.unwrap_or(false))
    }

    fn finish_workspace_request(
        &mut self,
        kind: RequestButtonKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiters = self.trust_prompts.workspace.take().unwrap_or_default();
        match kind {
            RequestButtonKind::ContinueWithTrust => self.set_workspace_trust(true, window, cx),
            RequestButtonKind::Manage => self.manage_workspace_trust(window, cx),
            RequestButtonKind::ContinueWithoutTrust | RequestButtonKind::Cancel => {}
        }
        let granted = kind == RequestButtonKind::ContinueWithTrust && self.is_workspace_trusted();
        for waiter in waiters {
            waiter.send(granted).ok();
        }
    }

    /// `requestResourcesTrust`: true at once when `path` is trusted (or trust is off); else
    /// the resource dialog, one per path. Trusting writes the path to the trust store.
    pub fn request_resource_trust(
        &mut self,
        path: PathBuf,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if !self.is_workspace_trust_enabled() || path_trusted(&path, cx) {
            return Task::ready(true);
        }
        let (tx, rx) = oneshot::channel();
        if let Some(waiters) = self.trust_prompts.resources.get_mut(&path) {
            waiters.push(tx);
        } else {
            self.trust_prompts.resources.insert(path.clone(), vec![tx]);
            let answer =
                self.show_dialog(resource_dialog_spec(&path, message.as_deref()), window, cx);
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                this.update_in(cx, |wb, window, cx| {
                    wb.finish_resource_request(path, answer.button == Some(0), window, cx)
                })
                .ok();
            })
            .detach();
        }
        cx.spawn(async move |_, _| rx.await.unwrap_or(false))
    }

    fn finish_resource_request(
        &mut self,
        path: PathBuf,
        trust: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiters = self
            .trust_prompts
            .resources
            .remove(&path)
            .unwrap_or_default();
        if trust {
            let paths = [canonical_folder(&path)];
            update_storage(cx, |s| s.workspace_trust.set_paths_trust(&paths, true));
            // The path may be the open folder or one of its parents.
            self.refresh_trust(window, cx);
        }
        let granted = trust && path_trusted(&path, cx);
        for waiter in waiters {
            waiter.send(granted).ok();
        }
    }

    /// The startup dialog (`FFt.doShowModal`) for the open folder; Task 7 decides when it is
    /// shown. Yes trusts the folder (or, with the checkbox, its parent); No leaves it
    /// restricted. Either way the folder is remembered as asked.
    pub fn show_startup_trust_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        if std::mem::replace(&mut self.trust_prompts.startup_open, true) {
            return;
        }
        let answer = self.show_dialog(startup_dialog_spec(&folder, strings::APP_NAME), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |wb, window, cx| {
                wb.finish_startup_dialog(&folder, &answer, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_startup_dialog(
        &mut self,
        folder: &Path,
        answer: &DialogAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trust_prompts.startup_open = false;
        let folder = canonical_folder(folder);
        let folder = folder.as_path();
        if answer.button == Some(0) {
            if answer.checkbox {
                update_storage(cx, |s| s.workspace_trust.set_parent_folder_trust(folder));
                self.refresh_trust(window, cx);
            } else {
                self.set_workspace_trust(true, window, cx);
            }
        }
        update_storage(cx, |s| s.flags_mut(folder).trust_prompt_shown = true);
    }
}

/// `path` is trusted by the store (longest prefix); an unresolvable path is not.
fn path_trusted(path: &Path, cx: &App) -> bool {
    let real = canonical_folder(path);
    folder::storage(cx).is_some_and(|s| s.workspace_trust.is_path_trusted(&real))
}

// The gates (Task 5).

/// The window's trust as the threads that start things read it. False until the window is
/// trusted; the workbench sets it on every transition.
#[derive(Clone, Debug)]
pub struct TrustFlag(Arc<AtomicBool>);

impl TrustFlag {
    pub fn new(trusted: bool) -> Self {
        Self(Arc::new(AtomicBool::new(trusted)))
    }

    pub fn get(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// The workbench sets it on every transition.
    pub fn set(&self, trusted: bool) {
        self.0.store(trusted, Ordering::SeqCst);
    }
}

/// An agent launcher that starts nothing while the window is not trusted: the inner
/// launcher is never called, and the error says why.
pub struct TrustGatedLauncher<L: Launcher + ?Sized> {
    inner: Rc<L>,
    trusted: TrustFlag,
}

impl<L: Launcher + ?Sized> TrustGatedLauncher<L> {
    pub fn new(inner: Rc<L>, trusted: TrustFlag) -> Self {
        Self { inner, trusted }
    }
}

impl<L: Launcher + ?Sized> Launcher for TrustGatedLauncher<L> {
    fn start(
        &self,
        agent: &Detected,
        path_var: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)> {
        if !self.trusted.get() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                strings::AI_TRUST,
            ));
        }
        self.inner.start(agent, path_var, cwd, thread, store)
    }
}

impl Workbench {
    /// `terminal.integrated.allowInUntrustedWorkspace`: the user's own switch (the user layer
    /// alone sets it: the workspace cannot, see `nv_settings::restricted`).
    pub(crate) fn terminal_in_untrusted_allowed(&self) -> bool {
        self.settings
            .value("terminal.integrated.allowInUntrustedWorkspace")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// A terminal process may start: the window is trusted, or the user allowed it.
    pub(crate) fn terminal_allowed(&self) -> bool {
        self.is_workspace_trusted() || self.terminal_in_untrusted_allowed()
    }

    /// `TerminalInstance._trust`: true at once when terminals are allowed; otherwise ask,
    /// with "Creating a terminal process requires executing code".
    pub fn ensure_terminal_trust(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if self.terminal_allowed() {
            return Task::ready(true);
        }
        let req = TrustRequest {
            message: Some(strings::TERMINAL_TRUST.to_string()),
            buttons: None,
        };
        self.request_workspace_trust(req, window, cx)
    }

    /// `_ensureFoldersTrusted` of the chat: true at once when trusted; otherwise ask, with
    /// "AI features are currently only supported in trusted workspaces."
    pub fn ensure_ai_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if self.is_workspace_trusted() {
            return Task::ready(true);
        }
        let req = TrustRequest {
            message: Some(strings::AI_TRUST.to_string()),
            buttons: None,
        };
        self.request_workspace_trust(req, window, cx)
    }

    /// A chat could not start for want of trust: ask. Granting clears the notice; the
    /// message stays in the input to be sent again.
    pub(crate) fn ask_for_ai_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_ai_trust(window, cx).detach();
    }
}

// The folder lifecycle (Task 7).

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
            store.is_some_and(|s| s.accepts_out_of_workspace_files),
        )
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
            update_storage(cx, |s| {
                s.workspace_trust.accepts_out_of_workspace_files = true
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
            UntrustedFilesAction::NewWindow => self.open_files_in_new_window(window, cx),
            UntrustedFilesAction::Prompt => {
                let task = self.request_open_files_trust(files.clone(), window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let outcome = task.await;
                    crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                        match outcome {
                            OpenFilesTrust::Open => {
                                wb.open_trusted_files(files, create_missing, window, cx)
                            }
                            OpenFilesTrust::NewWindow => wb.open_files_in_new_window(window, cx),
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

    /// Until windows can be opened (Task 22) the file is not opened.
    fn open_files_in_new_window(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_error("Opening untrusted files in a new window needs multiple windows.");
        cx.notify();
    }
}
