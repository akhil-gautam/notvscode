//! The terminal commands that need no shell integration (P7D-T15): run the selected text or
//! the active file in a terminal, rename a terminal, pick the default profile, open the
//! external terminal, and kill the tab the tabs list is on. Ids, titles and strings are
//! VS Code 1.141.0's (`terminalActions`, `externalTerminal.contribution`, `terminalProfileQuickpick`).
use crate::{
    commands::register_on_workbench,
    pickers::{ItemsPick, PickAction, PickItem},
    quick_input::{InputPurpose, QuickKind},
    workbench::Workbench,
};
use gpui::{Context, Global, Window};
use nv_command::Registry;
use nv_terminal::profiles::{
    AvailableProfile, available_profiles, prepare_path_for_shell, sort_profiles,
};
use std::{
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

pub mod strings {
    pub const RUN_SELECTED_TEXT: &str = "Run Selected Text In Active Terminal";
    pub const RUN_ACTIVE_FILE: &str = "Run Active File In Active Terminal";
    pub const ONLY_FILES_ON_DISK: &str = "Only files on disk can be run in the terminal";
    pub const RENAME: &str = "Rename...";
    pub const ENTER_NAME: &str = "Enter terminal name";
    pub const RESET_INFO: &str = "Providing no name will reset it to the default value";
    pub const SELECT_DEFAULT_PROFILE: &str = "Select Default Profile";
    pub const PROFILE_PLACEHOLDER: &str = "Select your default terminal profile";
    pub const PROFILES_SEPARATOR: &str = "profiles";
    pub const DETECTED_SEPARATOR: &str = "detected";
    pub const OPEN_EXTERNAL: &str = "Open New External Terminal";
    pub const KILL: &str = "Kill the Active Terminal Instance";
}

pub const RUN_SELECTED_TEXT: &str = "workbench.action.terminal.runSelectedText";
pub const RUN_ACTIVE_FILE: &str = "workbench.action.terminal.runActiveFile";
pub const RENAME: &str = "workbench.action.terminal.rename";
pub const RENAME_ACTIVE_TAB: &str = "workbench.action.terminal.renameActiveTab";
pub const SELECT_DEFAULT_SHELL: &str = "workbench.action.terminal.selectDefaultShell";
pub const OPEN_NATIVE_CONSOLE: &str = "workbench.action.terminal.openNativeConsole";
pub const KILL_ACTIVE_TAB: &str = "workbench.action.terminal.killActiveTab";

/// `terminal.external.osxExec`'s default, and where the profile settings live.
const DEFAULT_EXTERNAL_TERMINAL: &str = "Terminal.app";
const EXTERNAL_TERMINAL_SETTING: &str = "terminal.external.osxExec";
const PROFILES_SETTING: &str = "terminal.integrated.profiles.osx";
const DEFAULT_PROFILE_SETTING: &str = "terminal.integrated.defaultProfile.osx";

/// The message under the name box while the tab is renamed: the input box's own prompt, and
/// the inline editor's info (`validationMessage`) while the name is empty.
pub fn name_message(query: &str) -> String {
    if query.trim().is_empty() {
        strings::RESET_INFO.to_string()
    } else {
        format!(
            "{} (Press 'Enter' to confirm or 'Escape' to cancel)",
            strings::ENTER_NAME
        )
    }
}

/// How a program is started outside the app: the program, its arguments and the folder it
/// starts in.
pub type RunFn<'a> = dyn Fn(&str, &[String], Option<&Path>) -> io::Result<()> + 'a;
pub type ExternalRunner = Rc<RunFn<'static>>;
type Exists = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Replaces the process spawn of Open New External Terminal (tests record the call).
#[doc(hidden)]
#[derive(Clone)]
pub struct ExternalTerminalRunner(pub ExternalRunner);
impl Global for ExternalTerminalRunner {}

/// Where Select Default Profile looks for shells (tests replace it): the text of
/// `/etc/shells`, and which paths exist.
#[doc(hidden)]
#[derive(Clone)]
pub struct ProfileSources {
    pub shells: Option<String>,
    pub exists: Exists,
}
impl Global for ProfileSources {}

/// `ExternalTerminalService.openTerminal` on macOS: `open -a <terminal> [<folder>]`, started
/// in the folder.
pub fn open_external_terminal(
    runner: &RunFn<'_>,
    terminal: &str,
    folder: Option<&Path>,
) -> io::Result<()> {
    let mut args = vec!["-a".to_string(), terminal.to_string()];
    if let Some(folder) = folder {
        args.push(folder.to_string_lossy().into_owned());
    }
    runner("/usr/bin/open", &args, folder)
}

/// Starts the program and leaves it (its exit is awaited on a thread so it is not left a
/// zombie).
fn spawn_detached(program: &str, args: &[String], cwd: Option<&Path>) -> io::Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        child.wait().ok();
    });
    Ok(())
}

impl Workbench {
    /// `getActiveOrCreateInstance`: the active terminal, else a new one.
    fn active_or_new_terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        match self.terminals.active().map(|t| t.id) {
            Some(id) => Some(id),
            None => self.create_terminal(false, window, cx),
        }
    }

    /// `sendText` on terminal `id`.
    fn send_to_terminal(&mut self, id: u32, text: &str, bracketed: bool, cx: &mut Context<Self>) {
        if let Some(view) = self.terminals.get(id).map(|t| t.view.clone()) {
            view.update(cx, |v, cx| v.send_text_to_run(text, true, bracketed, cx));
        }
    }

    /// `workbench.action.terminal.runSelectedText`: the selection (an empty one: its line,
    /// trimmed) goes to the active terminal, bracketed when it turned that on, then Enter; the
    /// terminal shows and takes the focus.
    pub fn run_selected_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.active_view() else {
            return;
        };
        let text = view.read(cx).editor().text_to_run();
        let Some(id) = self.active_or_new_terminal(window, cx) else {
            return;
        };
        self.send_to_terminal(id, &text, true, cx);
        self.focus_terminal(window, cx);
    }

    /// `workbench.action.terminal.runActiveFile`: the active file's path, quoted for the
    /// terminal's shell, then Enter. A document that is not a file on disk warns instead (the
    /// terminal is created first, as in VS Code). The file is run as it is on disk: nothing is
    /// saved first.
    pub fn run_active_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let path = doc
            .path
            .clone()
            .filter(|_| doc.virtual_name.is_none() && doc.diff.is_none() && doc.pane.is_none());
        let Some(id) = self.active_or_new_terminal(window, cx) else {
            return;
        };
        let Some(path) = path else {
            self.notify_warning(strings::ONLY_FILES_ON_DISK, cx);
            return;
        };
        let Some(instance) = self.terminals.get(id) else {
            return;
        };
        let text = prepare_path_for_shell(
            &path.to_string_lossy(),
            Some(&instance.launch.program),
            &instance.title(cx),
        );
        self.send_to_terminal(id, &text, false, cx);
        // `showPanel()`: the panel shows, the focus stays.
        self.panel_visible = true;
        self.panel_view = crate::panel::PanelView::Terminal;
        cx.notify();
    }

    /// `workbench.action.terminal.rename`: an input box for the active terminal's name.
    pub fn rename_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.active().map(|t| t.id) {
            self.ask_terminal_name(id, false, window, cx);
        }
    }

    /// `workbench.action.terminal.renameActiveTab`: the tab the tabs list is on (else the
    /// active one) is named; an empty name resets it. (VS Code edits the tab's label in
    /// place; the name is asked in the input box.)
    pub fn rename_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .tabs_cursor
            .filter(|id| self.terminals.get(*id).is_some())
            .or_else(|| self.terminals.active().map(|t| t.id));
        if let Some(id) = id {
            self.ask_terminal_name(id, true, window, cx);
        }
    }

    fn ask_terminal_name(
        &mut self,
        id: u32,
        reset_on_empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self.terminals.get(id).map(|t| t.title(cx)) else {
            return;
        };
        self.show_input_box(
            "",
            strings::ENTER_NAME,
            InputPurpose::TerminalName { id, reset_on_empty },
            window,
            cx,
        );
        self.set_quick_text(&title, cx);
    }

    pub(crate) fn terminal_name_entered(
        &mut self,
        id: u32,
        name: String,
        reset_on_empty: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.terminals.get_mut(id) else {
            return;
        };
        if name.is_empty() {
            if reset_on_empty {
                instance.title_override = None;
            }
        } else {
            instance.title_override = Some(name);
        }
        cx.notify();
    }

    /// `workbench.action.terminal.selectDefaultShell`: the profiles this machine has, the
    /// default first; the choice is stored in `terminal.integrated.defaultProfile.osx`.
    pub fn select_default_terminal_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (profiles, default) = self.terminal_profiles(cx);
        let mut items: Vec<PickItem> = Vec::new();
        for (detected, separator) in [
            (false, strings::PROFILES_SEPARATOR),
            (true, strings::DETECTED_SEPARATOR),
        ] {
            let mut group: Vec<AvailableProfile> = profiles
                .iter()
                .filter(|p| p.auto_detected == detected)
                .cloned()
                .collect();
            sort_profiles(&mut group, default.as_deref());
            for (i, profile) in group.into_iter().enumerate() {
                let mut item = PickItem::new(
                    profile.name.clone(),
                    PickAction::TerminalProfile(profile.clone()),
                )
                .described(Some(profile.description()));
                if i == 0 {
                    item.separator = Some(separator.to_string());
                }
                items.push(item);
            }
        }
        let pick = ItemsPick::new(items, None, None);
        self.show_quick(
            strings::PROFILE_PLACEHOLDER,
            QuickKind::Items(pick),
            window,
            cx,
        );
    }

    /// The profiles of this machine and the name of the default one: the setting's, else the
    /// profile of the system shell.
    fn terminal_profiles(&self, cx: &gpui::App) -> (Vec<AvailableProfile>, Option<String>) {
        let settings = &self.settings.settings().terminal;
        let ctx = self.terminal_launch_context(cx);
        let (shells, exists): (Option<String>, Exists) = match cx.try_global::<ProfileSources>() {
            Some(s) => (s.shells.clone(), s.exists.clone()),
            None => (
                std::fs::read_to_string("/etc/shells").ok(),
                Arc::new(|p: &Path| p.is_file()),
            ),
        };
        let profiles =
            available_profiles(settings, shells.as_deref(), ctx.path.as_deref(), &*exists);
        let default = settings.default_profile.clone().or_else(|| {
            let shell = ctx.system_shell.as_deref()?;
            let name = Path::new(shell).file_stem()?.to_os_string();
            profiles
                .iter()
                .find(|p| Path::new(&p.path).file_stem() == Some(name.as_os_str()))
                .map(|p| p.name.clone())
        });
        (profiles, default)
    }

    /// `TerminalProfileQuickpick.showAndGetResult("setDefault")`: the profile is written into
    /// `terminal.integrated.profiles.osx` (the merged object, with this profile's path,
    /// arguments and environment under its name), and its name into the default profile
    /// setting.
    pub(crate) fn set_default_terminal_profile(
        &mut self,
        profile: &AvailableProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(serde_json::Value::Object(mut all)) = self.settings.value(PROFILES_SETTING) {
            let mut entry = serde_json::Map::new();
            entry.insert("path".into(), profile.path.clone().into());
            if !profile.args.is_empty() {
                entry.insert("args".into(), profile.args.clone().into());
            }
            if !profile.env.is_empty() {
                let env: serde_json::Map<String, serde_json::Value> = profile
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone().into()))
                    .collect();
                entry.insert("env".into(), env.into());
            }
            all.insert(profile.name.clone(), entry.into());
            if self
                .write_user_setting(PROFILES_SETTING, all.into(), window, cx)
                .is_err()
            {
                return;
            }
        }
        self.write_user_setting(
            DEFAULT_PROFILE_SETTING,
            profile.name.clone().into(),
            window,
            cx,
        )
        .ok();
        cx.notify();
    }

    /// `workbench.action.terminal.openNativeConsole`: the external terminal
    /// (`terminal.external.osxExec`) opens in the window's folder, else the folder of the
    /// active file, else where it likes.
    pub fn open_native_console(&mut self, cx: &mut Context<Self>) {
        let terminal = self
            .settings
            .value(EXTERNAL_TERMINAL_SETTING)
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| DEFAULT_EXTERNAL_TERMINAL.to_string());
        let folder: Option<PathBuf> = self.folder.clone().or_else(|| {
            self.active_document()
                .and_then(|d| d.path.as_deref())
                .and_then(Path::parent)
                .map(Path::to_path_buf)
        });
        let runner: ExternalRunner = match cx.try_global::<ExternalTerminalRunner>() {
            Some(r) => r.0.clone(),
            None => Rc::new(spawn_detached),
        };
        if let Err(err) = open_external_terminal(&*runner, &terminal, folder.as_deref()) {
            self.notify_error(err.to_string(), cx);
        }
    }

    /// `workbench.action.terminal.killActiveTab`: the tab the tabs list is on closes, and the
    /// list keeps the keyboard.
    pub fn kill_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .tabs_cursor
            .filter(|id| self.terminals.get(*id).is_some())
            .or_else(|| self.terminals.active().map(|t| t.id));
        let Some(id) = id else {
            return;
        };
        self.kill_terminal(id, window, cx);
        self.focus_terminal_tabs(window, cx);
    }
}

pub fn register_terminal_action_commands(reg: &mut Registry<crate::globals::AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let mut add =
        |id: &'static str, title: &'static str, category: Option<&'static str>, f: Run| {
            register_on_workbench(reg, id, title, category, f);
        };
    let terminal = Some("Terminal");
    add(
        RUN_SELECTED_TEXT,
        strings::RUN_SELECTED_TEXT,
        terminal,
        |wb, w, cx| wb.run_selected_text(w, cx),
    );
    add(
        RUN_ACTIVE_FILE,
        strings::RUN_ACTIVE_FILE,
        terminal,
        |wb, w, cx| wb.run_active_file(w, cx),
    );
    add(RENAME, strings::RENAME, terminal, |wb, w, cx| {
        wb.rename_terminal(w, cx)
    });
    add(RENAME_ACTIVE_TAB, strings::RENAME, terminal, |wb, w, cx| {
        wb.rename_active_tab(w, cx)
    });
    add(
        SELECT_DEFAULT_SHELL,
        strings::SELECT_DEFAULT_PROFILE,
        terminal,
        |wb, w, cx| wb.select_default_terminal_profile(w, cx),
    );
    add(
        OPEN_NATIVE_CONSOLE,
        strings::OPEN_EXTERNAL,
        None,
        |wb, _, cx| wb.open_native_console(cx),
    );
    add(KILL_ACTIVE_TAB, strings::KILL, terminal, |wb, w, cx| {
        wb.kill_active_tab(w, cx)
    });
}
