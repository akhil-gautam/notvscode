//! The workbench's parts drawn as VS Code 1.139's floating cards: title bar, activity bar and
//! side bar card, editor card (tabs, breadcrumbs, editor), panel card, secondary side bar card
//! and status bar. Geometry and window-activation colours come from [`crate::layout`].
use crate::{
    globals::{KeymapGlobal, ThemeExt, dispatch_command},
    layout::{self as l, ShellColors},
    theme_ext::{color, hsla_of},
    workbench::{ActiveWorkbench, Workbench},
};
use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, MouseButton, Render, SharedString, Stateful,
    Window, div, prelude::*, px,
};
use nv_icons::{Icon, icon};

/// The activity bar's view containers, top to bottom, as in VS Code (Agents stands in for
/// Extensions), then the pinned Accounts and Manage items at the bottom.
pub const ACTIVITY_ITEMS: [(Icon, &str); 5] = [
    (Icon::Files, "Explorer"),
    (Icon::Search, "Search"),
    (Icon::SourceControl, "Source Control"),
    (Icon::RunAndDebug, "Run and Debug"),
    (Icon::Agent, "Agents"),
];
pub const ACTIVITY_BOTTOM_ITEMS: [(Icon, &str); 2] =
    [(Icon::Account, "Accounts"), (Icon::SettingsGear, "Manage")];

/// VS Code's command center label with no folder open (`workspaceName || "Search"`).
pub const COMMAND_CENTER_LABEL: &str = "Search";

fn tab_group(ix: usize) -> SharedString {
    format!("tab-{ix}").into()
}

/// A 22pt toolbar button with a 16pt codicon. It swallows mouse-down so clicking it does not
/// start a window drag from the title bar.
fn toolbar_button(id: &'static str, i: Icon, fg: Hsla, hover: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .size(px(l::TOOLBAR_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(l::tokens::RADIUS_SMALL))
        .hover(move |s| s.bg(hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(i, px(l::TOOLBAR_ICON), fg))
}

impl Workbench {
    /// Run a command from a click in this window (clicks re-point the active workbench the
    /// way keystrokes do).
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        dispatch_command(id, &nv_command::Args::none(), window, cx);
    }

    fn render_title_bar(
        &self,
        c: &ShellColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let fg = hsla_of(c.title_foreground);
        let hover = color(t, "toolbar.hoverBackground");
        let cc_width = l::command_center_width(f32::from(window.viewport_size().width));
        let command = |id, cmd: &'static str, i| {
            toolbar_button(id, i, fg, hover)
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(cmd, window, cx)))
        };
        let nav = div()
            .flex()
            .gap(px(l::TOOLBAR_GAP))
            .pr(px(l::NAV_GAP))
            .child(toolbar_button("title-back", Icon::ArrowLeft, fg, hover))
            .child(toolbar_button("title-forward", Icon::ArrowRight, fg, hover));
        let command_center = div()
            .id("command-center")
            .debug_selector(|| "command-center".into())
            .flex_none()
            .mx(px(l::COMMAND_CENTER_MARGIN))
            .w(px(cc_width))
            .h(px(l::COMMAND_CENTER_HEIGHT))
            .px(px(l::COMMAND_CENTER_PADDING))
            .flex()
            .items_center()
            .rounded(px(l::COMMAND_CENTER_RADIUS))
            .border_1()
            .border_color(hsla_of(c.command_center_border))
            .bg(hsla_of(c.command_center_background))
            .text_color(hsla_of(c.command_center_foreground))
            .text_size(px(12.))
            .child(COMMAND_CENTER_LABEL)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|wb, _, window, cx| {
                wb.run_command("workbench.action.showCommands", window, cx)
            }));
        let (sidebar_icon, panel_icon, aux_icon) = (
            if self.sidebar_visible {
                Icon::LayoutSidebarLeft
            } else {
                Icon::LayoutSidebarLeftOff
            },
            if self.panel_visible {
                Icon::LayoutPanel
            } else {
                Icon::LayoutPanelOff
            },
            if self.aux_visible {
                Icon::LayoutSidebarRight
            } else {
                Icon::LayoutSidebarRightOff
            },
        );
        let layout_actions = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(l::TITLE_BAR_RIGHT_PADDING))
            .flex()
            .items_center()
            .gap(px(l::TOOLBAR_GAP))
            .child(toolbar_button("title-layout", Icon::Layout, fg, hover))
            .child(command(
                "title-toggle-sidebar",
                "workbench.action.toggleSidebarVisibility",
                sidebar_icon,
            ))
            .child(command(
                "title-toggle-panel",
                "workbench.action.togglePanel",
                panel_icon,
            ))
            .child(command(
                "title-toggle-aux",
                "workbench.action.toggleAuxiliaryBar",
                aux_icon,
            ));
        div()
            .id("title-bar")
            .debug_selector(|| "title-bar".into())
            .relative()
            .flex_none()
            .h(px(l::TITLE_BAR_HEIGHT))
            .w_full()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(
                div()
                    .size_full()
                    .opacity(c.title_opacity)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(nav)
                    .child(command_center)
                    .child(layout_actions),
            )
    }

    fn render_left_card(&self, c: &ShellColors, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let radius = px(l::CARD_RADIUS);
        let explorer_active = self.sidebar_visible;
        let item = move |i: Icon, active: bool| {
            let fg = if active {
                color(t, "modernActivityBarItem.activeForeground")
            } else {
                color(t, "activityBar.inactiveForeground")
            };
            div()
                .debug_selector(move || format!("activity-{}", i.name()))
                .h(px(l::ACTIVITY_ITEM_HEIGHT))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .when(active, |d| {
                            d.debug_selector(|| "activity-indicator".into())
                                .bg(color(t, "modernActivityBarItem.activeBackground"))
                        })
                        .size(px(l::ACTIVITY_INDICATOR))
                        .rounded(px(l::ACTIVITY_INDICATOR_RADIUS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(i, px(l::ACTIVITY_ICON), fg)),
                )
        };
        let activity_bar = div()
            .debug_selector(|| "activity-bar".into())
            .flex_none()
            .w(px(l::ACTIVITY_BAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(hsla_of(c.activity_bar_background))
            .border_1()
            .border_color(hsla_of(c.activity_bar_border))
            .rounded_l(radius)
            .when(!self.sidebar_visible, |d| d.rounded_r(radius))
            .child(
                div().flex().flex_col().children(
                    ACTIVITY_ITEMS
                        .iter()
                        .map(|(i, _)| item(*i, *i == Icon::Files && explorer_active)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(ACTIVITY_BOTTOM_ITEMS.iter().map(|(i, _)| item(*i, false))),
            );
        let rows: Vec<_> = self
            .documents
            .iter()
            .enumerate()
            .map(|(ix, doc)| {
                let selected = self.active == Some(ix);
                div()
                    .id(("explorer-row", ix))
                    .debug_selector(move || format!("explorer-row-{ix}"))
                    .h(px(l::LIST_ROW_HEIGHT))
                    .mx(px(l::LIST_ROW_INSET))
                    .px(px(l::LIST_ROW_PADDING))
                    .flex()
                    .items_center()
                    .rounded(px(l::LIST_ROW_RADIUS))
                    .text_color(color(t, "sideBar.foreground"))
                    .when(selected, |d| {
                        d.bg(hsla_of(c.list_selection_background))
                            .text_color(hsla_of(c.list_selection_foreground))
                    })
                    .child(doc.file_name())
                    .on_click(cx.listener(move |wb, _, window, cx| wb.activate(ix, window, cx)))
            })
            .collect();
        let sidebar = div()
            .debug_selector(|| "sidebar".into())
            .flex_none()
            .w(px(l::SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(color(t, "surface.background"))
            .border_t_1()
            .border_r_1()
            .border_b_1()
            .border_color(hsla_of(c.card_border))
            .rounded_r(radius)
            .text_size(px(13.))
            .child(
                div()
                    .h(px(l::PANE_TITLE_HEIGHT))
                    .pl(px(l::PANE_TITLE_PADDING))
                    .pr(px(l::LIST_ROW_INSET))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(l::PANE_TITLE_FONT))
                    .font_weight(FontWeight::BOLD)
                    .text_color(color(t, "sideBarTitle.foreground"))
                    .child("Explorer")
                    .child(toolbar_button(
                        "explorer-more",
                        Icon::Ellipsis,
                        color(t, "icon.foreground"),
                        color(t, "toolbar.hoverBackground"),
                    )),
            )
            .children(rows);
        div()
            .debug_selector(|| "left-card".into())
            .flex_none()
            .h_full()
            .flex()
            .flex_row()
            .child(activity_bar)
            .when(self.sidebar_visible, |d| d.child(sidebar))
    }

    /// The tab's close button, VS Code style: an × on the active tab and on hover, a ● on a
    /// dirty tab that is not hovered. Clicking it closes that tab (asking first when dirty).
    fn render_tab_close(
        &self,
        ix: usize,
        active: bool,
        dirty: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let fg = color(
            t,
            if active {
                "tab.activeForeground"
            } else {
                "tab.inactiveForeground"
            },
        );
        let glyph = if dirty {
            Icon::CircleFilled
        } else {
            Icon::Close
        };
        let shown = active || dirty;
        let hover_bg = color(t, "toolbar.hoverBackground");
        div()
            .w(px(l::TAB_CLOSE_SLOT))
            .flex()
            .justify_center()
            .child(
                div()
                    .id(("tab-close", ix))
                    .debug_selector(move || format!("tab-close-{ix}"))
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .hover(move |s| s.bg(hover_bg))
                    .child(icon(
                        glyph,
                        px(l::TOOLBAR_ICON),
                        if shown { fg } else { fg.opacity(0.) },
                    ))
                    .group_hover(tab_group(ix), move |s| s.text_color(fg))
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        cx.stop_propagation();
                        wb.close(ix, window, cx);
                    })),
            )
    }

    /// One tab per document: VS Code tab colours and top border, a close button (● when
    /// dirty), click to activate; then the editor actions.
    fn render_tabs(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let focused = window.is_window_active()
            && self.active_view().is_some_and(|v| v.read(cx).is_focused());
        let descriptions = self.tab_descriptions();
        let tabs: Vec<_> = self
            .documents
            .iter()
            .zip(descriptions)
            .enumerate()
            .map(|(ix, (doc, description))| {
                let active = self.active == Some(ix);
                let (bg, fg) = if active {
                    ("tab.activeBackground", "tab.activeForeground")
                } else {
                    ("tab.inactiveBackground", "tab.inactiveForeground")
                };
                let top = if focused {
                    "tab.activeBorderTop"
                } else {
                    "tab.unfocusedActiveBorderTop"
                };
                div()
                    .id(("tab", ix))
                    .group(tab_group(ix))
                    .relative()
                    .h_full()
                    .pl(px(l::TAB_PADDING_LEFT))
                    .flex()
                    .items_center()
                    .bg(color(t, bg))
                    .text_color(color(t, fg))
                    .border_r_1()
                    .border_color(color(t, "tab.border"))
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(l::tokens::STROKE))
                                .bg(color(t, top)),
                        )
                    })
                    .child(doc.file_name())
                    .when(!description.is_empty(), |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("tab-description-{ix}"))
                                .ml(px(l::TAB_DESCRIPTION_GAP))
                                .text_size(px(l::TAB_DESCRIPTION_FONT))
                                .opacity(l::TAB_DESCRIPTION_OPACITY)
                                .child(description),
                        )
                    })
                    .child(self.render_tab_close(ix, active, doc.is_dirty(cx), cx))
                    .on_click(cx.listener(move |wb, _, window, cx| wb.activate(ix, window, cx)))
            })
            .collect();
        let (fg, hover) = (
            color(t, "icon.foreground"),
            color(t, "toolbar.hoverBackground"),
        );
        div()
            .id("tab-strip")
            .debug_selector(|| "tab-strip".into())
            .flex_none()
            .h(px(l::TAB_HEIGHT))
            .w_full()
            .flex()
            .flex_row()
            .justify_between()
            .bg(color(t, "editorGroupHeader.tabsBackground"))
            .rounded_t(px(l::CARD_RADIUS - l::tokens::STROKE))
            .text_size(px(l::TAB_FONT))
            .child(div().h_full().flex().children(tabs))
            .child(
                div()
                    .h_full()
                    .pr(px(l::TOOLBAR_GAP))
                    .flex()
                    .items_center()
                    .gap(px(l::TOOLBAR_GAP))
                    .child(toolbar_button(
                        "editor-split",
                        Icon::SplitHorizontal,
                        fg,
                        hover,
                    ))
                    .child(toolbar_button("editor-more", Icon::Ellipsis, fg, hover)),
            )
    }

    fn render_editor_card(
        &self,
        c: &ShellColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let card = div()
            .debug_selector(|| "editor-card".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(color(t, "editor.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS));
        match (self.active_view(), self.active_document()) {
            (Some(view), Some(doc)) => card
                .child(self.render_tabs(window, cx))
                .child(
                    div()
                        .debug_selector(|| "breadcrumbs".into())
                        .flex_none()
                        .h(px(l::BREADCRUMBS_HEIGHT))
                        .px(px(l::BREADCRUMBS_PADDING))
                        .flex()
                        .items_center()
                        .text_size(px(13.))
                        .bg(color(t, "breadcrumb.background"))
                        .text_color(color(t, "breadcrumb.foreground"))
                        .child(doc.file_name()),
                )
                .child(
                    div()
                        .debug_selector(|| "editor-text".into())
                        .flex_1()
                        .min_h_0()
                        .child(view),
                ),
            // `.editor-group-watermark .shortcuts dl{color:var(--vscode-descriptionForeground)}`.
            _ => card
                .items_center()
                .justify_center()
                .text_color(color(t, "descriptionForeground"))
                .child("Show All Commands ⇧⌘P"),
        }
    }

    fn render_panel_card(&self, c: &ShellColors, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        div()
            .debug_selector(|| "panel-card".into())
            .flex_none()
            .h(px(l::PANEL_HEIGHT))
            .w_full()
            .bg(color(t, "panel.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS))
            .px(px(l::PANE_TITLE_PADDING))
            .h(px(l::PANEL_HEIGHT))
            .text_color(color(t, "panelTitle.activeForeground"))
            .text_size(px(l::PANE_TITLE_FONT))
            .child(
                div()
                    .h(px(l::PANE_TITLE_HEIGHT))
                    .flex()
                    .items_center()
                    .child("Terminal"),
            )
    }

    fn render_aux_card(&self, c: &ShellColors, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (fg, hover) = (
            color(t, "icon.foreground"),
            color(t, "toolbar.hoverBackground"),
        );
        div()
            .debug_selector(|| "aux-card".into())
            .flex_none()
            .w(px(l::AUX_BAR_WIDTH))
            .h_full()
            .bg(color(t, "sideBar.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS))
            .child(
                div()
                    .h(px(l::PANE_TITLE_HEIGHT))
                    .pr(px(l::LIST_ROW_INSET))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(l::TOOLBAR_GAP))
                    .child(toolbar_button("aux-maximize", Icon::ScreenFull, fg, hover))
                    .child(
                        toolbar_button("aux-close", Icon::Close, fg, hover).on_click(cx.listener(
                            |wb, _, window, cx| {
                                wb.run_command("workbench.action.toggleAuxiliaryBar", window, cx)
                            },
                        )),
                    ),
            )
    }

    fn render_status_bar(&self, c: &ShellColors, cx: &Context<Self>) -> impl IntoElement + use<> {
        let fg = hsla_of(c.status_foreground);
        let message = crate::keys::pending_chord_status(&cx.global::<KeymapGlobal>().pending)
            .or_else(|| self.message.clone());
        // One status item: the label box (margin, padding) inside the item.
        let item = |selector: String, child: AnyElement| {
            div()
                .debug_selector(move || selector)
                .h_full()
                .mx(px(l::STATUS_ITEM_MARGIN))
                .px(px(l::STATUS_ITEM_PADDING))
                .flex()
                .items_center()
                .gap(px(l::tokens::SPACING_2))
                .child(child)
        };
        let ic = |i: Icon| icon(i, px(l::STATUS_ICON), fg).into_any_element();
        let problems = div()
            .flex()
            .items_center()
            .gap(px(l::tokens::SPACING_2))
            .child(ic(Icon::Error))
            .child("0")
            .child(ic(Icon::Warning))
            .child("0");
        let mut left = vec![ic(Icon::Remote), problems.into_any_element()];
        left.extend(message.map(|m| m.into_any_element()));
        let mut right: Vec<AnyElement> = self
            .status_items(cx)
            .into_iter()
            .map(|s| s.into_any_element())
            .collect();
        right.push(ic(Icon::Bell));
        let right_count = right.len();
        div()
            .debug_selector(|| "status-bar".into())
            .flex_none()
            .h(px(l::STATUS_BAR_HEIGHT))
            .w_full()
            .px(px(l::STATUS_BAR_PADDING_X))
            .pb(px(l::STATUS_BAR_PADDING_BOTTOM))
            .flex()
            .items_center()
            .justify_between()
            .text_color(fg)
            .text_size(px(l::STATUS_FONT))
            .child(
                div()
                    .h_full()
                    .flex()
                    .children(left.into_iter().enumerate().map(|(i, child)| {
                        let label = item(format!("status-left-{i}"), child);
                        if i == 0 {
                            div()
                                .h_full()
                                .pl(px(l::STATUS_FIRST_ITEM_PADDING))
                                .child(label.pl(px(l::STATUS_FIRST_ITEM_PADDING)))
                        } else {
                            div().h_full().child(label)
                        }
                    })),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .children(right.into_iter().enumerate().map(move |(i, child)| {
                        let label = item(format!("status-right-{i}"), child);
                        div()
                            .h_full()
                            .when(i + 1 == right_count, |d| {
                                d.pr(px(l::STATUS_LAST_ITEM_PADDING))
                            })
                            .child(label)
                    })),
            )
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.shell_colors(window, cx);
        let title_bar = self.render_title_bar(&c, window, cx);
        let left = self.render_left_card(&c, cx);
        let editor = self.render_editor_card(&c, window, cx);
        let panel = self.panel_visible.then(|| self.render_panel_card(&c, cx));
        let aux = self.aux_visible.then(|| self.render_aux_card(&c, cx));
        let status = self.render_status_bar(&c, cx);
        let palette = self.palette.clone();
        div()
            .id("workbench")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla_of(c.shell))
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .child(title_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(l::CARD_MARGIN))
                    .flex()
                    .flex_row()
                    .gap(px(l::CARD_MARGIN))
                    .child(left)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap(px(l::CARD_MARGIN))
                            .child(editor)
                            .children(panel),
                    )
                    .children(aux),
            )
            .child(status)
            .children(palette.map(|p| {
                div()
                    .absolute()
                    .top(px(l::TITLE_BAR_HEIGHT))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(p)
            }))
    }
}
