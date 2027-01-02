//! The Terminal panel view: terminal groups (split side by side), the active terminal, and
//! the `workbench.action.terminal.*` commands (VS Code's `TerminalService` and
//! `TerminalGroupService`).
use crate::{
    globals::{AppHandler, ThemeExt},
    layout as l,
    panel::{PanelView, panel_action},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, Global, SharedString, Subscription,
    Task, Window, div, prelude::*, px,
};
use nv_command::Args;
use nv_command::{CommandId, CommandMeta, Registry};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_terminal::shell_env::{self, Probe, SHELL_ENV_TIMEOUT};
use nv_terminal::{
    Launch, LaunchContext, Terminal, TerminalOptions, TerminalSize,
    alacritty_terminal::term::TermMode, default_launch, links::LinkTarget,
};
use nv_terminal_view::{TerminalView, TerminalViewEvent};
use std::{rc::Rc, sync::Arc, time::Duration};

/// How terminals start: a shell in a pseudoterminal (the app calls [`enable_pty`]), or a
/// terminal with no process (tests: gpui's test scheduler cannot take wakeups from the PTY
/// thread).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalBackend {
    #[default]
    Test,
    Pty,
}
impl Global for TerminalBackend {}

/// Start real shells from now on, and read the login shell's environment for them in the
/// background (an app started from the Dock lacks it).
pub fn enable_pty(cx: &mut App) {
    enable_pty_with(shell_env::resolve_in_background(), cx);
}

/// [`enable_pty`] with `probe` as its read of the login shell's environment (`None`: there
/// is none to wait for).
pub fn enable_pty_with(probe: Option<Arc<Probe>>, cx: &mut App) {
    cx.set_global(TerminalBackend::Pty);
    if let Some(probe) = probe {
        use_shell_env(probe, cx);
    }
}

/// How many shells terminals have started (with either backend) once a test installs it. For
/// tests only (nv_shell has no test-support feature to gate it behind).
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct StartedShells(pub Arc<std::sync::atomic::AtomicUsize>);
impl Global for StartedShells {}

/// The read of the login shell's environment that terminals start from.
pub struct ShellEnvProbe(pub Arc<Probe>);
impl Global for ShellEnvProbe {}

/// How often a wait for the login shell's environment looks at it.
const SHELL_ENV_POLL: Duration = Duration::from_millis(25);

/// Terminals start from `probe`'s environment, and one created before it is read waits for
/// it, at most [`SHELL_ENV_TIMEOUT`] (VS Code awaits `getResolvedShellEnv`). A read that
/// fails is reported, as VS Code's notification is.
pub fn use_shell_env(probe: Arc<Probe>, cx: &mut App) {
    cx.set_global(ShellEnvProbe(probe.clone()));
    cx.spawn(async move |cx| {
        // The read ends by itself: it is killed at its own timeout.
        while probe.pending() {
            cx.background_executor().timer(SHELL_ENV_POLL).await;
        }
        if let Some(Err(err)) = probe.result() {
            let text = err.to_string();
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                Workbench::update_active(cx, move |wb, _, cx| {
                    wb.show_error(text);
                    cx.notify();
                })
            })
            .await;
        }
    })
    .detach();
}

/// How soon after its launch an exit counts as a failure to launch (VS Code
/// `ProcessState.KilledDuringLaunch`).
const LAUNCH_WINDOW: std::time::Duration = std::time::Duration::from_millis(500);

pub struct TerminalInstance {
    pub id: u32,
    pub view: Entity<TerminalView>,
    pub launch: Launch,
    /// When it was launched (the executor's clock).
    started: std::time::Instant,
    /// Shown, its shell waiting for the login shell's environment.
    waiting: bool,
    /// The wait for that environment; it ends with the terminal.
    _wait: Option<Task<()>>,
    _subscription: Subscription,
    /// Its find widget, made when it is first opened.
    pub find: Option<crate::terminal_find::TerminalFind>,
    /// The name the user gave it (`workbench.action.terminal.rename`): the tab shows it in
    /// place of the program's title until it is reset.
    pub title_override: Option<String>,
    /// What it runs instead of the user's shell, when an extension or a task made it.
    pub(crate) own: Option<Arc<Own>>,
    /// Its task is over; it stays with what the task wrote.
    pub(crate) over: bool,
}

/// What a terminal runs when it is not simply the user's shell.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Own {
    pub(crate) name: Option<String>,
    /// The program and its arguments; the user's shell when `None`.
    pub(crate) program: Option<(String, Vec<String>)>,
    /// A command line for the user's shell, which ends with it.
    pub(crate) command: Option<String>,
    pub(crate) cwd: Option<std::path::PathBuf>,
    /// Variables to set, or to take away.
    pub(crate) env: Vec<(String, Option<String>)>,
    pub(crate) banner: String,
    /// A task: its end is the task's, which says so in the terminal.
    pub(crate) task: bool,
}

impl Own {
    fn apply(&self, launch: &mut Launch) {
        if let Some((program, args)) = &self.program {
            launch.program = program.clone();
            launch.args = args.clone();
        }
        if let Some(command) = &self.command {
            // As VS Code's tasks: no login shell, its environment is there already.
            launch.args.retain(|a| a != "-l" && a != "--login");
            if !launch.args.iter().any(|a| a == "-c") {
                launch.args.push("-c".to_string());
            }
            launch.args.push(command.clone());
        }
        if let Some(cwd) = &self.cwd {
            launch.cwd = Some(cwd.clone());
        }
        for (name, value) in &self.env {
            match value {
                Some(value) => {
                    launch.env.insert(name.clone(), value.clone());
                    launch.env_remove.retain(|n| n != name);
                }
                None => {
                    launch.env.remove(name);
                    launch.env_remove.push(name.clone());
                }
            }
        }
        launch.banner = self.banner.clone();
    }
}

impl TerminalInstance {
    /// Whether its shell waits for the login shell's environment. For tests only (nv_shell
    /// has no test-support feature to gate it behind).
    #[doc(hidden)]
    pub fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// The tab label, VS Code's default `terminal.integrated.tabs.title` (`${process}`): the
    /// program's title or foreground process, else the shell's name.
    pub fn title(&self, cx: &App) -> String {
        if let Some(name) = &self.title_override {
            return name.clone();
        }
        self.view.read(cx).title().unwrap_or_else(|| {
            std::path::Path::new(&self.launch.program)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.launch.program.clone())
        })
    }
}

/// Terminals shown side by side.
#[derive(Default)]
pub struct TerminalGroup {
    pub instances: Vec<TerminalInstance>,
    pub active: usize,
}

impl TerminalGroup {
    pub fn active(&self) -> Option<&TerminalInstance> {
        self.instances.get(self.active)
    }
}

#[derive(Default)]
pub struct Terminals {
    pub groups: Vec<TerminalGroup>,
    pub active_group: usize,
    next_id: u32,
    /// A terminal was created in this window (`terminalHasBeenCreated`).
    pub created: bool,
    /// Link schemes the user allowed in this session when asked, whether or not the setting
    /// could be written.
    allowed_schemes: Vec<String>,
}

impl Terminals {
    pub fn count(&self) -> usize {
        self.groups.iter().map(|g| g.instances.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    pub fn active_group(&self) -> Option<&TerminalGroup> {
        self.groups.get(self.active_group)
    }

    pub fn active(&self) -> Option<&TerminalInstance> {
        self.active_group()?.active()
    }

    pub fn all(&self) -> impl Iterator<Item = &TerminalInstance> {
        self.groups.iter().flat_map(|g| g.instances.iter())
    }

    /// (group, index) of terminal `id`.
    pub fn position(&self, id: u32) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(g, group)| {
            group
                .instances
                .iter()
                .position(|i| i.id == id)
                .map(|i| (g, i))
        })
    }

    pub fn get(&self, id: u32) -> Option<&TerminalInstance> {
        let (g, i) = self.position(id)?;
        self.groups[g].instances.get(i)
    }

    pub(crate) fn get_mut(&mut self, id: u32) -> Option<&mut TerminalInstance> {
        let (g, i) = self.position(id)?;
        self.groups[g].instances.get_mut(i)
    }

    /// The terminal whose view has focus (in an active window).
    pub fn focused(&self, cx: &App) -> Option<&TerminalInstance> {
        self.all().find(|t| t.view.read(cx).is_focused())
    }

    pub(crate) fn set_active(&mut self, id: u32) {
        if let Some((g, i)) = self.position(id) {
            self.active_group = g;
            self.groups[g].active = i;
        }
    }
}

/// The size a terminal starts at, before its first layout fits it to the pane.
pub(crate) const INITIAL_SIZE: TerminalSize = TerminalSize {
    cols: 80,
    rows: 24,
    cell_width: 7.0,
    cell_height: 14.0,
};

impl Workbench {
    /// Start a terminal with the default profile in the workspace folder, as a new group or
    /// (with `split`) beside the active terminal, and focus it. A shell that cannot start
    /// shows VS Code's `launchFail` message. While the login shell's environment is being
    /// read the terminal shows at once and its shell starts once that is done (VS Code
    /// awaits `getResolvedShellEnv` in the process launch), at most [`SHELL_ENV_TIMEOUT`]
    /// later; what is typed meanwhile goes to the shell.
    pub fn create_terminal(
        &mut self,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        // Workspace Trust: a terminal runs code. Untrusted, the user is asked first
        // (`TerminalInstance._trust`), and the terminal comes after the answer.
        if !self.terminal_allowed() {
            let trust = self.ensure_terminal_trust(window, cx);
            cx.spawn_in(window, async move |this, cx| {
                let granted = trust.await;
                crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                    wb.create_terminal_after_trust(granted, split, window, cx)
                })
                .await;
            })
            .detach();
            return None;
        }
        self.start_terminal(None, split, true, window, cx).ok()
    }

    /// Starts a terminal, where a terminal is allowed to run: the user's shell, or what `own`
    /// says. With `show` the panel opens and the terminal gets the focus. A failure is shown,
    /// and given back.
    pub(crate) fn start_terminal(
        &mut self,
        own: Option<Arc<Own>>,
        split: bool,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u32, String> {
        let probe = cx
            .try_global::<ShellEnvProbe>()
            .map(|p| p.0.clone())
            .filter(|p| p.pending());
        let (launch, home) = self.terminal_launch(own.as_deref(), cx);
        let options = TerminalOptions::from_settings(&self.settings.settings().terminal);
        let terminal = if probe.is_some() {
            Terminal::new_test(INITIAL_SIZE, options)
        } else {
            match self.spawn_shell(&launch, INITIAL_SIZE, options, cx) {
                Ok(t) => t,
                Err(err) => {
                    let why = format!("The terminal process failed to launch: {err}.");
                    self.show_error(why.clone());
                    cx.notify();
                    return Err(why);
                }
            }
        };
        let id = self.add_terminal(terminal, launch, home, split, show, window, cx);
        if let Some(t) = self.terminals.get_mut(id) {
            t.title_override = own.as_ref().and_then(|o| o.name.clone());
            t.own = own;
        }
        if let Some(probe) = probe {
            let wait = cx.spawn_in(window, async move |this, cx| {
                let executor = cx.background_executor().clone();
                let deadline = executor.now() + SHELL_ENV_TIMEOUT;
                while probe.pending() && executor.now() < deadline {
                    executor.timer(SHELL_ENV_POLL).await;
                }
                crate::documents::update_workbench(&this, cx, |wb, window, cx| {
                    wb.start_waiting_terminal(id, window, cx)
                })
                .await;
            });
            if let Some(t) = self.terminals.get_mut(id) {
                t.waiting = true;
                t._wait = Some(wait);
            }
        }
        Ok(id)
    }

    /// The trust question about a new terminal was answered: a terminal when granted (or
    /// allowed meanwhile), else a tab that says why no process runs and starts none.
    fn create_terminal_after_trust(
        &mut self,
        granted: bool,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if granted && self.terminal_allowed() {
            self.create_terminal(split, window, cx);
            return;
        }
        let options = TerminalOptions::from_settings(&self.settings.settings().terminal);
        let mut terminal = Terminal::new_test(INITIAL_SIZE, options);
        terminal.feed(format!("{}\r\n", crate::trust::strings::TERMINAL_DENIED).as_bytes());
        let launch = Launch::default().allowed(false);
        self.add_terminal(terminal, launch, None, split, true, window, cx);
    }

    /// The launch for a new terminal, from the login shell's environment when it has been
    /// read, and the home folder links resolve `~` against.
    /// What a terminal's launch depends on besides the settings.
    pub(crate) fn terminal_launch_context(&self, cx: &App) -> LaunchContext {
        let env = match cx.try_global::<ShellEnvProbe>() {
            Some(probe) => probe.0.env().cloned(),
            None => shell_env::resolved().cloned(),
        };
        LaunchContext::with_env(self.folder.clone(), env!("CARGO_PKG_VERSION"), env)
    }

    fn terminal_launch(&self, own: Option<&Own>, cx: &App) -> (Launch, Option<std::path::PathBuf>) {
        let ctx = self.terminal_launch_context(cx);
        let mut launch = default_launch(&self.settings.settings().terminal, &ctx);
        if let Some(own) = own {
            own.apply(&mut launch);
        }
        (launch.allowed(self.terminal_allowed()), ctx.home)
    }

    fn spawn_shell(
        &self,
        launch: &Launch,
        size: TerminalSize,
        options: TerminalOptions,
        cx: &App,
    ) -> Result<Terminal, nv_terminal::SpawnError> {
        // The last gate: nothing below runs for a launch Workspace Trust refused.
        if !launch.is_allowed() || !self.terminal_allowed() {
            return Err(nv_terminal::SpawnError::Untrusted);
        }
        if let Some(started) = cx.try_global::<StartedShells>() {
            started.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        match cx
            .try_global::<TerminalBackend>()
            .copied()
            .unwrap_or_default()
        {
            TerminalBackend::Pty => Terminal::spawn(launch, size, options),
            TerminalBackend::Test => {
                let mut terminal = Terminal::new_test(size, options);
                terminal.feed(launch.banner.as_bytes());
                Ok(terminal)
            }
        }
    }

    /// Adds `terminal` as a new group or (with `split`) beside the active terminal; with
    /// `show` the panel opens on it and it gets the focus.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_terminal(
        &mut self,
        terminal: Terminal,
        launch: Launch,
        home: Option<std::path::PathBuf>,
        split: bool,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u32 {
        let style = crate::settings::terminal_style(self.settings.settings(), cx);
        let view = cx.new(|cx| TerminalView::new(terminal, style, window, cx));
        view.update(cx, |v, _| v.set_link_roots(launch.cwd.clone(), home));
        let id = self.terminals.next_id;
        self.terminals.next_id += 1;
        let subscription = cx.subscribe_in(&view, window, move |wb, _, ev, window, cx| {
            wb.on_terminal_event(id, ev, window, cx)
        });
        let instance = TerminalInstance {
            id,
            view: view.clone(),
            launch,
            started: cx.background_executor().now(),
            waiting: false,
            _wait: None,
            _subscription: subscription,
            find: None,
            title_override: None,
            own: None,
            over: false,
        };
        let group = self.terminals.active_group;
        match self.terminals.groups.get_mut(group) {
            Some(g) if split => {
                g.active = (g.active + 1).min(g.instances.len());
                g.instances.insert(g.active, instance);
            }
            _ => {
                self.terminals.groups.push(TerminalGroup {
                    instances: vec![instance],
                    active: 0,
                });
                if show || self.terminals.groups.len() == 1 {
                    self.terminals.active_group = self.terminals.groups.len() - 1;
                }
            }
        }
        self.terminals.created = true;
        if !show {
            cx.notify();
            return id;
        }
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
        id
    }

    /// The login shell's environment is read (or the wait is over): terminal `id`, if it is
    /// still open, starts its shell from it. The panel and focus stay as they are.
    fn start_waiting_terminal(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.terminals.get(id).map(|t| t.view.clone()) else {
            return;
        };
        let own = self.terminals.get(id).and_then(|t| t.own.clone());
        let (launch, home) = self.terminal_launch(own.as_deref(), cx);
        let options = TerminalOptions::from_settings(&self.settings.settings().terminal);
        let size = view.read(cx).terminal().size();
        match self.spawn_shell(&launch, size, options, cx) {
            Ok(terminal) => {
                view.update(cx, |v, cx| {
                    v.set_link_roots(launch.cwd.clone(), home);
                    v.start_process(terminal, cx);
                });
                let now = cx.background_executor().now();
                if let Some(t) = self.terminals.get_mut(id) {
                    t.launch = launch;
                    t.started = now;
                    t.waiting = false;
                }
                cx.notify();
            }
            Err(err) => {
                self.show_error(format!("The terminal process failed to launch: {err}."));
                self.kill_terminal(id, window, cx);
            }
        }
    }

    fn on_terminal_event(
        &mut self,
        id: u32,
        ev: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TerminalViewEvent::Focused => {
                self.terminals.set_active(id);
                cx.notify();
            }
            TerminalViewEvent::TitleChanged | TerminalViewEvent::Bell => cx.notify(),
            TerminalViewEvent::Exited(code) => self.terminal_exited(id, *code, window, cx),
            TerminalViewEvent::OpenLink(target) => {
                self.open_terminal_link(target.clone(), window, cx)
            }
        }
    }

    /// The shell exited: its terminal closes; a failure is reported (VS Code's exit alert,
    /// `terminal.integrated.showExitAlert`).
    pub(crate) fn terminal_exited(
        &mut self,
        id: u32,
        code: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.exthost_terminal_exited(id, code, window, cx) {
            return;
        }
        let Some(t) = self.terminals.get(id) else {
            return;
        };
        if let Some(code) = code.filter(|&c| c != 0) {
            // An exit right after the launch is a failure to launch, reported whatever
            // `showExitAlert` says.
            let command = t.launch.command_line();
            let at_launch =
                cx.background_executor().now().duration_since(t.started) < LAUNCH_WINDOW;
            if at_launch {
                self.show_error(format!(
                    "The terminal process \"{command}\" failed to launch (exit code: {code})."
                ));
            } else if self.settings.settings().terminal.show_exit_alert {
                self.show_error(format!(
                    "The terminal process \"{command}\" terminated with exit code: {code}."
                ));
            }
        }
        self.kill_terminal(id, window, cx);
    }

    /// Close terminal `id` (its shell is hung up). The last one closing hides the panel
    /// (`terminal.integrated.hideOnLastClosed`).
    pub fn kill_terminal(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((g, i)) = self.terminals.position(id) else {
            return;
        };
        let had_focus = self.terminals.groups[g].instances[i]
            .view
            .read(cx)
            .is_focused();
        let group = &mut self.terminals.groups[g];
        group.instances.remove(i);
        if group.instances.is_empty() {
            // VS Code `_removeGroup`: an earlier group going moves the active one down; the
            // active group going makes the next one (else the last) active.
            self.terminals.groups.remove(g);
            let groups = self.terminals.groups.len();
            if self.terminals.active_group > g {
                self.terminals.active_group -= 1;
            } else if self.terminals.active_group >= groups {
                self.terminals.active_group = groups.saturating_sub(1);
            }
        } else if group.active >= group.instances.len() || group.active > i {
            group.active = group.active.saturating_sub(1);
        }
        if self.terminals.is_empty() {
            if self.panel_view == PanelView::Terminal
                && self.settings.settings().terminal.hide_on_last_closed
            {
                self.panel_visible = false;
            }
            if had_focus {
                self.focus_active_editor(window, cx);
            }
        } else if had_focus {
            self.focus_active_terminal(window, cx);
        }
        cx.notify();
    }

    /// Focus the active terminal (none: nothing).
    pub fn focus_active_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.terminals.active() {
            window.focus(&t.view.focus_handle(cx), cx);
        }
    }

    /// The terminal ids in tabs order (groups in order, each group's terminals).
    fn tab_ids(&self) -> Vec<u32> {
        self.terminals.all().map(|i| i.id).collect()
    }

    /// `workbench.action.terminal.focusTabs`: the keyboard goes to the tabs list, on the
    /// active terminal's row.
    pub fn focus_terminal_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.count() < 2 {
            // The list shows with more than one terminal; with fewer the terminal is focused.
            return self.focus_terminal(window, cx);
        }
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        self.tabs_cursor = self.terminals.active().map(|i| i.id);
        window.focus(&self.tabs_focus, cx);
        cx.notify();
    }

    /// A `list.*` command on the terminal tabs: moves over the rows, Enter shows that
    /// terminal and focuses it.
    pub(crate) fn terminal_tabs_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::ListCommand as C;
        let ids = self.tab_ids();
        let current = self
            .tabs_cursor
            .and_then(|c| ids.iter().position(|id| *id == c));
        match command {
            C::Move(mv) => {
                if let Some(ix) = crate::lists::move_row(current, ids.len(), mv) {
                    self.tabs_cursor = Some(ids[ix]);
                }
            }
            C::Select => {
                if let Some(id) = current.map(|ix| ids[ix]) {
                    self.focus_terminal_instance(id, window, cx);
                }
            }
            // A plain list: no folds, and the selection is the active terminal.
            C::Expand | C::Collapse | C::CollapseAll | C::ToggleExpand | C::Clear => {}
        }
        cx.notify();
    }

    /// `workbench.action.terminal.focus`: show the terminal view and focus its active
    /// terminal, creating one if there is none.
    pub fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        if self.terminals.is_empty() {
            self.create_terminal(false, window, cx);
        } else {
            self.focus_active_terminal(window, cx);
        }
        cx.notify();
    }

    /// The panel now shows (or hides) its view: showing the terminal view with no terminal
    /// creates one (`TerminalViewPane.setVisible`); it takes focus. Hiding it with a terminal
    /// focused gives focus back to the editor.
    pub(crate) fn panel_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminal_shown = self.panel_visible && self.panel_view == PanelView::Terminal;
        if terminal_shown {
            self.focus_terminal(window, cx);
        } else if self.terminals.focused(cx).is_some() {
            self.focus_active_editor(window, cx);
        }
    }

    /// Focus terminal `id`, making it (and its group) active.
    pub fn focus_terminal_instance(
        &mut self,
        id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminals.set_active(id);
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        self.focus_active_terminal(window, cx);
        cx.notify();
    }

    /// `workbench.action.terminal.split`: a terminal beside the active one (with none, the
    /// first terminal).
    pub fn split_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let split = !self.terminals.is_empty();
        self.create_terminal(split, window, cx);
    }

    /// `focusNextPane` / `focusPreviousPane`: the next or previous terminal in the active
    /// group, wrapping.
    pub fn focus_terminal_pane(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.terminals.groups.get_mut(self.terminals.active_group) else {
            return;
        };
        let n = group.instances.len();
        if n == 0 {
            return;
        }
        group.active = if forward {
            (group.active + 1) % n
        } else {
            (group.active + n - 1) % n
        };
        self.focus_active_terminal(window, cx);
        cx.notify();
    }

    /// `focusNext` / `focusPrevious`: the next or previous group, wrapping.
    pub fn focus_terminal_group(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let n = self.terminals.groups.len();
        if n == 0 {
            return;
        }
        let g = self.terminals.active_group;
        self.terminals.active_group = if forward {
            (g + 1) % n
        } else {
            (g + n - 1) % n
        };
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        self.focus_active_terminal(window, cx);
        cx.notify();
    }

    pub(crate) fn write_terminal_context(&self, ctx: &mut ContextKeys, cx: &App) {
        ctx.set_bool("terminalProcessSupported", true);
        ctx.set_bool("terminalHasBeenCreated", self.terminals.created);
        ctx.set_bool(
            "terminalIsOpen",
            self.panel_visible && self.panel_view == PanelView::Terminal,
        );
        let focused = self.terminals.focused(cx);
        ctx.set_bool("terminalFocus", focused.is_some());
        // The tabs list has the keyboard; it always has a single selection.
        let tabs =
            self.tabs_focused && self.panel_visible && self.panel_view == PanelView::Terminal;
        ctx.set_bool("terminalTabsFocus", tabs);
        ctx.set_bool("terminalTabsSingularSelection", tabs);
        // Focus inside the terminal includes its find widget's input.
        ctx.set_bool(
            "terminalFocusInAny",
            focused.is_some() || self.terminal_find_has_focus(),
        );
        self.write_terminal_find_context(ctx);
        let active = self.terminals.active();
        ctx.set_bool(
            "terminalTextSelected",
            active.is_some_and(|t| t.view.read(cx).has_selection()),
        );
        ctx.set_bool(
            "terminalTextSelectedInFocused",
            focused.is_some_and(|t| t.view.read(cx).has_selection()),
        );
        ctx.set_bool(
            "terminalAltBufferActive",
            active.is_some_and(|t| {
                t.view
                    .read(cx)
                    .terminal()
                    .mode()
                    .contains(TermMode::ALT_SCREEN)
            }),
        );
        ctx.set_bool(
            "terminalSplitPaneActive",
            focused.is_some()
                && self
                    .terminals
                    .active_group()
                    .is_some_and(|g| g.instances.len() > 1),
        );
    }

    /// The terminal view's body: the active group's terminals side by side, a 1px
    /// `terminal.border` between them, and the tabs list on the right once there is more than
    /// one terminal (`terminal.integrated.tabs.hideCondition`: `singleTerminal`).
    pub(crate) fn render_terminal_body(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let border = color(t, "terminal.border");
        let views = self
            .terminals
            .active_group()
            .map(|g| {
                g.instances
                    .iter()
                    .map(|t| (t.view.clone(), self.render_terminal_find(t, cx)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let panes =
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .children(views.into_iter().enumerate().map(|(i, (v, find))| {
                    div()
                        .debug_selector(move || format!("terminal-pane-{i}"))
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .when(i > 0, |d| d.border_l_1().border_color(border))
                        .child(v)
                        .children(find)
                }));
        div()
            .debug_selector(|| "terminal-body".into())
            .size_full()
            .flex()
            .child(panes)
            .when(self.terminals.count() > 1, |d| {
                d.child(self.render_terminal_tabs(cx))
            })
            .into_any_element()
    }

    /// The tabs list: one row per terminal, `$(terminal) title`, a split group's terminals
    /// prefixed `┌ `, `├ `, `└ `; the active one selected with a 1px
    /// `terminal.tab.activeBorder` bar. Clicking a row focuses that terminal.
    fn render_terminal_tabs(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let fg = color(t, "foreground");
        let selected_bg = color(t, "list.inactiveSelectionBackground");
        let selected_fg = t
            .color("list.inactiveSelectionForeground")
            .map(crate::theme_ext::hsla_of)
            .unwrap_or(fg);
        let hover = color(t, "list.hoverBackground");
        let focus_bg = color(t, "list.activeSelectionBackground");
        let active_border = color(t, "terminal.tab.activeBorder");
        let active_id = self.terminals.active().map(|i| i.id);
        let mut rows = Vec::new();
        for group in &self.terminals.groups {
            let n = group.instances.len();
            for (i, instance) in group.instances.iter().enumerate() {
                let prefix = match (n, i) {
                    (1, _) => "",
                    (_, 0) => "\u{250C} ",
                    (_, i) if i == n - 1 => "\u{2514} ",
                    _ => "\u{251C} ",
                };
                let row = rows.len();
                let id = instance.id;
                let active = active_id == Some(id);
                // The row the keyboard is on while the list has the focus.
                let cursor = self.tabs_focused && self.tabs_cursor == Some(id);
                let text = if active { selected_fg } else { fg };
                rows.push(
                    div()
                        .id(SharedString::from(format!("terminal-tab-{id}")))
                        .debug_selector(move || format!("terminal-tab-{row}"))
                        .relative()
                        .flex_none()
                        .h(px(l::LIST_ROW_HEIGHT))
                        .mx(px(l::TERMINAL_TAB_INSET))
                        .px(px(l::TERMINAL_TAB_PADDING_X))
                        .flex()
                        .items_center()
                        .rounded(px(l::LIST_ROW_RADIUS))
                        .text_size(px(l::PANEL_TAB_FONT))
                        .text_color(text)
                        .when(active, |d| d.bg(selected_bg))
                        .when(cursor, |d| d.bg(focus_bg))
                        .when(!active && !cursor, |d| d.hover(|d| d.bg(hover)))
                        .when(!prefix.is_empty(), |d| {
                            d.child(div().flex_none().child(prefix))
                        })
                        .child(icon(Icon::Terminal, px(16.), text))
                        .child(
                            div()
                                .ml(px(l::TERMINAL_TAB_ICON_GAP))
                                .min_w_0()
                                .text_ellipsis()
                                .child(instance.title(cx)),
                        )
                        .when(active, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.))
                                    .bg(active_border),
                            )
                        })
                        .on_click(cx.listener(move |wb, _, window, cx| {
                            wb.focus_terminal_instance(id, window, cx)
                        })),
                );
            }
        }
        div()
            .id("terminal-tabs")
            .track_focus(&self.tabs_focus)
            .debug_selector(|| "terminal-tabs".into())
            .flex_none()
            .w(px(l::TERMINAL_TABS_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(color(t, "terminal.border"))
            .children(rows)
            .into_any_element()
    }

    /// The Terminal view's title actions (VS Code's `ViewTitle` menu with the default
    /// `terminal.integrated.tabs.showActiveTerminal` and `showActions`,
    /// `singleTerminalOrNarrow`): with one group, the active terminal's name, New Terminal,
    /// Split Terminal and Kill; with more, New Terminal only (the tabs list has the rest).
    pub(crate) fn render_terminal_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        let fg = color(t, "icon.foreground");
        let single_group = self.terminals.groups.len() == 1;
        let mut actions = Vec::new();
        if single_group && let Some(active) = self.terminals.active() {
            actions.push(
                div()
                    .id("terminal-single-tab")
                    .debug_selector(|| "terminal-single-tab".into())
                    .flex_none()
                    .h(px(l::TOOLBAR_BUTTON))
                    .ml(px(l::PANEL_ACTION_GAP))
                    .px(px(l::SINGLE_TERMINAL_TAB_PADDING))
                    .flex()
                    .items_center()
                    .rounded(px(l::LIST_ROW_RADIUS))
                    .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                    .text_size(px(l::PANEL_TAB_FONT))
                    .text_color(fg)
                    .child(icon(Icon::Terminal, px(16.), fg))
                    .child(
                        div()
                            .ml(px(l::TERMINAL_TAB_ICON_GAP))
                            .child(active.title(cx)),
                    )
                    .on_click(cx.listener(|wb, _, window, cx| {
                        wb.run_command("workbench.action.terminal.focus", window, cx)
                    }))
                    .into_any_element(),
            );
        }
        actions.push(
            panel_action(
                "terminal-new",
                Icon::Add,
                Some("workbench.action.terminal.new"),
                cx,
            )
            .into_any_element(),
        );
        if single_group {
            actions.push(
                panel_action(
                    "terminal-split",
                    Icon::SplitHorizontal,
                    Some("workbench.action.terminal.split"),
                    cx,
                )
                .into_any_element(),
            );
            actions.push(
                panel_action(
                    "terminal-kill",
                    Icon::Trash,
                    Some("workbench.action.terminal.kill"),
                    cx,
                )
                .into_any_element(),
            );
        }
        actions
    }

    /// Run `f` on the active terminal's view (none: nothing).
    pub fn with_active_terminal(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TerminalView, &mut Context<TerminalView>),
    ) {
        if let Some(view) = self.terminals.active().map(|t| t.view.clone()) {
            view.update(cx, f);
        }
    }

    /// `workbench.action.terminal.paste`: the clipboard's text into the active terminal, after
    /// `terminal.integrated.enableMultiLinePasteWarning` (VS Code `shouldPasteMultiline`):
    /// several lines ask first, with "Paste", "Paste as one line" and Cancel. (The dialog's
    /// "Do not ask me again" checkbox is not offered: the platform prompt has none; the
    /// setting is in the user settings.)
    pub fn paste_into_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use nv_terminal::input::{PasteCheck, paste_check};
        let Some(view) = self.terminals.active().map(|t| t.view.clone()) else {
            return;
        };
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let mode = self
            .settings
            .settings()
            .terminal
            .enable_multi_line_paste_warning;
        let bracketed = view.read(cx).bracketed_paste();
        match paste_check(&text, mode, bracketed) {
            PasteCheck::Paste => view.update(cx, |v, cx| v.paste_text(&text, cx)),
            PasteCheck::PasteInstead(text) => view.update(cx, |v, cx| v.paste_text(&text, cx)),
            PasteCheck::Ask(ask) => {
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    &ask.message,
                    Some(&ask.detail),
                    &["Paste", "Paste as one line", "Cancel"],
                    cx,
                );
                let (window, view) = (window.window_handle(), view.downgrade());
                cx.spawn(async move |_, cx| {
                    let text = match answer.await.ok() {
                        Some(0) => ask.text.clone(),
                        Some(1) => ask.as_one_line(),
                        _ => return,
                    };
                    // The answer lands around AppKit's sheet run loop: a busy app pastes a
                    // frame later.
                    nv_widgets::busy::update_when_free(window, &view, cx, |v, cx| {
                        v.paste_text(&text, cx)
                    })
                    .await;
                })
                .detach();
            }
        }
    }

    /// `workbench.action.terminal.killAll`: every terminal closes.
    pub fn kill_all_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u32> = self.terminals.all().map(|t| t.id).collect();
        for id in ids {
            self.kill_terminal(id, window, cx);
        }
    }

    /// Settings or the theme changed: every terminal takes the new style and options.
    pub(crate) fn apply_terminal_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.settings();
        let style = crate::settings::terminal_style(settings, cx);
        let options = TerminalOptions::from_settings(&settings.terminal);
        let views: Vec<_> = self.terminals.all().map(|t| t.view.clone()).collect();
        for view in views {
            view.update(cx, |v, cx| {
                v.set_style(style.clone(), cx);
                v.update_terminal(cx, |t| t.set_options(&options));
            });
        }
    }

    /// Open a cmd+clicked URL if its scheme is in `terminal.integrated.allowedLinkSchemes`,
    /// else after asking (VS Code's `linkHandler.activate`): "Allow {scheme}" opens it and
    /// adds the scheme to the setting.
    fn open_terminal_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((scheme, _)) = url.split_once(':') else {
            tracing::warn!(kind = "url", "refused a terminal link without a scheme");
            return;
        };
        let scheme = scheme.to_string();
        // Schemes are case-insensitive (RFC 3986); VS Code compares the text as it is.
        let allowed = |list: &[String]| list.iter().any(|s| s.eq_ignore_ascii_case(&scheme));
        if allowed(&self.settings.settings().terminal.allowed_link_schemes)
            || allowed(&self.terminals.allowed_schemes)
        {
            cx.open_url(&url);
            return;
        }
        let allow = format!("Allow {scheme}");
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!(
                "Opening URIs can be insecure, do you want to allow opening links with the scheme {scheme}?"
            ),
            None,
            &[allow.as_str(), "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            crate::documents::update_workbench(&this, cx, |wb, window, cx| {
                wb.terminals.allowed_schemes.push(scheme.clone());
                let mut list = wb.settings.settings().terminal.allowed_link_schemes.clone();
                list.push(scheme.clone());
                wb.write_user_setting(
                    "terminal.integrated.allowedLinkSchemes",
                    list.into(),
                    window,
                    cx,
                )
                .ok();
                // In the same update: a separate one could find the app busy and be dropped.
                cx.open_url(&url);
            })
            .await;
        })
        .detach();
    }

    /// Open a cmd+clicked link: a URL in the browser, a file in the editor at its line and
    /// column, a folder of the workspace in the Explorer (VS Code's "Focus folder in
    /// explorer"); a folder outside it is shown in Finder, where VS Code opens a new window.
    pub fn open_terminal_link(
        &mut self,
        target: LinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            LinkTarget::Url(url) => self.open_terminal_url(url, window, cx),
            LinkTarget::File { path, line, col } => {
                if let Some(line) = line {
                    let col = col.unwrap_or(1).saturating_sub(1) as usize;
                    self.pending_selection = Some((path.clone(), line.saturating_sub(1), col..col));
                }
                self.open_path(path, window, cx);
            }
            LinkTarget::Folder(path) => {
                if self.folder.as_deref().is_some_and(|f| path.starts_with(f)) {
                    self.focus_explorer(window, cx);
                    self.reveal_in_explorer(path, window, cx);
                } else {
                    cx.reveal_path(&path);
                }
            }
        }
    }
}

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        CommandMeta {
            id: CommandId(id),
            title,
            category: Some("Terminal"),
        },
        Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
    )
    .expect("unique");
}

pub fn register_terminal_commands(reg: &mut Registry<AppHandler>) {
    register(
        reg,
        "workbench.action.terminal.new",
        "Create New Terminal",
        |wb, window, cx| {
            wb.create_terminal(false, window, cx);
        },
    );
    register(
        reg,
        "workbench.action.terminal.split",
        "Split Terminal",
        |wb, window, cx| wb.split_terminal(window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.kill",
        "Kill the Active Terminal Instance",
        |wb, window, cx| {
            if let Some(id) = wb.terminals.active().map(|t| t.id) {
                wb.kill_terminal(id, window, cx);
            }
        },
    );
    register(
        reg,
        "workbench.action.terminal.focus",
        "Focus Terminal",
        |wb, window, cx| wb.focus_terminal(window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.focusTabs",
        "Focus Terminal Tabs View",
        |wb, window, cx| wb.focus_terminal_tabs(window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.focusNext",
        "Focus Next Terminal Group",
        |wb, window, cx| wb.focus_terminal_group(true, window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.focusPrevious",
        "Focus Previous Terminal Group",
        |wb, window, cx| wb.focus_terminal_group(false, window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.focusNextPane",
        "Focus Next Terminal in Terminal Group",
        |wb, window, cx| wb.focus_terminal_pane(true, window, cx),
    );
    register(
        reg,
        "workbench.action.terminal.focusPreviousPane",
        "Focus Previous Terminal in Terminal Group",
        |wb, window, cx| wb.focus_terminal_pane(false, window, cx),
    );
    let on_view = |reg: &mut Registry<AppHandler>,
                   id: &'static str,
                   title: &'static str,
                   f: fn(&mut TerminalView, &mut Context<TerminalView>)| {
        register(reg, id, title, move |wb, _, cx| {
            wb.with_active_terminal(cx, f)
        });
    };
    on_view(
        reg,
        "workbench.action.terminal.copySelection",
        "Copy Selection",
        |v, cx| {
            v.copy_selection(cx);
        },
    );
    register(
        reg,
        "workbench.action.terminal.paste",
        "Paste into Active Terminal",
        Workbench::paste_into_terminal,
    );
    on_view(
        reg,
        "workbench.action.terminal.selectAll",
        "Select All",
        TerminalView::select_all,
    );
    on_view(
        reg,
        "workbench.action.terminal.clearSelection",
        "Clear Selection",
        TerminalView::clear_selection,
    );
    on_view(reg, "workbench.action.terminal.clear", "Clear", |v, cx| {
        v.update_terminal(cx, |t| t.clear())
    });
    on_view(
        reg,
        "workbench.action.terminal.scrollDown",
        "Scroll Down (Line)",
        |v, cx| v.update_terminal(cx, |t| t.scroll_lines(-1)),
    );
    on_view(
        reg,
        "workbench.action.terminal.scrollUp",
        "Scroll Up (Line)",
        |v, cx| v.update_terminal(cx, |t| t.scroll_lines(1)),
    );
    on_view(
        reg,
        "workbench.action.terminal.scrollDownPage",
        "Scroll Down (Page)",
        |v, cx| v.update_terminal(cx, |t| t.scroll_page(false)),
    );
    // VS Code registers this one without a category, so the palette lists it bare.
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.terminal.scrollUpPage"),
            title: "Scroll Up (Page)",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                wb.with_active_terminal(cx, |v, cx| v.update_terminal(cx, |t| t.scroll_page(true)))
            })
        }),
    )
    .expect("unique");
    on_view(
        reg,
        "workbench.action.terminal.scrollToBottom",
        "Scroll to Bottom",
        |v, cx| v.update_terminal(cx, |t| t.scroll_to_bottom()),
    );
    on_view(
        reg,
        "workbench.action.terminal.scrollToTop",
        "Scroll to Top",
        |v, cx| v.update_terminal(cx, |t| t.scroll_to_top()),
    );
    register(
        reg,
        "workbench.action.terminal.killAll",
        "Kill All Terminals",
        |wb, window, cx| wb.kill_all_terminals(window, cx),
    );
    // `{ "text": "…" }` goes to the active terminal as typed.
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.terminal.sendSequence"),
            title: "Send Sequence",
            category: None,
        },
        Rc::new(|args: &Args, _window, cx| {
            let Some(text) = args.get::<String>("text") else {
                return;
            };
            Workbench::update_active(cx, move |wb, _, cx| {
                wb.with_active_terminal(cx, |v, cx| v.send_text(&text, cx))
            });
        }),
    )
    .expect("unique");
}
