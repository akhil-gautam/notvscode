//! The Terminal panel view: terminal groups (split side by side), the active terminal, and
//! the `workbench.action.terminal.*` commands (VS Code's `TerminalService` and
//! `TerminalGroupService`).
use crate::{globals::AppHandler, panel::PanelView, workbench::Workbench};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, Global, Subscription, Window, div,
    prelude::*,
};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_keymap::ContextKeys;
use nv_terminal::{
    Launch, LaunchContext, Terminal, TerminalOptions, TerminalSize,
    alacritty_terminal::term::TermMode, default_launch,
};
use nv_terminal_view::{TerminalView, TerminalViewEvent};
use std::rc::Rc;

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

/// Start real shells from now on.
pub fn enable_pty(cx: &mut App) {
    cx.set_global(TerminalBackend::Pty);
}

/// The context keys the terminal sets (see `CONTEXT_KEYS`).
pub const TERMINAL_CONTEXT_KEYS: [&str; 9] = [
    "terminalProcessSupported",
    "terminalHasBeenCreated",
    "terminalIsOpen",
    "terminalFocus",
    "terminalFocusInAny",
    "terminalTextSelected",
    "terminalTextSelectedInFocused",
    "terminalAltBufferActive",
    "terminalSplitPaneActive",
];

pub struct TerminalInstance {
    pub id: u32,
    pub view: Entity<TerminalView>,
    pub launch: Launch,
    _subscription: Subscription,
}

impl TerminalInstance {
    /// The tab label, VS Code's default `terminal.integrated.tabs.title` (`${process}`): the
    /// program's title or foreground process, else the shell's name.
    pub fn title(&self, cx: &App) -> String {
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

    /// The terminal whose view has focus (in an active window).
    pub fn focused(&self, cx: &App) -> Option<&TerminalInstance> {
        self.all().find(|t| t.view.read(cx).is_focused())
    }

    fn set_active(&mut self, id: u32) {
        if let Some((g, i)) = self.position(id) {
            self.active_group = g;
            self.groups[g].active = i;
        }
    }
}

/// The size a terminal starts at, before its first layout fits it to the pane.
const INITIAL_SIZE: TerminalSize = TerminalSize {
    cols: 80,
    rows: 24,
    cell_width: 7.0,
    cell_height: 14.0,
};

impl Workbench {
    /// Start a terminal with the default profile in the workspace folder, as a new group or
    /// (with `split`) beside the active terminal, and focus it. A shell that cannot start
    /// shows VS Code's `launchFail` message.
    pub fn create_terminal(
        &mut self,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        let settings = self.settings.settings();
        let ctx = LaunchContext::current(self.folder.clone(), env!("CARGO_PKG_VERSION"));
        let launch = default_launch(&settings.terminal, &ctx);
        let options = TerminalOptions::from_settings(&settings.terminal);
        let terminal = match cx
            .try_global::<TerminalBackend>()
            .copied()
            .unwrap_or_default()
        {
            TerminalBackend::Pty => Terminal::spawn(&launch, INITIAL_SIZE, options),
            TerminalBackend::Test => Ok(Terminal::new_test(INITIAL_SIZE, options)),
        };
        let terminal = match terminal {
            Ok(t) => t,
            Err(err) => {
                self.show_error(format!("The terminal process failed to launch: {err}."));
                cx.notify();
                return None;
            }
        };
        let style = crate::settings::terminal_style(settings, cx);
        let view = cx.new(|cx| TerminalView::new(terminal, style, window, cx));
        view.update(cx, |v, _| {
            v.set_link_roots(launch.cwd.clone(), ctx.home.clone())
        });
        let id = self.terminals.next_id;
        self.terminals.next_id += 1;
        let subscription = cx.subscribe_in(&view, window, move |wb, _, ev, window, cx| {
            wb.on_terminal_event(id, ev, window, cx)
        });
        let instance = TerminalInstance {
            id,
            view: view.clone(),
            launch,
            _subscription: subscription,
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
                self.terminals.active_group = self.terminals.groups.len() - 1;
            }
        }
        self.terminals.created = true;
        self.panel_visible = true;
        self.panel_view = PanelView::Terminal;
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
        Some(id)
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
        let Some(t) = self.terminals.get(id) else {
            return;
        };
        if let Some(code) = code.filter(|&c| c != 0)
            && self.settings.settings().terminal.show_exit_alert
        {
            let message = format!(
                "The terminal process \"{}\" terminated with exit code: {code}.",
                t.launch.command_line()
            );
            self.show_error(message);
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
            self.terminals.groups.remove(g);
            if self.terminals.active_group >= g && self.terminals.active_group > 0 {
                self.terminals.active_group -= 1;
            }
        } else if group.active >= group.instances.len() || group.active > i {
            group.active = group.active.saturating_sub(1);
        }
        if self.terminals.is_empty() {
            if self.panel_view == PanelView::Terminal {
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
        ctx.set_bool("terminalFocusInAny", focused.is_some());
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

    /// The terminal view's body: the active group's terminals side by side.
    pub(crate) fn render_terminal_body(&self) -> AnyElement {
        let views = self
            .terminals
            .active_group()
            .map(|g| {
                g.instances
                    .iter()
                    .map(|t| t.view.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        div()
            .debug_selector(|| "terminal-body".into())
            .size_full()
            .flex()
            .children(
                views
                    .into_iter()
                    .map(|v| div().flex_1().min_w_0().h_full().child(v)),
            )
            .into_any_element()
    }

    /// Open a cmd+clicked link: a URL in the browser, a file in the editor at its line and
    /// column, a folder in the Explorer.
    pub(crate) fn open_terminal_link(
        &mut self,
        target: nv_terminal::links::LinkTarget,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let nv_terminal::links::LinkTarget::Url(url) = target {
            cx.open_url(&url);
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
}
