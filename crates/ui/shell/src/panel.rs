//! The bottom panel: VS Code's tabs (Problems, Output, Debug Console, Terminal, Ports),
//! the active one underlined, and the Maximize/Restore and Hide Panel actions. Each view's
//! open command (`Toggle Terminal`, Ctrl+`) shows and focuses it, or hides the panel when
//! it shows that view and has the focus. The Terminal view shows the terminals
//! (`terminal_panel`); output channels and the debug REPL are not implemented yet.
use crate::{
    globals::{AppHandler, ThemeExt},
    layout::{self as l, ShellColors},
    parts::panel_tab_label,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{
    AnyElement, Context, Div, Focusable, MouseButton, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_widgets::context_menu::Rect;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Window bounds of the panel's tabs, as last drawn.
pub type TabBounds = Rc<RefCell<HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelView {
    Problems,
    Output,
    DebugConsole,
    #[default]
    Terminal,
    Ports,
    /// A container of an extension: its id and title.
    Extension(&'static str, &'static str),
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
            PanelView::Extension(_, title) => title,
        }
    }

    /// The view container's id, which names its entry in the tab bar's menu.
    fn container_id(self) -> &'static str {
        match self {
            PanelView::Problems => "workbench.panel.markers",
            PanelView::Output => "workbench.panel.output",
            PanelView::DebugConsole => "workbench.panel.repl",
            PanelView::Terminal => "terminal",
            PanelView::Ports => "~remote.forwardedPorts",
            PanelView::Extension(id, _) => id,
        }
    }

    /// The menu key that holds while the view's tab is pinned.
    fn pinned_key(self) -> &'static str {
        match self {
            PanelView::Problems => "panelPinned.problems",
            PanelView::Output => "panelPinned.output",
            PanelView::DebugConsole => "panelPinned.debugConsole",
            PanelView::Terminal => "panelPinned.terminal",
            PanelView::Ports => "panelPinned.ports",
            PanelView::Extension(id, _) => id,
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
            PanelView::Extension(id, _) => id,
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
            PanelView::Ports | PanelView::Extension(..) => None,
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

/// A panel tab's count (`.badge .badge-content`: 16px tall, 10px text, padded 3px 5px).
fn panel_badge(key: &'static str, n: usize, cx: &Context<Workbench>) -> impl IntoElement {
    let t = cx.theme();
    div().flex_none().ml(px(2.)).flex().items_center().child(
        div()
            .debug_selector(move || format!("panel-badge-{key}"))
            .min_w(px(16.))
            .h(px(16.))
            .px(px(5.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .bg(color(t, "badge.background"))
            .text_color(color(t, "badge.foreground"))
            .child(n.to_string()),
    )
}

impl Workbench {
    /// The count a panel tab shows: the Problems view's number of problems.
    fn panel_badge(&self, view: PanelView) -> Option<usize> {
        let total = self.problem_counts().total();
        (view == PanelView::Problems && total > 0).then_some(total)
    }

    /// The panel shows the Problems view's tree (there are problems to list).
    fn shows_problems(&self) -> bool {
        self.panel_view == PanelView::Problems
            && (self.problem_counts().total() > 0 || self.problems.filter.active_file)
    }

    /// A view's open command (VS Code's panel view-container toggle): show and focus the
    /// panel on that view, unless it already shows it and has the focus, which hides it.
    pub fn toggle_panel_view(
        &mut self,
        view: PanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.panel_visible && self.panel_view == view;
        if shown && self.panel_focus.contains_focused(window, cx) {
            self.hide_panel(window, cx);
        } else {
            self.panel_view = view;
            self.show_panel(window, cx);
        }
    }

    /// Whether the view's tab is pinned to the panel.
    pub fn panel_pinned(&self, view: PanelView) -> bool {
        !self.panel_unpinned.contains(&view)
    }

    /// The tabs shown: the pinned views, and the active one even when it is not pinned.
    pub fn panel_tabs(&self) -> Vec<PanelView> {
        self.panel_views()
            .filter(|v| self.panel_pinned(*v) || *v == self.panel_view)
            .collect()
    }

    /// The app's views and then those of extensions.
    fn panel_views(&self) -> impl Iterator<Item = PanelView> + '_ {
        PanelView::ALL
            .into_iter()
            .chain(self.panel_extras.iter().copied())
    }

    fn pinned_panel_views(&self) -> usize {
        self.panel_views().filter(|v| self.panel_pinned(*v)).count()
    }

    /// The tab bar's check for `view`: pinning shows the view, unpinning is refused for the
    /// last pinned one. An unpinned view that is active keeps its tab until another is chosen.
    pub fn toggle_panel_view_pinned(
        &mut self,
        view: PanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_pinned(view) {
            if self.pinned_panel_views() > 1 {
                self.panel_unpinned.push(view);
            }
        } else {
            self.panel_unpinned.retain(|v| *v != view);
            self.panel_view = view;
        }
        self.panel_changed(window, cx);
        cx.notify();
    }

    /// The tab bar's menu (`CompositeBar.showContextMenu`): on a tab, under it, starting with
    /// that view's Hide; elsewhere in the title bar, at the pointer.
    pub(crate) fn show_panel_context_menu(
        &mut self,
        tab: Option<PanelView>,
        pointer: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::context_menus::{MenuRequest, PANEL_TITLE_CONTEXT, Restore, pointer_anchor};
        let mut keys = ContextKeys::new();
        for view in PanelView::ALL {
            keys.set_bool(view.pinned_key(), self.panel_pinned(view));
        }
        keys.set_bool("panelPinnedMany", self.pinned_panel_views() > 1);
        keys.set_bool("panelTabMenu", tab.is_some());
        keys.set_bool("panelTabPinned", tab.is_some_and(|v| self.panel_pinned(v)));
        let anchor = tab
            .and_then(|v| self.panel_tab_bounds.borrow().get(v.key()).copied())
            .map(|b| Rect::new(b.center().x.as_f32(), b.bottom().as_f32(), 2., 2.))
            .unwrap_or_else(|| pointer_anchor(pointer));
        self.show_context_menu(
            MenuRequest {
                menu: PANEL_TITLE_CONTEXT,
                keys,
                args: nv_command::Args(serde_json::json!({ "view": tab.map(PanelView::key) })),
                anchor,
                restore: Restore::Previous,
                label_arg: tab.map(|v| v.title().to_string()),
                target: crate::context_menus::MenuTarget::Panel,
            },
            window,
            cx,
        );
    }

    /// `workbench.action.togglePanel`.
    pub fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_visible {
            self.hide_panel(window, cx);
        } else {
            self.show_panel(window, cx);
        }
    }

    /// VS Code `setPanelHidden(false)`: the panel opens its view focused.
    pub fn show_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_visible = true;
        if self.panel_view == PanelView::Terminal {
            // The Terminal view takes the focus itself, creating a terminal when there is none.
            self.panel_changed(window, cx);
        } else {
            window.focus(&self.panel_focus, cx);
        }
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// VS Code `setPanelHidden(true)` (Hide Panel): the active editor gets the focus.
    pub fn hide_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_visible = false;
        self.focus_active_editor(window, cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// VS Code `setPartHidden(true, SIDEBAR_PART)`: the side bar goes and `focusPanelOrEditor`
    /// puts the focus in the editor, or leaves it in the panel when that has it. (Not while
    /// a quick pick is up: it owns the keyboard.) The hidden view no longer sees keys.
    pub fn hide_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = false;
        self.focus_panel_or_editor(window, cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// VS Code `focusPanelOrEditor()`, run after a part is hidden (`this.hasFocus(panel)`
    /// keeps the focus there, else the editor gets it). Not while a quick pick or context
    /// menu is up: it owns the keyboard.
    fn focus_panel_or_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !(self.panel_visible && self.panel_focused)
            && self.quick.is_none()
            && self.context_menu.is_none()
        {
            self.focus_main_part(window, cx);
        }
    }

    /// VS Code `setAuxiliaryBarHidden`: hiding the secondary side bar runs
    /// `focusPanelOrEditor()` (its chat input is no longer drawn, so nothing may keep the
    /// keyboard or the chat's context keys); showing it from the toggle focuses its chat
    /// input (`openViewContainer(2, id, focus)`).
    pub fn set_aux_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !visible {
            self.leave_aux_maximized(cx);
        }
        self.aux_visible = visible;
        if visible {
            let input = self.agent_panel.read(cx).input().focus_handle(cx);
            window.focus(&input, cx);
        } else {
            self.focus_panel_or_editor(window, cx);
        }
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// What the shown view says while it is empty.
    pub fn panel_message(&self) -> Option<&'static str> {
        self.panel_visible
            .then(|| self.panel_view.message())
            .flatten()
    }

    /// `workbench.action.toggleMaximizedPanel`: the panel takes the editor area, or gives
    /// it back. Maximizing a hidden panel shows it.
    pub fn toggle_maximized_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_visible {
            self.panel_visible = true;
            self.panel_maximized = true;
            // Shown like any other way: the Terminal view gets a focused terminal.
            self.panel_changed(window, cx);
        } else {
            self.panel_maximized = !self.panel_maximized;
        }
        self.note_session_dirty(cx);
        cx.notify();
    }

    pub(crate) fn write_panel_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        for key in PANEL_VIEW_KEYS {
            ctx.set_bool(key, true);
        }
        ctx.set_bool("panelFocus", self.panel_visible && self.panel_focused);
    }

    pub(crate) fn render_panel_card(
        &self,
        c: &ShellColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let active_fg = color(t, "panelTitle.activeForeground");
        let inactive_fg = color(t, "panelTitle.inactiveForeground");
        let border = color(t, "panelTitle.activeBorder");
        let tabs = self.panel_tabs().into_iter().map(|view| {
            let active = view == self.panel_view;
            let key = view.key();
            let group = SharedString::from(format!("panel-tab-group-{key}"));
            let bounds = self.panel_tab_bounds.clone();
            div()
                .id(key)
                .debug_selector(move || format!("panel-tab-item-{key}"))
                .group(group.clone())
                .relative()
                .flex_none()
                .h_full()
                .px(px(l::PANEL_TAB_PADDING_X))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    gpui::canvas(
                        move |b, _, _| {
                            bounds.borrow_mut().insert(key, b);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    panel_tab_label(view.title(), if active { active_fg } else { inactive_fg })
                        .debug_selector(move || format!("panel-tab-{key}"))
                        .group_hover(group, |s| s.text_color(active_fg)),
                )
                .when_some(self.panel_badge(view), |d, n| {
                    d.child(panel_badge(key, n, cx))
                })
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
                .on_click(cx.listener(move |wb, _, window, cx| {
                    wb.panel_view = view;
                    wb.panel_changed(window, cx);
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |wb, ev: &gpui::MouseDownEvent, window, cx| {
                        wb.show_panel_context_menu(Some(view), ev.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
        });
        let title = div()
            .debug_selector(|| "panel-title".into())
            .flex_none()
            .h(px(l::PANE_TITLE_HEIGHT))
            .px(px(l::PANEL_TITLE_PADDING_X))
            .flex()
            .items_center()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, ev: &gpui::MouseDownEvent, window, cx| {
                    wb.show_panel_context_menu(None, ev.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(div().h_full().flex().children(tabs))
            .child(div().flex_1())
            .when(self.panel_view == PanelView::Terminal, |d| {
                d.children(self.render_terminal_actions(cx))
            })
            .when(self.panel_view == PanelView::Output, |d| {
                d.children(self.render_output_actions(cx))
            })
            .when(self.panel_view == PanelView::Problems, |d| {
                d.children(self.render_problems_actions(cx))
            })
            .children(self.panel_view_actions(cx))
            .when(!self.panel_overflow_is_empty(cx), |d| {
                d.child(
                    panel_action("panel-more", Icon::Ellipsis, None, cx)
                        .relative()
                        .child(self.track_bounds("panel-more", 0))
                        .tooltip(|_, cx| {
                            cx.new(|_| {
                                crate::code_actions::ReasonTip(
                                    crate::overflow_menus::MORE_ACTIONS.into(),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(|wb, ev: &gpui::ClickEvent, window, cx| {
                            let anchor = wb.button_anchor("panel-more", 0, ev.position());
                            wb.show_panel_overflow(anchor, window, cx)
                        })),
                )
            })
            .child(panel_action(
                "panel-maximize",
                if self.panel_maximized {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                },
                Some("workbench.action.toggleMaximizedPanel"),
                cx,
            ))
            .child(panel_action(
                "panel-close",
                Icon::Close,
                Some("workbench.action.closePanel"),
                cx,
            ));
        let extension = match self.panel_view {
            PanelView::Extension(id, _) => Some(self.render_panel_views(id, window, cx)),
            _ => None,
        };
        let body = div()
            .debug_selector(|| "panel-body".into())
            .flex_1()
            .min_h_0()
            .when(self.panel_view == PanelView::Terminal, |d| {
                d.child(self.render_terminal_body(cx))
            })
            .when(self.shows_problems(), |d| {
                d.flex().child(self.render_problems(cx))
            })
            .when(self.panel_view == PanelView::Output, |d| {
                d.child(self.render_output(cx))
            })
            .when_some(extension, |d, views| d.flex().flex_col().child(views))
            .children(
                self.panel_view
                    .message()
                    .filter(|_| !self.shows_problems())
                    .map(|m| {
                        div()
                            .debug_selector(|| "panel-message".into())
                            .pl(px(l::PANEL_MESSAGE_PADDING))
                            .line_height(px(l::LIST_ROW_HEIGHT))
                            .text_color(color(t, "foreground"))
                            .child(m)
                    }),
            );
        let focus = self.panel_focus.clone();
        div()
            .debug_selector(|| "panel-card".into())
            .track_focus(&self.panel_focus)
            // A press anywhere in the panel focuses it, as in VS Code.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| window.focus(&focus, cx)),
            )
            // Beside the editor the panel has its width and the middle section's height;
            // above or below it, its height and the section's width. Maximized, it fills
            // both.
            .when(self.panel_maximized, |d| d.flex_1().min_h_0().min_w_0())
            .when(!self.panel_maximized, |d| {
                if self.panel_position.is_vertical() {
                    d.flex_none().w(px(self.eff_sizes.panel_width))
                } else {
                    d.flex_none().h(px(self.eff_sizes.panel))
                }
            })
            .when(self.panel_position.is_vertical(), |d| d.h_full())
            .when(!self.panel_position.is_vertical(), |d| d.w_full())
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

/// A panel title action: a codicon button that runs `command`.
pub(crate) fn panel_action(
    id: &'static str,
    i: Icon,
    command: Option<&'static str>,
    cx: &Context<Workbench>,
) -> Stateful<Div> {
    let t = cx.theme();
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
            d.on_click(cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)))
        })
}

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    crate::commands::register_on_workbench(reg, id, title, Some("View"), f);
}

pub fn register_panel_commands(reg: &mut Registry<AppHandler>) {
    register(
        reg,
        "workbench.action.closePanel",
        "Hide Panel",
        |wb, window, cx| wb.hide_panel(window, cx),
    );
    register(
        reg,
        "workbench.action.toggleMaximizedPanel",
        "Toggle Maximized Panel",
        |wb, window, cx| wb.toggle_maximized_panel(window, cx),
    );
    // The tab bar's checks run under their container's id; `show.toggleCompositePinned` is
    // the tab's own Hide, which names the view in its context (`{"view": ...}`).
    for view in PanelView::ALL {
        register(
            reg,
            view.container_id(),
            view.title(),
            move |wb, window, cx| wb.toggle_panel_view_pinned(view, window, cx),
        );
    }
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("show.toggleCompositePinned"),
            title: "Toggle View Pinned",
            category: Some("View"),
        },
        Rc::new(|args: &nv_command::Args, _window, cx| {
            if let Some(view) = args.get::<String>("view") {
                Workbench::update_active(cx, move |wb, window, cx| {
                    let view = wb.panel_views().find(|v| v.key() == view);
                    if let Some(view) = view {
                        wb.toggle_panel_view_pinned(view, window, cx)
                    }
                });
            }
        }),
    )
    .expect("unique");
    for view in PanelView::ALL {
        if let Some((id, title)) = view.command() {
            register(reg, id, title, move |wb, window, cx| {
                wb.toggle_panel_view(view, window, cx)
            });
        }
    }
}
