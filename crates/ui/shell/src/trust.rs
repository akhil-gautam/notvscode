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
use crate::{
    commands::register_on_workbench,
    folder::{self, update_storage},
    globals::AppHandler,
    workbench::Workbench,
};
use crate::{globals::ThemeExt, theme_ext::color};
use gpui::{AnyElement, App, Context, Global, Hsla, Window, div, prelude::*, px};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_settings::{BannerMode, SettingsStore};
use nv_workspace::TrustStore;
use std::path::{Path, PathBuf};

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
    pub(crate) fn trust_folders(&self) -> Vec<PathBuf> {
        self.folder.iter().cloned().collect()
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
        self.apply_trust(next.trusted, window, cx);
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
        self.lsp_settings_changed();
        cx.notify();
    }

    /// `isWorkspaceTrustEnabled` and `isWorkspaceTrusted`.
    pub(crate) fn write_trust_context(&mut self) {
        self.context
            .set_bool("isWorkspaceTrustEnabled", self.trust.is_enabled());
        self.context
            .set_bool("isWorkspaceTrusted", self.trust.is_trusted());
    }

    /// `workbench.trust.manage`: the Manage Workspace Trust editor.
    pub fn manage_workspace_trust(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // The editor arrives with the Workspace Trust editor task; until then the status bar
        // says where things stand.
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
