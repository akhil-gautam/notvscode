//! The bottom panel: VS Code's tabs (Problems, Output, Debug Console, Terminal, Ports),
//! the active one underlined, and the Maximize/Restore and Hide Panel actions. Each view's
//! open command toggles it (`Toggle Terminal`, Ctrl+`). The views' own content (a real
//! terminal, output channels, the debug REPL) is not implemented yet.
use crate::{
    globals::{AppHandler, ThemeExt},
    layout::{self as l, ShellColors},
    parts::panel_tab_label,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelView {
    Problems,
    Output,
    DebugConsole,
    #[default]
    Terminal,
    Ports,
}

impl PanelView {
    pub const ALL: [PanelView; 5] = [
        PanelView::Problems,
        PanelView::Output,
        PanelView::DebugConsole,
        PanelView::Terminal,
        PanelView::Ports,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PanelView::Problems => "Problems",
            PanelView::Output => "Output",
            PanelView::DebugConsole => "Debug Console",
            PanelView::Terminal => "Terminal",
            PanelView::Ports => "Ports",
        }
    }

    /// Short id for element selectors (`panel-tab-terminal`).
    pub fn key(self) -> &'static str {
        match self {
            PanelView::Problems => "problems",
            PanelView::Output => "output",
            PanelView::DebugConsole => "debug-console",
            PanelView::Terminal => "terminal",
            PanelView::Ports => "ports",
        }
    }

    /// The view's open command (`openCommandActionDescriptor`) and its title (`Toggle {0}`
    /// for panel views). Ports has none here (VS Code's comes with remote support).
    fn command(self) -> Option<(&'static str, &'static str)> {
        match self {
            PanelView::Problems => Some(("workbench.actions.view.problems", "Toggle Problems")),
            PanelView::Output => Some(("workbench.action.output.toggleOutput", "Toggle Output")),
            PanelView::DebugConsole => {
                Some(("workbench.debug.action.toggleRepl", "Toggle Debug Console"))
            }
            PanelView::Terminal => Some((
                "workbench.action.terminal.toggleTerminal",
                "Toggle Terminal",
            )),
            PanelView::Ports => None,
        }
    }

    /// What the empty view says.
    fn message(self) -> Option<&'static str> {
        match self {
            PanelView::Problems => Some("No problems have been detected in the workspace."),
            PanelView::Ports => {
                Some("No forwarded ports. Forward a port to access your running services locally.")
            }
            _ => None,
        }
    }
}

/// The `${viewId}.active` keys: the panel views exist (their commands' preconditions).
pub const PANEL_VIEW_KEYS: [&str; 4] = [
    "workbench.panel.markers.view.active",
    "workbench.panel.output.active",
    "workbench.panel.repl.view.active",
    "terminal.active",
];

impl Workbench {
    /// A view's open command: show the panel on that view, or hide the panel when it
    /// already shows it.
    pub fn toggle_panel_view(&mut self, view: PanelView, cx: &mut Context<Self>) {
        if self.panel_visible && self.panel_view == view {
            self.panel_visible = false;
        } else {
            self.panel_visible = true;
            self.panel_view = view;
        }
        cx.notify();
    }

    /// `workbench.action.toggleMaximizedPanel`: the panel takes the editor area, or gives
    /// it back. Maximizing a hidden panel shows it.
    pub fn toggle_maximized_panel(&mut self, cx: &mut Context<Self>) {
        if !self.panel_visible {
            self.panel_visible = true;
            self.panel_maximized = true;
        } else {
            self.panel_maximized = !self.panel_maximized;
        }
        cx.notify();
    }

    pub(crate) fn write_panel_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        for key in PANEL_VIEW_KEYS {
            ctx.set_bool(key, true);
        }
    }

    pub(crate) fn render_panel_card(&self, c: &ShellColors, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let active_fg = color(t, "panelTitle.activeForeground");
        let inactive_fg = color(t, "panelTitle.inactiveForeground");
        let border = color(t, "panelTitle.activeBorder");
        let tabs = PanelView::ALL.map(|view| {
            let active = view == self.panel_view;
            let key = view.key();
            let group = SharedString::from(format!("panel-tab-group-{key}"));
            div()
                .id(key)
                .group(group.clone())
                .relative()
                .flex_none()
                .h_full()
                .px(px(l::PANEL_TAB_PADDING_X))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    panel_tab_label(view.title(), if active { active_fg } else { inactive_fg })
                        .debug_selector(move || format!("panel-tab-{key}"))
                        .group_hover(group, |s| s.text_color(active_fg)),
                )
                .when(active, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "panel-active-indicator".into())
                            .absolute()
                            .left(px(l::PANEL_TAB_PADDING_X))
                            .right(px(l::PANEL_TAB_PADDING_X))
                            .bottom(px(l::PANEL_TAB_INDICATOR_BOTTOM))
                            .h(px(1.))
                            .bg(border),
                    )
                })
                .on_click(cx.listener(move |wb, _, _, cx| {
                    wb.panel_view = view;
                    cx.notify();
                }))
        });
        let action = |id: &'static str, i: Icon, command: Option<&'static str>| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(l::TOOLBAR_BUTTON))
                .ml(px(l::PANEL_ACTION_GAP))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(i, px(16.), color(t, "icon.foreground")))
                .when_some(command, |d, command| {
                    d.on_click(
                        cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)),
                    )
                })
        };
        let title = div()
            .debug_selector(|| "panel-title".into())
            .flex_none()
            .h(px(l::PANE_TITLE_HEIGHT))
            .px(px(l::PANEL_TITLE_PADDING_X))
            .flex()
            .items_center()
            .child(div().h_full().flex().children(tabs))
            .child(div().flex_1())
            .child(action("panel-more", Icon::Ellipsis, None))
            .child(action(
                "panel-maximize",
                if self.panel_maximized {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                },
                Some("workbench.action.toggleMaximizedPanel"),
            ))
            .child(action(
                "panel-close",
                Icon::Close,
                Some("workbench.action.closePanel"),
            ));
        let body = div()
            .debug_selector(|| "panel-body".into())
            .flex_1()
            .min_h_0()
            .children(self.panel_view.message().map(|m| {
                div()
                    .pl(px(l::PANEL_MESSAGE_PADDING))
                    .line_height(px(l::LIST_ROW_HEIGHT))
                    .text_color(color(t, "foreground"))
                    .child(m)
            }));
        div()
            .debug_selector(|| "panel-card".into())
            .when(self.panel_maximized, |d| d.flex_1().min_h_0())
            .when(!self.panel_maximized, |d| {
                d.flex_none().h(px(l::PANEL_HEIGHT))
            })
            .w_full()
            .flex()
            .flex_col()
            .bg(color(t, "panel.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS))
            .child(title)
            .child(body)
            .into_any_element()
    }
}

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId(id),
            title,
            category: Some("View"),
        },
        Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
    )
    .expect("unique");
}

pub fn register_panel_commands(reg: &mut Registry<AppHandler>) {
    register(
        reg,
        "workbench.action.closePanel",
        "Hide Panel",
        |wb, _, cx| {
            wb.panel_visible = false;
            cx.notify();
        },
    );
    register(
        reg,
        "workbench.action.toggleMaximizedPanel",
        "Toggle Maximized Panel",
        |wb, _, cx| wb.toggle_maximized_panel(cx),
    );
    for view in PanelView::ALL {
        if let Some((id, title)) = view.command() {
            register(reg, id, title, move |wb, _, cx| {
                wb.toggle_panel_view(view, cx)
            });
        }
    }
}
