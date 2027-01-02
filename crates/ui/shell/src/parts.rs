//! The workbench's parts drawn as VS Code 1.139's floating cards: title bar, activity bar and
//! side bar card, editor card (tabs, breadcrumbs, editor), panel card, secondary side bar card
//! and status bar. Geometry and window-activation colours come from [`crate::layout`].
use crate::activity_bar::{ACTIVITY_BOTTOM_ITEMS, ACTIVITY_ITEMS, ActivityAction, item_selector};
use crate::layout::{PanelPosition, SideBarPosition};
use crate::part_position::{Cell, Slot, card_order, middle_order};
use crate::part_sizes::Part;
use crate::search_view::SidebarView;
use crate::{documents::DocId, file_icons::file_icon};
use crate::{
    globals::{ThemeExt, dispatch_command},
    layout::{self as l, ShellColors},
    theme_ext::{color, hsla_of},
    workbench::{ActiveWorkbench, Workbench},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, FontWeight, Hsla, MouseButton,
    MouseDownEvent, NavigationDirection, Render, SharedString, Stateful, Window, div, prelude::*,
    px,
};
use nv_icons::{Icon, icon};
use nv_widgets::sash::{SASH_SIZE, SashAxis, SashDrag, sash};

/// A tab label in the panel's composite bar ([`l::PANEL_TAB_FONT`]): body1, regular, 22px
/// lines, not the part title's label1 semibold.
pub fn panel_tab_label(label: impl Into<SharedString>, fg: Hsla) -> Div {
    div()
        .text_size(px(l::PANEL_TAB_FONT))
        .font_weight(l::PANEL_TAB_WEIGHT)
        .line_height(px(l::PANEL_TAB_LINE_HEIGHT))
        .text_color(fg)
        .child(label.into())
}

/// A `uniform_list` item as wide as the list: the list lays its items out as roots, and a flex
/// root shrinks to its content and drops its margins. In this column the row stretches, less
/// its own margins.
pub fn list_item(row: impl IntoElement) -> Div {
    div().w_full().flex().flex_col().child(row)
}

/// VS Code's command center label with no folder open (`workspaceName || "Search"`); with
/// a folder it names the folder.
pub const COMMAND_CENTER_LABEL: &str = "Search";

fn tab_key(doc: DocId) -> SharedString {
    format!("tab-{doc}").into()
}

/// A `fit` tab's greatest width in `available` px of strip (1.151.1 `.tab.sizing-fit`). A tab
/// that wraps may fill a row; one in a scrolling strip leaves room for its two shoulders and
/// borders.
pub fn fit_tab_max_width(available: f32, wrap: bool) -> f32 {
    let shoulders = if wrap { 0. } else { l::TAB_FIT_SHOULDERS };
    l::TAB_FIT_MAX_WIDTH.min((available - shoulders).max(0.))
}

/// The colour of the divider before a tab in a connected tab strip: VS Code 1.151.1's
/// `.modern-ui-connected-editor-tabs` `.tab-divider`, drawn between two adjacent tabs that are
/// both inactive (`.tab:not(.active) + .tab:not(.active)`) outside high-contrast themes, in
/// `tab.divider`. `prev_active` is the preceding tab's active state (`None` on the first tab).
pub fn tab_divider_color(
    theme: &nv_theme::Theme,
    prev_active: Option<bool>,
    active: bool,
) -> Option<Hsla> {
    if active
        || prev_active != Some(false)
        || matches!(
            theme.kind,
            nv_theme::ThemeKind::HighContrastDark | nv_theme::ThemeKind::HighContrastLight
        )
    {
        return None;
    }
    theme.color("tab.divider").map(hsla_of)
}

/// How a tab is drawn, from VS Code 1.139's connected modern tabs
/// (`.modern-ui-tabs.monaco-workbench` and `.modern-ui-connected-editor-tabs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabStyle {
    /// `None`: the tab strip shows through.
    pub background: Option<Hsla>,
    pub foreground: Hsla,
    /// A line along the tab's top edge; `None` in the modern layout
    /// (`--modern-ui-editor-tab-active-border-top: transparent`, and the connected tab's
    /// border is its own surface colour).
    pub border_top: Option<Hsla>,
}

impl TabStyle {
    /// A tab's style. VS Code chooses between `tab.active*` and `tab.unfocusedActive*` by
    /// whether the tab's group is the active editor group (`groupsView.activeGroup ===
    /// groupView`), not by keyboard focus or window activation. The modern layout maps both
    /// to the same values (`--modern-ui-editor-tab-unfocused-active-foreground:
    /// var(--modern-ui-editor-tab-active-foreground)`, and so on), so `group_active` changes
    /// nothing here; it is kept so a second group gets the same rule.
    pub fn resolve(theme: &nv_theme::Theme, active: bool, group_active: bool) -> TabStyle {
        let _ = group_active;
        let first = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| theme.color(k))
                .map(hsla_of)
                .unwrap_or_else(|| color(theme, keys[0]))
        };
        if active {
            TabStyle {
                // `--modern-ui-connected-tab-surface`: the editor background.
                background: Some(color(theme, "editor.background")),
                foreground: first(&["modernEditorTab.activeForeground", "tab.activeForeground"]),
                border_top: None,
            }
        } else {
            TabStyle {
                background: None,
                // Connected tabs: `--modern-ui-editor-tab-inactive-foreground:
                // var(--vscode-tab-inactiveForeground)`.
                foreground: color(theme, "tab.inactiveForeground"),
                border_top: None,
            }
        }
    }
}

/// Opacity of a tab's `(dirty dot, close ×)`: VS Code shows × on the active tab and on any
/// hovered tab, and ● on a dirty tab that is not hovered (`.tab.dirty:not(.close-action-off)
/// :hover > .tab-actions .action-label.codicon-close:before{content: close}`).
pub fn tab_close_glyphs(active: bool, dirty: bool, hovered: bool) -> (f32, f32) {
    match (dirty, hovered) {
        (_, true) => (0., 1.),
        (true, false) => (1., 0.),
        (false, false) => (0., if active { 1. } else { 0. }),
    }
}

/// Paints over a card's children what CSS `border-radius` + `overflow: hidden` would clip:
/// the area outside each rounded corner in the shell colour, then the card's border again.
/// gpui's content masks are rectangles, so square children would otherwise cover the
/// corners (VS Code rounds `.part.editor>.content`).
fn card_corners(outside: Hsla, border: Hsla, selector: &'static str) -> impl IntoElement {
    let corners = gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for mask in corner_masks(bounds, l::CARD_RADIUS) {
                let mut path = gpui::PathBuilder::fill();
                path.move_to(mask[0]);
                path.line_to(mask[1]);
                path.cubic_bezier_to(mask[4], mask[2], mask[3]);
                path.line_to(mask[0]);
                match path.build() {
                    Ok(path) => window.paint_path(path, outside),
                    Err(err) => tracing::warn!(%err, "card corner path"),
                }
            }
            window.paint_quad(
                gpui::outline(bounds, border, gpui::BorderStyle::Solid)
                    .corner_radii(px(l::CARD_RADIUS)),
            );
        },
    )
    .size_full();
    // Absolute children sit inside the parent's border; the overlay covers the border too.
    let out = px(-l::tokens::STROKE);
    div()
        .debug_selector(move || selector.into())
        .absolute()
        .top(out)
        .left(out)
        .right(out)
        .bottom(out)
        .child(corners)
}

/// For each corner of `bounds`: `[corner, arc start, control a, control b, arc end]`, the
/// region between the corner and a quarter circle of `radius` (a cubic Bézier, k = 0.5523).
pub fn corner_masks(
    bounds: gpui::Bounds<gpui::Pixels>,
    radius: f32,
) -> [[gpui::Point<gpui::Pixels>; 5]; 4] {
    const K: f32 = 0.552_284_8;
    let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (x1, y1) = (
        x0 + f32::from(bounds.size.width),
        y0 + f32::from(bounds.size.height),
    );
    let r = radius;
    let p = |x: f32, y: f32| gpui::point(px(x), px(y));
    // (corner, direction along x towards the inside, direction along y towards the inside)
    [
        (x0, y0, 1., 1.),
        (x1, y0, -1., 1.),
        (x1, y1, -1., -1.),
        (x0, y1, 1., -1.),
    ]
    .map(|(cx, cy, dx, dy)| {
        [
            p(cx, cy),
            p(cx + dx * r, cy),
            p(cx + dx * r * (1. - K), cy),
            p(cx, cy + dy * r * (1. - K)),
            p(cx, cy + dy * r),
        ]
    })
}

/// A tab being dragged; it also draws the drag image (the tab's label).
#[derive(Clone)]
pub struct DraggedTab {
    pub doc: DocId,
    /// The group (index) the tab was dragged from: a document can be a tab of several.
    pub group: usize,
    pub label: SharedString,
    pub path: std::path::PathBuf,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let fg = color(t, "tab.activeForeground");
        div()
            .h(px(l::TAB_HEIGHT))
            .px(px(l::TAB_PADDING_LEFT))
            .flex()
            .items_center()
            .bg(color(t, "tab.activeBackground"))
            .text_color(fg)
            .text_size(px(l::TAB_FONT))
            .font_family(".SystemUIFont")
            .child(file_icon(&self.path, l::TAB_FONT, fg, cx))
            .child(self.label.clone())
    }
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

/// A toolbar button whose action cannot run: disabled colour, no hover, no click.
fn disabled_button(id: &'static str, i: Icon, fg: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .size(px(l::TOOLBAR_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(i, px(l::TOOLBAR_ICON), fg))
}

impl Workbench {
    /// Over a file's change in a commit: to the change before it and the one after.
    fn revision_buttons(
        &self,
        gi: usize,
        fg: Hsla,
        hover: Hsla,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let doc = self.groups.groups()[gi].active_doc();
        let steps = doc
            .and_then(|id| self.doc(id))
            .is_some_and(|d| crate::git_steps::revision_of(d).is_some());
        if !steps {
            return Vec::new();
        }
        [
            (
                "git-older",
                Icon::ArrowLeft,
                "Previous Revision",
                "notvscode.git.previousRevision",
            ),
            (
                "git-newer",
                Icon::ArrowRight,
                "Next Revision",
                "notvscode.git.nextRevision",
            ),
        ]
        .into_iter()
        .map(|(id, glyph, title, command)| {
            toolbar_button(id, glyph, fg, hover)
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::code_actions::ReasonTip(title.into()))
                        .into()
                })
                .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                    wb.groups.focus_group(gi);
                    wb.run_command(command, window, cx)
                }))
        })
        .collect()
    }

    /// The editor title's Markdown buttons (`navigation@1` and `@2`): the preview, here or
    /// beside, over a source; the source over a preview.
    fn markdown_buttons(
        &self,
        gi: usize,
        fg: Hsla,
        hover: Hsla,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        use crate::markdown_preview::strings;
        let group = &self.groups.groups()[gi];
        let Some(doc) = group
            .active_doc()
            .and_then(|id| self.doc(id))
            .filter(|d| d.is_markdown(cx))
        else {
            return Vec::new();
        };
        let buttons: &[(&'static str, Icon, &'static str, &'static str)] =
            if doc.preview_in(group.id).is_some() {
                &[(
                    "markdown-source",
                    Icon::FileCode,
                    strings::SOURCE,
                    "markdown.reopenAsSource",
                )]
            } else {
                &[
                    (
                        "markdown-preview-side",
                        Icon::OpenPreview,
                        strings::OPEN_TO_SIDE,
                        "markdown.showPreviewToSide",
                    ),
                    (
                        "markdown-preview-open",
                        Icon::Preview,
                        strings::OPEN,
                        "markdown.showPreview",
                    ),
                ]
            };
        buttons
            .iter()
            .map(|&(id, glyph, title, command)| {
                toolbar_button(id, glyph, fg, hover)
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(title.into()))
                            .into()
                    })
                    .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                        wb.groups.focus_group(gi);
                        wb.run_command(command, window, cx)
                    }))
            })
            .collect()
    }

    /// The editor title's Unmaximize Group button: the `screen-full` icon of
    /// `toggleMaximizeEditorGroup`, toggled to the title "Unmaximize Group".
    fn maximize_button(
        &self,
        gi: usize,
        icon_fg: Hsla,
        hover: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let tip = self.nav_tooltip(
            crate::editor_layout::UNMAXIMIZE_TITLE,
            "workbench.action.toggleMaximizeEditorGroup",
            cx,
        );
        toolbar_button(
            if gi == 0 {
                "editor-maximize"
            } else {
                "editor-maximize-n"
            },
            crate::editor_layout::UNMAXIMIZE_ICON,
            icon_fg,
            hover,
        )
        .on_click(cx.listener(move |wb, _, window, cx| {
            wb.groups.focus_group(gi);
            wb.run_command("workbench.action.toggleMaximizeEditorGroup", window, cx)
        }))
        .tooltip(move |_, cx| {
            cx.new(|_| crate::code_actions::ReasonTip(tip.clone()))
                .into()
        })
    }

    /// The command center's label: the folder's name, else [`COMMAND_CENTER_LABEL`].
    pub fn command_center_label(&self) -> String {
        self.folder
            .as_deref()
            .map(crate::folder::folder_name)
            .unwrap_or_else(|| COMMAND_CENTER_LABEL.to_string())
    }

    /// Run a command from a click in this window (clicks re-point the active workbench the
    /// way keystrokes do).
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command_with(id, &nv_command::Args::none(), window, cx);
    }

    /// Run a command with arguments in this window.
    pub fn run_command_with(
        &mut self,
        id: &str,
        args: &nv_command::Args,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        dispatch_command(id, args, window, cx);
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
        // The arrows are drawn disabled while there is nowhere to go, as VS Code does.
        let disabled = hsla_of(c.disabled_foreground);
        let (can_back, can_forward) = self.title_nav_enabled();
        let arrow = |id: &'static str, i: Icon, enabled: bool, title: &str, cmd: &'static str| {
            let tip = self.nav_tooltip(title, cmd, cx);
            let button = if enabled {
                command(id, cmd, i)
            } else {
                disabled_button(id, i, disabled)
            };
            button.tooltip(move |_, cx| {
                cx.new(|_| crate::code_actions::ReasonTip(tip.clone()))
                    .into()
            })
        };
        // `workbench.navigationControl.enabled`, default on.
        let show_nav = self
            .settings
            .value("workbench.navigationControl.enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let nav = div()
            .flex()
            .gap(px(l::TOOLBAR_GAP))
            .pr(px(l::NAV_GAP))
            .child(arrow(
                "title-back",
                Icon::ArrowLeft,
                can_back,
                "Go Back",
                "workbench.action.navigateBack",
            ))
            .child(arrow(
                "title-forward",
                Icon::ArrowRight,
                can_forward,
                "Go Forward",
                "workbench.action.navigateForward",
            ));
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
            .child(self.command_center_label())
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
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                // A double click does what the system says for a title bar (zoom or minimize).
                if ev.click_count >= 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .size_full()
                    .opacity(c.title_opacity)
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(show_nav.then_some(nav))
                    .child(command_center)
                    .child(layout_actions),
            )
    }

    fn render_left_card(
        &self,
        c: &ShellColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let radius = px(l::CARD_RADIUS);
        let activity_shown = self.activity_bar_shown();
        let side = self.sidebar_position;
        let sidebar_drawn = self.sidebar_drawn();
        let corners = crate::part_position::activity_bar_corners(side, sidebar_drawn);
        let edges = crate::part_position::sidebar_edges(side, activity_shown);
        let shown = sidebar_drawn.then_some(self.sidebar_view);
        let pending_changes = self.scm_badge();
        let item = move |i: Icon, label: &'static str, active: bool| {
            let fg = if active {
                color(t, "modernActivityBarItem.activeForeground")
            } else {
                color(t, "activityBar.inactiveForeground")
            };
            div()
                .id(item_selector(i))
                .debug_selector(move || item_selector(i).to_string())
                .tooltip(move |_, cx| {
                    // Built when the tooltip opens: no keymap scan or String per frame.
                    let tip = crate::activity_bar::activity_tooltip(i, label, pending_changes, cx);
                    cx.new(|_| crate::code_actions::ReasonTip(tip)).into()
                })
                .h(px(l::ACTIVITY_ITEM_HEIGHT))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .when(active, |d| {
                            d.debug_selector(move || format!("{}-indicator", item_selector(i)))
                                .bg(
                                    // VS Code's theme rule for `.action-item.checked
                                    // .active-item-indicator` (added when the theme sets
                                    // `activityBar.activeBackground`) overrides the modern-ui
                                    // CSS's `modernActivityBarItem.activeBackground`.
                                    t.color("activityBar.activeBackground")
                                        .map(hsla_of)
                                        .unwrap_or_else(|| {
                                            color(t, "modernActivityBarItem.activeBackground")
                                        }),
                                )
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
            .when(corners.tl, |d| d.rounded_tl(radius))
            .when(corners.tr, |d| d.rounded_tr(radius))
            .when(corners.br, |d| d.rounded_br(radius))
            .when(corners.bl, |d| d.rounded_bl(radius))
            // The item rows start at the card's top edge and end at its bottom edge, over
            // the 1pt border (measured: first icon centered at y 57 = 35 + 22).
            .child(
                div().flex().flex_col().mt(px(-l::tokens::STROKE)).children(
                    ACTIVITY_ITEMS
                        .iter()
                        .map(|(i, label, action)| {
                            let active = match action {
                                ActivityAction::View(v) => Some(*v) == shown,
                                ActivityAction::ToggleAuxBar => self.aux_visible,
                            };
                            let action = *action;
                            let el = item(*i, label, active).on_click(cx.listener(
                                move |wb, _, window, cx| wb.run_activity_action(action, window, cx),
                            ));
                            if *i == Icon::SourceControl && pending_changes > 0 {
                                el.relative().child(activity_badge(pending_changes, cx))
                            } else {
                                el
                            }
                        })
                        .map(IntoElement::into_any_element)
                        .chain(self.extension_activity(shown, cx))
                        // The References container shows once its view was used.
                        .chain(self.references.is_some().then(|| {
                            item(
                                Icon::References,
                                "References",
                                shown == Some(SidebarView::References),
                            )
                            .on_click(cx.listener(|wb, _, window, cx| {
                                wb.click_activity(SidebarView::References, window, cx)
                            }))
                            .into_any_element()
                        })),
                ),
            )
            .child(div().flex().flex_col().mb(px(-l::tokens::STROKE)).children(
                ACTIVITY_BOTTOM_ITEMS.iter().map(|(i, label)| {
                    item(*i, label, false).on_click(cx.listener(
                        |wb, ev: &ClickEvent, window, cx| {
                            wb.show_manage_menu(ev.position(), window, cx)
                        },
                    ))
                }),
            ));
        let title = self.sidebar_title(cx).to_string();
        let views_overflow_empty = self.views_overflow_is_empty(cx);
        let body = match self.sidebar_view {
            SidebarView::Explorer => self.render_explorer(c, cx).into_any_element(),
            SidebarView::Search => self.render_search(window, cx).into_any_element(),
            SidebarView::Scm => self.render_scm(cx).into_any_element(),
            SidebarView::References => self.render_references(window, cx).into_any_element(),
            SidebarView::Extensions => self.render_extensions(window, cx),
            SidebarView::Extension(id) => self.render_extension_views(id, window, cx),
            view @ SidebarView::RunAndDebug => self
                .render_unavailable(view.unavailable_message().unwrap_or_default(), cx)
                .into_any_element(),
        };
        let sidebar = div()
            .debug_selector(|| "sidebar".into())
            .flex_none()
            .w(px(self.eff_sizes.sidebar))
            .h_full()
            .flex()
            .flex_col()
            .bg(color(t, "surface.background"))
            .border_t_1()
            .border_b_1()
            .border_color(hsla_of(c.card_border))
            // The edge towards the window carries the border and the rounding; the edge
            // towards the activity bar is the seam, which takes room and shows nothing
            // (`.floating-panels:not(.noactivitybar) .part.sidebar.left`, mirrored for the
            // right). Without the activity bar the card has that edge of its own too.
            .when(edges.border_left, |d| d.border_l_1())
            .when(edges.border_right, |d| d.border_r_1())
            .when(edges.round_left, |d| d.rounded_l(radius))
            .when(edges.round_right, |d| d.rounded_r(radius))
            .text_size(px(13.))
            .child(
                div()
                    .debug_selector(|| "sidebar-title".into())
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|wb, ev: &MouseDownEvent, window, cx| {
                            wb.show_views_context_menu(ev.position, window, cx);
                        }),
                    )
                    .flex_none()
                    .h(px(l::PANE_TITLE_HEIGHT))
                    .pl(px(if activity_shown && side == SideBarPosition::Left {
                        l::SIDEBAR_SEAM
                    } else {
                        0.
                    } + l::PANE_TITLE_PADDING))
                    .pr(px(if activity_shown && side == SideBarPosition::Right {
                        l::SIDEBAR_SEAM
                    } else {
                        0.
                    } + l::PANE_TITLE_ACTIONS_PADDING))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(l::PANE_TITLE_FONT))
                    .font_weight(l::PANE_TITLE_WEIGHT)
                    .text_color(color(t, "sideBarTitle.foreground"))
                    .child(
                        div()
                            .debug_selector(|| "sidebar-title-label".into())
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .when(self.sidebar_view == SidebarView::Search, |d| {
                                d.children(self.render_search_actions(cx))
                            })
                            .when(self.sidebar_view == SidebarView::Scm, |d| {
                                d.children(self.render_scm_actions(cx))
                            })
                            .when(self.sidebar_view == SidebarView::References, |d| {
                                d.children(self.render_references_actions(cx))
                            })
                            .when(self.sidebar_view == SidebarView::Extensions, |d| {
                                d.children(self.render_extensions_actions(cx))
                            })
                            .when(!views_overflow_empty, |d| {
                                d.child(
                                    toolbar_button(
                                        "explorer-more",
                                        Icon::Ellipsis,
                                        color(t, "icon.foreground"),
                                        color(t, "toolbar.hoverBackground"),
                                    )
                                    .relative()
                                    .child(self.track_bounds("explorer-more", 0))
                                    .tooltip(|_, cx| {
                                        cx.new(|_| {
                                            crate::code_actions::ReasonTip(
                                                crate::overflow_menus::MORE_ACTIONS.into(),
                                            )
                                        })
                                        .into()
                                    })
                                    .on_click(cx.listener(
                                        |wb, ev: &ClickEvent, window, cx| {
                                            let anchor =
                                                wb.button_anchor("explorer-more", 0, ev.position());
                                            wb.show_views_overflow(anchor, window, cx)
                                        },
                                    )),
                                )
                            }),
                    ),
            )
            .child(body);
        let activity_bar = activity_shown.then_some(activity_bar);
        let (outer_first, outer_last) = match side {
            SideBarPosition::Left => (activity_bar, None),
            SideBarPosition::Right => (None, activity_bar),
        };
        div()
            .debug_selector(|| "left-card".into())
            .flex_none()
            .h_full()
            .flex()
            .flex_row()
            // The activity bar is the outer element: first on the left, last on the right.
            .children(outer_first)
            .when(sidebar_drawn, |d| d.child(sidebar))
            .children(outer_last)
    }

    /// The tab's close button, VS Code style: × on the active tab and on hover, ● on a dirty
    /// tab that is not hovered (both glyphs are drawn; hover swaps their opacity, see
    /// [`tab_close_glyphs`]). Clicking it closes that tab, asking first when dirty.
    fn render_tab_close(
        &self,
        (group, ix): (usize, usize),
        doc: DocId,
        (active, dirty, pinned): (bool, bool, bool),
        fg: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let hover_bg = color(t, "toolbar.hoverBackground");
        let (dot, close) = tab_close_glyphs(active, dirty, false);
        let (hover_dot, hover_close) = tab_close_glyphs(active, dirty, true);
        let key = tab_key(doc);
        let selector = move |name: &str| match group {
            0 => format!("{name}-{ix}"),
            g => format!("{name}-{g}-{ix}"),
        };
        let glyph = |i: Icon, selector: String, opacity: f32, hover: f32| {
            div()
                .debug_selector(move || selector)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .opacity(opacity)
                .group_hover(key.clone(), move |s| s.opacity(hover))
                .child(icon(i, px(l::TOOLBAR_ICON), fg))
        };
        div()
            .flex_none()
            .w(px(l::TAB_CLOSE_SLOT))
            .h_full()
            .pr(px(l::TAB_CLOSE_RIGHT))
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id(("tab-close", doc))
                    .debug_selector(move || selector("tab-close"))
                    .relative()
                    .size(px(l::TAB_CLOSE_BUTTON))
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .hover(move |s| s.bg(hover_bg))
                    // A pinned tab shows the pin where the close button is (VS Code's
                    // Unpin Editor action, `pinned` / `pinned-dirty`); the button unpins.
                    .when(pinned, |d| {
                        // `.sticky.dirty .action-label:not(:hover)`: the pointer on the
                        // button turns `pinned-dirty` into the plain pin.
                        let dirty_pin = dirty && self.pin_hover != Some(doc);
                        d.child(glyph(
                            if dirty_pin {
                                Icon::PinnedDirty
                            } else {
                                Icon::Pinned
                            },
                            selector(if dirty_pin {
                                "tab-pinned-dirty-glyph"
                            } else {
                                "tab-pin-glyph"
                            }),
                            1.,
                            1.,
                        ))
                    })
                    .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                        if *hovered {
                            wb.pin_hover = Some(doc);
                        } else if wb.pin_hover == Some(doc) {
                            wb.pin_hover = None;
                        } else {
                            return;
                        }
                        cx.notify();
                    }))
                    .when(!pinned, |d| {
                        d.child(glyph(
                            Icon::CircleFilled,
                            selector("tab-dirty-glyph"),
                            dot,
                            hover_dot,
                        ))
                        .child(glyph(
                            Icon::Close,
                            selector("tab-close-glyph"),
                            close,
                            hover_close,
                        ))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        cx.stop_propagation();
                        if pinned {
                            wb.groups.unstick(group, doc);
                            cx.notify();
                        } else {
                            wb.close(group, doc, window, cx);
                        }
                    })),
            )
    }

    /// A tab's hover text: its full path (`getHoverTitle` calls `getTitle(2)` = `longTitle`
    /// = `getUriLabel`, 1.151.1 JS byte 7555814 and 4118474) plus the decoration's words.
    pub fn tab_hover_title(&self, id: DocId) -> Option<String> {
        let doc = self.doc(id)?;
        if let Some(title) = self
            .decoration_entry(id)
            .as_ref()
            .and_then(|e| e.title.clone())
        {
            return Some(title);
        }
        Some(
            doc.path
                .as_ref()
                .map_or_else(|| doc.file_name(), |p| p.display().to_string()),
        )
    }

    /// The style of tab `ix` of group `gi`: its colours follow whether it is the group's
    /// active tab and whether the group is the active one, and nothing else (not keyboard
    /// focus, not the window being active).
    fn tab_style_of(&self, gi: usize, ix: usize, cx: &gpui::App) -> TabStyle {
        let active = self.groups.groups()[gi].active_index() == Some(ix);
        TabStyle::resolve(cx.theme(), active, gi == self.groups.active_index())
    }

    /// The styles [`render_tabs`](Self::render_tabs) gives group `gi`'s tabs. For tests.
    #[doc(hidden)]
    pub fn tab_styles(&self, gi: usize, cx: &gpui::App) -> Vec<TabStyle> {
        (0..self.groups.groups()[gi].tabs().len())
            .map(|ix| self.tab_style_of(gi, ix, cx))
            .collect()
    }

    /// Group `gi`'s tabs as VS Code's connected tabs: the active tab has the editor's
    /// surface, rounded top corners and shoulders curving into the strip; the others are
    /// strip-coloured with no separators (`--modern-ui-editor-tab-border: transparent`).
    /// Each has the file icon, the label (italic for a preview tab, with its folder when
    /// two tabs share a name) and a close button (● when dirty); click to activate,
    /// double-click to keep, drag to reorder or move to another group. With `fit` sizing a
    /// tab is at most 400px wide (1.151.1 `.tab.sizing-fit`, CSS byte 301039), its label
    /// ellipsizes (`text-overflow: ellipsis`, CSS bytes 108621 and 2048366) and close button,
    /// dirty dot and badges stay visible; the strip scrolls horizontally or wraps over rows
    /// when `workbench.editor.wrapTabs` is on (`updateFitTabMaxWidth`, JS byte 7593717).
    fn render_tabs(
        &self,
        gi: usize,
        group_width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let strip = color(t, "editorGroupHeader.tabsBackground");
        let group = &self.groups.groups()[gi];
        // VS Code marks the gap a dragged tab would drop into with a line, not a fill.
        let drop_border = color(t, "tab.dragAndDropBorder");
        let drop_at = self.tab_drop_line(gi, cx);
        let n_tabs = group.tabs().len();
        let single =
            (self.tabs_mode() == crate::tab_modes::ShowTabs::Single).then(|| group.active_index());
        let fit = self.chrome.tab_sizing_fit && single.is_none();
        let wrap = self.chrome.wrap_tabs && single.is_none();
        let available = {
            let buttons = if self.groups.is_maximized() { 3. } else { 2. };
            let toolbar_w = buttons * l::TOOLBAR_BUTTON + (buttons + 1.) * l::TOOLBAR_GAP;
            (group_width - toolbar_w).max(0.)
        };
        let max_w = fit_tab_max_width(available, wrap);
        let descriptions = self.tab_descriptions(gi);
        let weak_wb = cx.entity().downgrade();
        let tabs: Vec<_> = group
            .tabs()
            .iter()
            .zip(descriptions)
            .enumerate()
            // `single`: only the active editor's tab.
            .filter(|(ix, _)| single.is_none_or(|active| active == Some(*ix)))
            .filter_map(|(ix, (tab, description))| {
                let doc = self.doc(tab.doc)?;
                let id = doc.id;
                let active = group.active_index() == Some(ix);
                let st = self.tab_style_of(gi, ix, cx);
                let shoulder = |left: bool| {
                    let r = px(l::TAB_SHOULDER_RADIUS);
                    div()
                        .absolute()
                        .bottom_0()
                        .size(r)
                        .when(left, |d| d.left(-r))
                        .when(!left, |d| d.right(-r))
                        .bg(st.background.unwrap_or(strip))
                        .child(
                            div()
                                .size_full()
                                .bg(strip)
                                .when(left, |d| d.rounded_br(r))
                                .when(!left, |d| d.rounded_bl(r)),
                        )
                };
                let name = doc.file_name();
                let entry = self.decoration_entry(id);
                let name_color = entry
                    .as_ref()
                    .and_then(|e| e.rendered.color)
                    .map(|key| color(t, key));
                // The strike-through always applies; the colour and badge follow their settings.
                let strike = entry.as_ref().is_some_and(|e| e.rendered.strikethrough);
                let dragged = DraggedTab {
                    doc: id,
                    group: gi,
                    label: name.clone().into(),
                    path: doc.icon_path().to_path_buf(),
                };
                let drop_line = |d: Stateful<Div>, after: bool| {
                    d.child(
                        div()
                            .debug_selector(|| "tab-drop-line".into())
                            .absolute()
                            .top_0()
                            .h_full()
                            .w(px(l::TAB_DROP_LINE_WIDTH))
                            .when(after, |d| d.right(px(-l::TAB_DROP_LINE_WIDTH)))
                            .when(!after, |d| d.left_0())
                            .bg(drop_border),
                    )
                };
                let line = drop_at.and_then(|at| {
                    if at == ix {
                        Some(false)
                    } else {
                        (at == ix + 1 && at == n_tabs).then_some(true)
                    }
                });
                Some(
                    div()
                        .id(("tab", id))
                        .debug_selector(move || match gi {
                            0 => format!("tab-{ix}"),
                            g => format!("tab-{g}-{ix}"),
                        })
                        .group(tab_key(id))
                        .relative()
                        .flex_none()
                        .h(px(l::TAB_HEIGHT))
                        .when(fit, |d| d.max_w(px(max_w)))
                        .pl(px(l::TAB_PADDING_LEFT))
                        .flex()
                        .items_center()
                        .when_some(st.background, |d, bg| d.bg(bg))
                        .text_color(st.foreground)
                        .when(active, |d| {
                            d.rounded_t(px(l::TAB_RADIUS))
                                .when(ix > 0, |d| d.child(shoulder(true)))
                                .child(shoulder(false))
                        })
                        // The first tab meets the card's rounded corner.
                        .when(gi == 0 && ix == 0, |d| {
                            d.rounded_tl(px(l::CARD_RADIUS - l::tokens::STROKE))
                        })
                        .when_some(st.border_top, |d, top| {
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(l::tokens::STROKE))
                                    .bg(top),
                            )
                        })
                        .when_some(
                            tab_divider_color(
                                t,
                                ix.checked_sub(1).map(|p| group.active_index() == Some(p)),
                                active,
                            ),
                            |d, c| {
                                d.child(
                                    div()
                                        .debug_selector(move || format!("tab-divider-{ix}"))
                                        .absolute()
                                        .top(px((l::TAB_HEIGHT - l::TAB_DIVIDER_HEIGHT) / 2.))
                                        .left_0()
                                        .w(px(l::tokens::STROKE))
                                        .h(px(l::TAB_DIVIDER_HEIGHT))
                                        .bg(c),
                                )
                            },
                        )
                        .child(match &doc.pane {
                            // A pane's tab has its icon where a file has its file icon.
                            Some(pane) => {
                                crate::file_icons::pane_icon(&pane.kind, l::TAB_FONT, st.foreground)
                                    .when_some(self.page_icon(&pane.kind), |_, icon| {
                                        crate::file_icons::picture_slot(icon, st.foreground, cx)
                                    })
                            }
                            None => file_icon(doc.icon_path(), l::TAB_FONT, st.foreground, cx),
                        })
                        .child(
                            div()
                                .debug_selector(move || match gi {
                                    0 => format!("tab-label-{ix}"),
                                    g => format!("tab-{g}-label-{ix}"),
                                })
                                .flex_grow_1()
                                .flex_shrink_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .when(tab.preview, |d| d.italic())
                                .when(strike, |d| d.line_through())
                                .when_some(name_color, |d, c| d.text_color(c))
                                .child(name),
                        )
                        .when_some(
                            entry.as_ref().and_then(|e| e.rendered.badge.as_ref()),
                            |d, badge| {
                                d.child(
                                    div()
                                        .debug_selector(move || match gi {
                                            0 => format!("tab-badge-{ix}"),
                                            g => format!("tab-badge-{g}-{ix}"),
                                        })
                                        .flex_none()
                                        .ml(px(l::TAB_DESCRIPTION_GAP))
                                        .child(match badge {
                                            crate::tab_decorations::Badge::Icon(name) => {
                                                match Icon::ALL.iter().find(|i| i.name() == *name) {
                                                    Some(i) => {
                                                        icon(*i, px(l::TOOLBAR_ICON), st.foreground)
                                                    }
                                                    None => div(),
                                                }
                                            }
                                            crate::tab_decorations::Badge::Text(text) => {
                                                div().child(text.clone())
                                            }
                                        }),
                                )
                            },
                        )
                        .tooltip({
                            let weak_wb = weak_wb.clone();
                            move |_, cx| {
                                let tip = weak_wb
                                    .upgrade()
                                    .and_then(|wb| wb.read(cx).tab_hover_title(id))
                                    .unwrap_or_default();
                                cx.new(|_| crate::code_actions::ReasonTip(tip)).into()
                            }
                        })
                        .when(!description.is_empty(), |d| {
                            d.child(
                                div()
                                    .debug_selector(move || match gi {
                                        0 => format!("tab-description-{ix}"),
                                        g => format!("tab-description-{g}-{ix}"),
                                    })
                                    .flex_shrink_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .ml(px(l::TAB_DESCRIPTION_GAP))
                                    .text_size(px(l::TAB_DESCRIPTION_FONT))
                                    .opacity(l::TAB_DESCRIPTION_OPACITY)
                                    .when(tab.preview, |d| d.italic())
                                    .child(description),
                            )
                        })
                        .child(self.render_tab_close(
                            (gi, ix),
                            id,
                            (active, doc.is_dirty(cx), group.is_sticky(ix)),
                            st.foreground,
                            cx,
                        ))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                                wb.show_tab_context_menu(gi, ix, ev.position, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        // Middle click closes the tab (`auxclick`), unless the setting keeps
                        // a pinned one open.
                        .on_mouse_up(
                            MouseButton::Middle,
                            cx.listener(move |wb, _: &gpui::MouseUpEvent, window, cx| {
                                wb.close_tab_with_mouse(gi, id, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_click(cx.listener(move |wb, ev: &gpui::ClickEvent, window, cx| {
                            wb.activate(gi, ix, window, cx);
                            if ev.click_count() >= 2 {
                                wb.groups.pin(id);
                            }
                        }))
                        .when_some(line, drop_line)
                        .on_drag(dragged, |tab, _, _, cx| cx.new(|_| tab.clone()))
                        .on_drag_move(cx.listener(
                            move |wb, ev: &DragMoveEvent<DraggedTab>, _, _| {
                                wb.tab_bounds.insert((gi, ix), ev.bounds);
                            },
                        ))
                        .on_drop(cx.listener(move |wb, tab: &DraggedTab, window, cx| {
                            let pointer = window.mouse_position();
                            wb.drop_tab_at(tab.group, tab.doc, gi, pointer, window, cx)
                        })),
                )
            })
            .collect();
        let (icon_fg, hover) = (
            color(t, "icon.foreground"),
            color(t, "toolbar.hoverBackground"),
        );
        let scroll = self.tab_scroll.get(&group.id).cloned().unwrap_or_default();
        let n = self.groups.len();
        let radius = px(l::CARD_RADIUS - l::tokens::STROKE);
        div()
            .id(("tab-strip", group.id.0 as usize))
            .debug_selector(move || match gi {
                0 => "tab-strip".into(),
                g => format!("tab-strip-{g}"),
            })
            .flex_none()
            .when(wrap, |d| d.min_h(px(l::TAB_HEIGHT)))
            .when(!wrap, |d| d.h(px(l::TAB_HEIGHT)))
            .w_full()
            .flex()
            .flex_row()
            .bg(strip)
            .when(gi == 0, |d| d.rounded_tl(radius))
            .when(gi + 1 == n, |d| d.rounded_tr(radius))
            .text_size(px(l::TAB_FONT))
            // Files dropped on the tab bar open in the group; a folder does not open a workspace
            // (`allowWorkspaceOpen: false`).
            .on_drop(
                cx.listener(move |wb, paths: &gpui::ExternalPaths, window, cx| {
                    wb.drop_external_paths_with(paths.paths().to_vec(), Some(gi), false, window, cx)
                }),
            )
            .child(
                div()
                    .id(("tabs", group.id.0 as usize))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .when(wrap, |d| d.h_auto().flex_wrap())
                    .when(!wrap, |d| {
                        d.h_full().overflow_x_scroll().track_scroll(&scroll)
                    })
                    .children(tabs)
                    .on_drag_move(
                        cx.listener(move |wb, ev: &DragMoveEvent<DraggedTab>, _, cx| {
                            let over = ev.bounds.contains(&ev.event.position);
                            let pointer = over.then_some((gi, ev.event.position));
                            let was_here = wb.tab_drag_pointer.is_some_and(|(g, _)| g == gi);
                            if over || was_here {
                                wb.tab_drag_pointer = pointer;
                                cx.notify();
                            }
                        }),
                    )
                    .on_drop(cx.listener(move |wb, tab: &DraggedTab, window, cx| {
                        let pointer = window.mouse_position();
                        wb.drop_tab_at(tab.group, tab.doc, gi, pointer, window, cx)
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .pl(px(l::TOOLBAR_GAP))
                    .pr(px(l::TOOLBAR_GAP))
                    .flex()
                    .items_center()
                    .gap(px(l::TOOLBAR_GAP))
                    // `toggleMaximizeEditorGroup` leads the editor title's navigation group while a
                    // group is maximized (`when: editorPartMaximizedEditorGroup`).
                    .when(self.groups.is_maximized(), |d| {
                        d.child(self.maximize_button(gi, icon_fg, hover, cx))
                    })
                    .children(self.revision_buttons(gi, icon_fg, hover, cx))
                    .children(self.markdown_buttons(gi, icon_fg, hover, cx))
                    .children(self.extension_title_buttons(gi, cx))
                    .child(
                        toolbar_button(
                            if gi == 0 {
                                "editor-split"
                            } else {
                                "editor-split-n"
                            },
                            // `split-horizontal` splits to the right, `split-vertical` down
                            // (`openSideBySideDirection`); Alt shows and runs the other one.
                            self.split_button_icon(),
                            icon_fg,
                            hover,
                        )
                        .on_click(cx.listener(
                            move |wb, ev: &ClickEvent, window, cx| {
                                wb.groups.focus_group(gi);
                                let command = if ev.modifiers().alt {
                                    "workbench.action.splitEditorOrthogonal"
                                } else {
                                    "workbench.action.splitEditor"
                                };
                                wb.run_command(command, window, cx)
                            },
                        )),
                    )
                    .child(
                        toolbar_button(
                            if gi == 0 {
                                "editor-more"
                            } else {
                                "editor-more-n"
                            },
                            Icon::Ellipsis,
                            icon_fg,
                            hover,
                        )
                        .relative()
                        .child(self.track_bounds("editor-more", gi))
                        .tooltip(|_, cx| {
                            cx.new(|_| {
                                crate::code_actions::ReasonTip(
                                    crate::overflow_menus::MORE_ACTIONS.into(),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(
                            move |wb, ev: &ClickEvent, window, cx| {
                                let anchor = wb.button_anchor("editor-more", gi, ev.position());
                                wb.show_editor_overflow(gi, anchor, window, cx)
                            },
                        )),
                    ),
            )
    }

    /// One editor group: tabs, breadcrumbs and the active editor, or nothing when empty.
    /// Dropping a tab on the editor moves it into this group.
    pub(crate) fn render_group(
        &self,
        gi: usize,
        group_width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let group = &self.groups.groups()[gi];
        let doc = group.active_doc().and_then(|id| self.doc(id));
        let drop_bg = color(t, "editorGroup.dropBackground");
        let body = div()
            .id(("group-body", group.id.0 as usize))
            .debug_selector(move || match gi {
                0 => "editor-text".into(),
                g => format!("editor-text-{g}"),
            })
            .flex_1()
            .min_h_0()
            .drag_over::<DraggedTab>(move |s, _, _, _| s.bg(drop_bg))
            .on_drop(cx.listener(move |wb, tab: &DraggedTab, window, cx| {
                wb.drop_tab_from(tab.group, tab.doc, gi, None, window, cx)
            }))
            // Files dropped from the OS open pinned in the group under the pointer.
            .on_drop(
                cx.listener(move |wb, paths: &gpui::ExternalPaths, window, cx| {
                    wb.drop_external_paths_with(paths.paths().to_vec(), Some(gi), true, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, window, cx| {
                    if wb.groups.active_index() != gi {
                        wb.groups.focus_group(gi);
                        wb.focus_active_editor(window, cx);
                    }
                }),
            );
        let column = div()
            .debug_selector(move || format!("group-{gi}"))
            .size_full()
            .flex()
            .flex_col();
        match doc {
            Some(doc) => column
                // `none` draws no tab row (`workbench.editor.showTabs`).
                .children(
                    (self.tabs_mode() != crate::tab_modes::ShowTabs::None)
                        .then(|| self.render_tabs(gi, group_width, cx)),
                )
                .children(
                    self.breadcrumbs_shown(doc)
                        .then(|| self.render_breadcrumbs(gi, doc, cx)),
                )
                .child(match (&doc.large_file_prompt, &doc.diff, &doc.pane) {
                    (Some(prompt), _, _) => body.child(self.render_large_file_placeholder(
                        doc.id,
                        prompt.size,
                        &prompt.focus,
                        cx,
                    )),
                    (None, _, Some(pane)) => body.child(pane.view.clone()),
                    (None, Some(diff), None) => body.child(diff.editor.clone()),
                    (None, None, None) => match doc.preview_in(group.id) {
                        Some(preview) => body.child(preview.clone()),
                        None => {
                            let view = doc.view_in(group.id).unwrap_or(doc.primary_view());
                            match self.git_blame.strips.get(&view.entity_id()) {
                                Some(strip) => {
                                    body.child(div().size_full().flex().child(strip.clone()).child(
                                        div().flex_1().min_w_0().h_full().child(view.clone()),
                                    ))
                                }
                                None => body.child(view.clone()),
                            }
                        }
                    },
                }),
            // The empty group's own title area carries the same button while maximized
            // (`MenuId.EmptyEditorGroup`).
            None => column
                .relative()
                .child(body.children(self.watermark(cx)))
                .when(self.groups.is_maximized(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .right(px(l::TOOLBAR_GAP))
                            .h(px(l::TAB_HEIGHT))
                            .flex()
                            .items_center()
                            .child(self.maximize_button(
                                gi,
                                color(t, "icon.foreground"),
                                color(t, "toolbar.hoverBackground"),
                                cx,
                            )),
                    )
                }),
        }
    }

    fn render_editor_card(
        &mut self,
        c: &ShellColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let card = div()
            .debug_selector(|| "editor-card".into())
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .bg(color(t, "editor.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS));
        card.id("editor-groups")
            .child(self.render_grid(window, cx))
            .relative()
            .child(card_corners(
                hsla_of(c.shell),
                hsla_of(c.card_border),
                "editor-card-corners",
            ))
            .into_any_element()
    }

    /// The secondary side bar's composite bar, drawn like the panel's tabs: its one view
    /// container, Chat, active and underlined.
    fn render_aux_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let active_fg = color(t, "panelTitle.activeForeground");
        div().h_full().flex().child(
            div()
                .id("aux-tab-chat")
                .relative()
                .flex_none()
                .h_full()
                .px(px(l::PANEL_TAB_PADDING_X))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    panel_tab_label("Chat", active_fg)
                        .debug_selector(|| "aux-tab-label-chat".into()),
                )
                .child(
                    div()
                        .debug_selector(|| "aux-active-indicator".into())
                        .absolute()
                        .left(px(l::PANEL_TAB_PADDING_X))
                        .right(px(l::PANEL_TAB_PADDING_X))
                        .bottom(px(l::PANEL_TAB_INDICATOR_BOTTOM))
                        .h(px(1.))
                        .bg(color(t, "panelTitle.activeBorder")),
                )
                .on_click(cx.listener(|wb, _, window, cx| {
                    wb.run_command("workbench.action.chat.focusInput", window, cx)
                })),
        )
    }

    fn render_aux_card(&self, c: &ShellColors, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (fg, hover) = (
            color(t, "icon.foreground"),
            color(t, "toolbar.hoverBackground"),
        );
        let maximized = self.aux_maximized();
        let chat_button = |id, glyph, command: &'static str| {
            crate::chat::title_button(id, glyph, fg, hover)
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)))
        };
        div()
            .debug_selector(|| "aux-card".into())
            .map(|d| {
                if maximized {
                    d.flex_1().min_w_0()
                } else {
                    d.flex_none().w(px(self.eff_sizes.aux))
                }
            })
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(color(t, "sideBar.background"))
            .border_1()
            .border_color(hsla_of(c.card_border))
            .rounded(px(l::CARD_RADIUS))
            .child(
                div()
                    .debug_selector(|| "aux-title".into())
                    .flex_none()
                    .h(px(l::PANE_TITLE_HEIGHT))
                    .pl(px(l::PANEL_TITLE_PADDING_X))
                    .pr(px(l::PANE_TITLE_ACTIONS_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(l::TOOLBAR_GAP))
                    .child(self.render_aux_tabs(cx))
                    .child(div().flex_1())
                    .child(chat_button(
                        "aux-new-chat",
                        crate::chat::NEW_CHAT_GLYPH,
                        "workbench.action.chat.newChat",
                    ))
                    .child(chat_button(
                        "aux-chat-history",
                        crate::chat::HISTORY_GLYPH,
                        "workbench.action.chat.history",
                    ))
                    .child(
                        toolbar_button("aux-maximize", Icon::ScreenFull, fg, hover)
                            // `.action-label.checked`
                            .when(maximized, |d| {
                                d.bg(color(t, "inputOption.activeBackground"))
                                    .border_1()
                                    .border_color(color(t, "inputOption.activeBorder"))
                            })
                            .tooltip(move |_, cx| {
                                let tip = if maximized {
                                    crate::aux_maximize::RESTORE_TITLE
                                } else {
                                    crate::aux_maximize::MAXIMIZE_TITLE
                                };
                                cx.new(|_| crate::code_actions::ReasonTip(tip.into()))
                                    .into()
                            })
                            .on_click(cx.listener(|wb, _, window, cx| {
                                wb.run_command(
                                    "workbench.action.toggleMaximizedAuxiliaryBar",
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        toolbar_button("aux-close", Icon::Close, fg, hover).on_click(cx.listener(
                            |wb, _, window, cx| {
                                wb.run_command("workbench.action.toggleAuxiliaryBar", window, cx)
                            },
                        )),
                    ),
            )
            .child(crate::chat_attach::chat_drop_target(
                div().flex_1().min_h_0().child(self.agent_panel.clone()),
            ))
    }

    /// The sash of `part`, to be placed on its boundary by the caller.
    fn render_part_sash(
        &self,
        part: Part,
        axis: SashAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let style = self.sash_style(cx);
        let workbench = cx.entity().downgrade();
        let id = crate::sashes::sash_id(part);
        sash(
            id,
            axis,
            style,
            move |_, cx| {
                workbench
                    .update(cx, |wb, cx| wb.reset_part_size(part, cx))
                    .ok();
            },
            window,
            cx,
        )
        .debug_selector(move || id.into())
        .absolute()
    }

    fn render_status_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let colors =
            l::StatusColors::resolve(cx.theme(), window.is_window_active(), self.folder.is_some());
        let fg = hsla_of(colors.foreground);
        let palette = crate::statusbar::StatusPalette::new(fg, cx);
        let model = self.status_entries(cx);
        let (left, right) = (
            model.visible(crate::statusbar::Align::Left),
            model.visible(crate::statusbar::Align::Right),
        );
        let (m, p) = (l::STATUS_ITEM_MARGIN, l::STATUS_ITEM_PADDING);
        let modern_ui_compact = self
            .settings
            .value("window.density.layout")
            .is_some_and(|v| v.as_str() == Some("compact"));
        let edge = if modern_ui_compact {
            l::tokens::SPACING_4
        } else {
            l::STATUS_EDGE_LABEL_PADDING
        };
        let left_items: Vec<AnyElement> = left
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let selector = format!("status-left-{i}");
                // First-visible item: no outer padding-left; label keeps 0 6px.
                let geometry = if i == 0 {
                    ((0., 0.), 0., (edge, edge))
                } else {
                    ((0., 0.), m, (p, p))
                };
                self.render_status_item(entry, selector, geometry, &palette, cx)
            })
            .collect();
        let right_count = right.len();
        let right_items: Vec<AnyElement> = right
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let selector = format!("status-right-{i}");
                let geometry = if i + 1 == right_count {
                    ((0., 0.), 0., (edge, edge))
                } else {
                    ((0., 0.), m, (p, p))
                };
                self.render_status_item(entry, selector, geometry, &palette, cx)
            })
            .collect();
        let activity_bar_compact = self
            .settings
            .value("workbench.activityBar.compact")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let inset = l::status_bar_inline_inset(
            activity_bar_compact,
            modern_ui_compact,
            self.activity_bar_shown(),
        );
        div()
            .debug_selector(|| "status-bar".into())
            .flex_none()
            .h(px(l::STATUS_BAR_HEIGHT))
            .w_full()
            .px(px(inset))
            // On the shell's color the text sits nearer the cards; in a bar of its own, centered.
            .when(colors.matches_shell, |d| {
                d.pb(px(l::STATUS_BAR_PADDING_BOTTOM))
            })
            .bg(hsla_of(colors.background))
            .flex()
            .items_center()
            .justify_between()
            .text_color(fg)
            .text_size(px(l::STATUS_FONT))
            // A right click off every entry (an entry's own handler stops this one).
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, ev: &gpui::MouseDownEvent, window, cx| {
                    wb.show_status_bar_menu(None, ev.position, window, cx)
                }),
            )
            .child(div().h_full().flex().children(left_items))
            .child(div().h_full().flex().children(right_items))
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.sync_markdown_previews(window, cx);
        self.sync_status_bar_setting();
        self.sync_chrome_settings();
        self.sync_menu_state(cx);
        // One frame passed: the editor views painted from here on are the visible ones.
        nv_editor_view::frame_clock::advance_frame(window, cx);
        self.sync_context_menu(window, cx);
        self.sync_extension_views(cx);
        self.sync_pages(window, cx);
        self.sync_decorations(cx);
        self.exthost_tell_terminals(cx);
        self.sync_aux_maximized(cx);
        self.sync_part_sizes(window);
        self.sync_chat_room(window, cx);
        self.sync_notifications(window, cx);
        let c = self.shell_colors(window, cx);
        let banner = self.render_restricted_banner(cx);
        self.banner_height = if banner.is_some() {
            crate::trust::BANNER_LINE_HEIGHT
        } else {
            0.
        };
        let title_bar = self.render_title_bar(&c, window, cx);
        // An empty left card (no activity bar, no side bar) is not laid out: it would still
        // take a flex gap.
        let left = (self.left_card_width() > 0.0).then(|| self.render_left_card(&c, window, cx));
        let editor = self.render_editor_card(&c, window, cx);
        let (side, pos) = (self.sidebar_position, self.panel_position);
        // The distance of the side bar's inner edge from the window's edge on its side.
        let sidebar_edge = l::CARD_MARGIN + self.left_card_width();
        // Each strip keeps the centre it had at the default size, in the middle of the gap.
        let (sash_size, _) = self.sash_sizes();
        let grow = SASH_SIZE / 2. - sash_size / 2.;
        let sidebar_sash = self
            .render_part_sash(Part::SideBar, SashAxis::Vertical, window, cx)
            .top_0()
            .bottom(px(l::CARD_MARGIN))
            .w(px(sash_size));
        let sidebar_sash = match side {
            SideBarPosition::Left => sidebar_sash.left(px(sidebar_edge + grow)),
            SideBarPosition::Right => sidebar_sash.right(px(sidebar_edge + grow)),
        };
        let aux_sash = (self.aux_drawn() && !self.aux_maximized()).then(|| {
            let strip = self
                .render_part_sash(Part::AuxBar, SashAxis::Vertical, window, cx)
                .top_0()
                .bottom(px(l::CARD_MARGIN))
                .w(px(sash_size));
            let offset = px(l::CARD_MARGIN + self.eff_sizes.aux + grow);
            match side {
                SideBarPosition::Left => strip.right(offset),
                SideBarPosition::Right => strip.left(offset),
            }
        });
        let panel_sash = (self.panel_visible && !self.panel_maximized).then(|| {
            let (extent, axis) = if pos.is_vertical() {
                (self.eff_sizes.panel_width, SashAxis::Vertical)
            } else {
                (self.eff_sizes.panel, SashAxis::Horizontal)
            };
            let strip = self.render_part_sash(Part::Panel, axis, window, cx);
            let offset = px(extent + grow);
            match pos {
                PanelPosition::Bottom => strip.bottom(offset).left_0().right_0().h(px(sash_size)),
                PanelPosition::Top => strip.top(offset).left_0().right_0().h(px(sash_size)),
                PanelPosition::Left => strip.left(offset).top_0().bottom_0().w(px(sash_size)),
                PanelPosition::Right => strip.right(offset).top_0().bottom_0().w(px(sash_size)),
            }
        });
        let mut panel = self
            .panel_visible
            .then(|| self.render_panel_card(&c, window, cx));
        let mut aux = self.aux_drawn().then(|| self.render_aux_card(&c, cx));
        let status = self
            .status_bar_shown()
            .then(|| self.render_status_bar(window, cx));
        let notifications = self.render_notification_layer(window, cx);
        let palette = self.quick.as_ref().map(|q| q.picker.clone());
        let picker = self.render_breadcrumb_picker(window, cx);
        let context_menu = self.context_menu.as_ref().map(|m| m.menu.clone());
        let mut left = left;
        let mut editor = Some(editor);
        let mut middle = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .gap(px(l::CARD_MARGIN));
        middle = if pos.is_vertical() {
            middle.flex_row()
        } else {
            middle.flex_col()
        };
        let editor_shown = !(self.panel_visible && self.panel_maximized);
        for cell in middle_order(pos) {
            match cell {
                Cell::Editor if editor_shown => middle = middle.children(editor.take()),
                Cell::Editor => {}
                Cell::Panel => middle = middle.children(panel.take()),
            }
        }
        let middle = middle.children(panel_sash);
        // The maximized secondary side bar has the editor's room.
        let mut middle = (!self.aux_maximized()).then_some(middle);
        let mut row = div()
            .flex_1()
            .min_h_0()
            .px(px(l::CARD_MARGIN))
            .pb(px(l::CARD_MARGIN))
            .relative()
            .flex()
            .flex_row()
            .gap(px(l::CARD_MARGIN))
            // The sashes of the parts report their drags here, relative to the row.
            .on_drag_move(cx.listener(|wb, ev: &DragMoveEvent<SashDrag>, window, cx| {
                wb.sash_drag(ev, window, cx)
            }));
        for slot in card_order(side) {
            match slot {
                // The activity bar and the side bar are one card.
                Slot::Activity | Slot::SideBar => row = row.children(left.take()),
                Slot::Middle => row = row.children(middle.take()),
                Slot::Aux => row = row.children(aux.take()),
            }
        }
        let row = row.child(sidebar_sash).children(aux_sash);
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
            // A picker opened by a chord (Ctrl+Tab) accepts when the chord's key is released.
            .on_modifiers_changed(cx.listener(|wb, ev: &gpui::ModifiersChangedEvent, _, cx| {
                wb.on_modifiers_changed(ev, cx)
            }))
            // No window-level drop handler: each site of the bundle's drop handler (`W1`) has its
            // own `allowWorkspaceOpen` (tab bar false, editor group true, the explorer without
            // a folder true).
            // The mouse's back and forward buttons (`workbench.editor.mouseBackForwardToNavigate`)
            // act on the press and swallow it, as the bundle's mousedown handler does.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|wb, _, window, cx| {
                    if wb.mouse_navigates() {
                        cx.stop_propagation();
                        wb.go_back(window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|wb, _, window, cx| {
                    if wb.mouse_navigates() {
                        cx.stop_propagation();
                        wb.go_forward(window, cx);
                    }
                }),
            )
            .children(banner)
            .child(title_bar)
            .child(row)
            .children(status)
            .children(notifications)
            .children(picker)
            .children(palette.map(|p| {
                // VS Code `quickPickTop`: 6 with the command center on (it covers it).
                let (left, _) = nv_palette::widget_frame(window.viewport_size().width.as_f32());
                div()
                    .absolute()
                    .top(px(l::QUICK_INPUT_TOP))
                    .left(px(left))
                    .child(p)
                    .children(self.covers_pages())
            }))
            .children(context_menu)
            .children(self.render_dialog())
            .children(self.place_pages(window, cx))
    }
}

/// The number on an item of the activity bar (Source Control's changes, a view's badge).
pub(crate) fn activity_badge(count: usize, cx: &gpui::App) -> Div {
    let t = cx.theme();
    div()
        .debug_selector(|| "activity-badge".into())
        .absolute()
        .top(px(l::ACTIVITY_BADGE_TOP))
        .right(px(l::ACTIVITY_BADGE_RIGHT))
        .h(px(l::ACTIVITY_BADGE_HEIGHT))
        .min_w(px(l::ACTIVITY_BADGE_MIN_WIDTH))
        .px(px(l::ACTIVITY_BADGE_PADDING_X))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(l::ACTIVITY_BADGE_RADIUS))
        .bg(color(t, "activityBarBadge.background"))
        .text_color(color(t, "activityBarBadge.foreground"))
        .text_size(px(l::ACTIVITY_BADGE_FONT))
        .font_weight(FontWeight::SEMIBOLD)
        .child(crate::scm::badge_text(count))
}
