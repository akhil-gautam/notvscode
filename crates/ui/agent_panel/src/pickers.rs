//! The input toolbar's pickers, as VS Code's chat input has them: the agent (session type),
//! whether a new chat works in the workspace or a worktree of its own, the agent's mode, and
//! each of its select options (the model first). A picker is a label with a chevron; it opens
//! a menu above the input.
use crate::{codicon, metrics as m, panel::AgentPanel};
use gpui::{
    AnyElement, Context, ElementId, IntoElement, KeyDownEvent, ParentElement, SharedString, Styled,
    Window, deferred, div, prelude::*, px,
};
use nv_acp::schema::v1::{
    SessionConfigKind, SessionConfigOptionCategory, SessionConfigSelectOptions,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerId {
    /// `workbench.action.chat.openAgentPicker`-ish: which CLI runs the chat.
    Agent,
    /// Where a new chat works: the workspace, or a git worktree of its own.
    Isolation,
    /// `workbench.action.chat.openModePicker`.
    Mode,
    /// A session config option (`workbench.action.chat.openModelPicker` opens the model's).
    Config(String),
}

/// The isolation picker's options.
const WORKSPACE: &str = "workspace";
const WORKTREE: &str = "worktree";
/// The isolation menu's last row: not an option, it opens the worktrees page (ours).
pub const MANAGE_WORKTREES: &str = "manage-worktrees";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerOption {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub id: PickerId,
    /// The menu's accessible name (`Open Model Picker`).
    pub title: String,
    pub current: String,
    pub options: Vec<PickerOption>,
    /// Changing it now is not allowed (a turn is running).
    pub disabled: bool,
}

impl Picker {
    pub fn label(&self) -> String {
        self.options
            .iter()
            .find(|o| o.id == self.current)
            .map(|o| o.name.clone())
            .unwrap_or_else(|| self.current.clone())
    }
}

/// The open menu: which picker, and the highlighted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenMenu {
    pub picker: PickerId,
    pub highlighted: usize,
}

impl AgentPanel {
    /// The pickers the toolbar shows now, left to right.
    pub fn pickers(&self) -> Vec<Picker> {
        let busy = self.is_busy();
        let mut out = Vec::new();
        if let Some(agents) = &self.agents {
            // What can run first, then what could be installed.
            let missing = agents.list.iter().filter(|a| !a.installed());
            out.push(Picker {
                id: PickerId::Agent,
                title: "Open Agent Picker".into(),
                current: self.agent_id.clone().unwrap_or_default(),
                options: agents
                    .installed()
                    .chain(missing)
                    .map(|a| PickerOption {
                        id: a.spec.id.clone(),
                        name: a.spec.name.clone(),
                        enabled: a.installed(),
                    })
                    .collect(),
                disabled: busy,
            });
        }
        let thread = self.thread();
        if self.worktrees || thread.worktree.is_some() {
            let worktree = thread.worktree.as_ref();
            // A chat keeps where it started.
            let started = !thread.entries.is_empty() || self.session().is_some();
            out.push(Picker {
                id: PickerId::Isolation,
                title: "Isolation".into(),
                // Once started, where the chat really works: never a worktree it does not have.
                current: if worktree.is_some() || (self.isolate && !started) {
                    WORKTREE.into()
                } else {
                    WORKSPACE.into()
                },
                options: vec![
                    PickerOption {
                        id: WORKSPACE.into(),
                        name: "Workspace".into(),
                        enabled: true,
                    },
                    PickerOption {
                        id: WORKTREE.into(),
                        // Once made, the worktree's branch.
                        name: worktree.map_or_else(|| "Worktree".into(), |w| w.branch.clone()),
                        enabled: true,
                    },
                    PickerOption {
                        id: MANAGE_WORKTREES.into(),
                        name: "Manage worktrees…".into(),
                        enabled: true,
                    },
                ],
                disabled: worktree.is_some() || started || busy,
            });
        }
        let Some(session) = self.session() else {
            return out;
        };
        if let Some(modes) = session.modes().filter(|m| m.available_modes.len() > 1) {
            out.push(Picker {
                id: PickerId::Mode,
                title: "Open Mode Picker".into(),
                current: modes.current_mode_id.0.to_string(),
                options: modes
                    .available_modes
                    .iter()
                    .map(|m| PickerOption {
                        id: m.id.0.to_string(),
                        name: m.name.clone(),
                        enabled: true,
                    })
                    .collect(),
                disabled: false,
            });
        }
        let mut configs: Vec<&nv_acp::schema::v1::SessionConfigOption> =
            session.config_options().iter().collect();
        // The model picker first, as VS Code places it.
        configs.sort_by_key(|o| !matches!(o.category, Some(SessionConfigOptionCategory::Model)));
        for option in configs {
            let SessionConfigKind::Select(select) = &option.kind else {
                continue;
            };
            let options: Vec<PickerOption> = match &select.options {
                SessionConfigSelectOptions::Ungrouped(list) => list
                    .iter()
                    .map(|o| PickerOption {
                        id: o.value.0.to_string(),
                        name: o.name.clone(),
                        enabled: true,
                    })
                    .collect(),
                SessionConfigSelectOptions::Grouped(groups) => groups
                    .iter()
                    .flat_map(|g| g.options.iter())
                    .map(|o| PickerOption {
                        id: o.value.0.to_string(),
                        name: o.name.clone(),
                        enabled: true,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            if options.len() < 2 {
                continue;
            }
            let model = matches!(option.category, Some(SessionConfigOptionCategory::Model));
            out.push(Picker {
                id: PickerId::Config(option.id.0.to_string()),
                title: if model {
                    "Open Model Picker".into()
                } else {
                    option.name.clone()
                },
                current: select.current_value.0.to_string(),
                options,
                disabled: busy,
            });
        }
        out
    }

    /// The model picker's id, if the agent offers one.
    fn model_picker(&self) -> Option<PickerId> {
        let session = self.session()?;
        session
            .config_options()
            .iter()
            .find(|o| matches!(o.category, Some(SessionConfigOptionCategory::Model)))
            .map(|o| PickerId::Config(o.id.0.to_string()))
    }

    /// `workbench.action.chat.openModelPicker`.
    pub fn open_model_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.model_picker() {
            self.toggle_picker(id, cx);
        }
    }

    /// `workbench.action.chat.openModePicker`.
    pub fn open_mode_picker(&mut self, cx: &mut Context<Self>) {
        self.toggle_picker(PickerId::Mode, cx);
    }

    /// Open (or close, if open) `picker`'s menu.
    pub fn toggle_picker(&mut self, picker: PickerId, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|m| m.picker == picker) {
            self.menu = None;
        } else if let Some(p) = self
            .pickers()
            .into_iter()
            .find(|p| p.id == picker && !p.disabled)
        {
            let highlighted = p
                .options
                .iter()
                .position(|o| o.id == p.current)
                .unwrap_or(0);
            self.menu = Some(OpenMenu {
                picker,
                highlighted,
            });
        }
        cx.notify();
    }

    /// Choose `option` in `picker`; one the picker does not offer now (disabled, or gone) is
    /// ignored. Switching to a mode that approves every tool call asks first
    /// ([`approves_everything`]).
    pub fn pick(
        &mut self,
        picker: &PickerId,
        option: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let offered = self.pickers().into_iter().any(|p| {
            p.id == *picker && !p.disabled && p.options.iter().any(|o| o.id == option && o.enabled)
        });
        if !offered {
            cx.notify();
            return;
        }
        match picker {
            PickerId::Agent => self.set_agent(option, cx),
            PickerId::Isolation if option == MANAGE_WORKTREES => self.show_worktrees(cx),
            PickerId::Isolation => self.isolate = option == WORKTREE,
            PickerId::Mode => self.pick_mode(option, window, cx),
            PickerId::Config(id) => {
                if let Some(s) = self.session_mut() {
                    s.set_config_option(id, option);
                }
            }
        }
        cx.notify();
    }

    /// Switch the agent's mode; to one that approves every tool call, only after the user
    /// enables it (once per mode and session).
    fn pick_mode(&mut self, option: &str, window: &mut Window, cx: &mut Context<Self>) {
        let confirmed = self.enabled_modes.contains(option);
        let Some(session) = self.session_mut() else {
            return;
        };
        let name = session
            .modes()
            .and_then(|m| m.available_modes.iter().find(|x| x.id.0.as_ref() == option))
            .map(|m| m.name.clone())
            .unwrap_or_else(|| option.to_string());
        let current = session.modes().map(|m| m.current_mode_id.0.to_string());
        if !approves_everything(option) || current.as_deref() == Some(option) || confirmed {
            session.set_mode(option);
            return;
        }
        // VS Code's `v4e` (chatPermissionWarnings): "Enable {level}?", its detail, and
        // "Enable" / "Cancel". The "Don't show again" checkbox has no native prompt here;
        // the answer is remembered for the session instead.
        let detail = format!(
            "{name} will auto-approve all tool calls without asking for confirmation. This \
             includes file edits, terminal commands, and external tool calls."
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Enable {name}?"),
            Some(&detail),
            &["Enable", "Cancel"],
            cx,
        );
        let option = option.to_string();
        // The answer is for the chat it was asked in.
        let thread = self.thread().id.clone();
        cx.spawn(async move |this, cx| {
            if answer.await.ok() == Some(0) {
                crate::panel::update_panel(&this, cx, |this, cx| {
                    if this.thread().id != thread {
                        return;
                    }
                    this.enabled_modes.insert(option.clone());
                    if let Some(s) = this.session_mut() {
                        s.set_mode(&option);
                    }
                    cx.notify();
                })
                .await;
            }
        })
        .detach();
    }

    /// Up, down, enter and escape while a menu is open.
    pub(crate) fn menu_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mention_key(ev, cx) || self.slash_key(ev, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(menu) = self.menu.clone() else {
            return;
        };
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return;
        }
        let Some(picker) = self.pickers().into_iter().find(|p| p.id == menu.picker) else {
            self.menu = None;
            return;
        };
        let n = picker.options.len().max(1);
        // The next option that can be picked, `step` rows at a time.
        let next = |step: usize| {
            (1..=n)
                .map(|i| (menu.highlighted + i * step) % n)
                .find(|&i| picker.options.get(i).is_some_and(|o| o.enabled))
                .unwrap_or(menu.highlighted)
        };
        match ev.keystroke.key.as_str() {
            "escape" => self.menu = None,
            "up" => {
                if let Some(open) = &mut self.menu {
                    open.highlighted = next(n - 1);
                }
            }
            "down" => {
                if let Some(open) = &mut self.menu {
                    open.highlighted = next(1);
                }
            }
            "enter" => {
                if let Some(o) = picker.options.get(menu.highlighted).filter(|o| o.enabled) {
                    let id = o.id.clone();
                    self.pick(&picker.id, &id, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn render_pickers(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let mut row = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(m::TOOLBAR_GAP));
        for (i, picker) in self.pickers().into_iter().enumerate() {
            let open = self.menu.as_ref().is_some_and(|m| m.picker == picker.id);
            let id = picker.id.clone();
            let selector = match &picker.id {
                PickerId::Agent => "chat-agent-picker".to_string(),
                PickerId::Isolation => "chat-isolation-picker".to_string(),
                PickerId::Mode => "chat-mode-picker".to_string(),
                PickerId::Config(c) => format!("chat-config-picker-{c}"),
            };
            let fg = if picker.disabled {
                c.description.opacity(0.6)
            } else {
                c.description
            };
            let mut item = div().relative().min_w_0().flex_shrink(1.).child(
                div()
                    .id(ElementId::NamedInteger("chat-picker".into(), i as u64))
                    .debug_selector(move || selector.clone())
                    .h(px(m::CONTROL_HEIGHT))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(m::RADIUS_SMALL))
                    .text_size(px(m::LABEL_FONT_SIZE))
                    .text_color(fg)
                    .when(open, |d| d.bg(c.hover))
                    .when(!picker.disabled, |d| {
                        d.cursor_pointer().hover(move |s| s.bg(c.hover))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(picker.label())),
                    )
                    .child(codicon::glyph(
                        codicon::CHEVRON_DOWN,
                        px(m::COMPACT_ICON),
                        fg,
                    ))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_picker(id.clone(), cx)),
                    ),
            );
            if open {
                item = item.child(self.render_menu(&picker, cx));
            }
            row = row.child(item);
        }
        row.into_any_element()
    }

    fn render_menu(&self, picker: &Picker, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let highlighted = self.menu.as_ref().map(|m| m.highlighted).unwrap_or(0);
        let mut list = div()
            .id("chat-picker-menu")
            .debug_selector(|| "chat-picker-menu".into())
            .max_h(px(m::MENU_MAX_HEIGHT))
            .overflow_y_scroll()
            .absolute()
            .bottom_full()
            .left_0()
            .mb(px(4.))
            .min_w(px(160.))
            .py(px(4.))
            .bg(c.menu_background)
            .border_1()
            .border_color(c.menu_border)
            .rounded(px(m::RADIUS_SMALL + 2.))
            .shadow_md()
            .flex()
            .flex_col()
            .text_size(px(m::FONT_SIZE))
            .text_color(c.menu_foreground)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        for (i, option) in picker.options.iter().enumerate() {
            let selected = option.id == picker.current;
            let pid = picker.id.clone();
            let oid = option.id.clone();
            let hl = i == highlighted && option.enabled;
            let selector = format!("chat-picker-option-{}", option.id);
            // An agent that is not on this machine: its row opens the page to get it from.
            let page = (picker.id == PickerId::Agent && !option.enabled)
                .then(|| nv_agents::install_page(&option.id))
                .flatten();
            list = list.child(
                div()
                    .id(ElementId::NamedInteger(
                        "chat-picker-option".into(),
                        i as u64,
                    ))
                    .debug_selector(move || selector.clone())
                    .mx(px(4.))
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(m::RADIUS_SMALL))
                    .whitespace_nowrap()
                    .when(hl, |d| {
                        d.bg(c.menu_selection)
                            .text_color(c.menu_selection_foreground)
                    })
                    .when(!option.enabled, |d| {
                        d.text_color(c.description.opacity(0.6))
                    })
                    .child(div().w(px(m::ICON)).when(selected, |d| {
                        d.child(codicon::glyph(
                            codicon::CHECK,
                            px(m::ICON),
                            c.menu_foreground,
                        ))
                    }))
                    .child(SharedString::from(option.name.clone()))
                    .when_some(page, |d, page| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(c.hover))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .pl(px(12.))
                                    .text_size(px(m::LABEL_FONT_SIZE))
                                    .child("Install…"),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                cx.open_url(page);
                                cx.notify();
                            }))
                    })
                    .when(option.enabled, |d| {
                        d.cursor_pointer().on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.pick(&pid, &oid, window, cx)
                            }),
                        )
                    }),
            );
        }
        deferred(list).with_priority(1).into_any_element()
    }
}

/// Modes that make the agent act without asking: Claude's `bypassPermissions`, Codex's
/// `full-access` and Gemini's `yolo`.
pub fn approves_everything(mode_id: &str) -> bool {
    matches!(mode_id, "bypassPermissions" | "full-access" | "yolo")
}
