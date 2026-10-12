//! The Problems view's filter box and commands (VS Code's `MarkersView` filter widget,
//! `MarkersFilters` and the `problems.action.*` / `workbench.actions.workbench.panel.markers.view.*`
//! commands, workbench bundle ~16509000 and ~16561000).
//!
//! The filter box and its menu's toggles live in [`crate::problems::ProblemsFilter`]; the
//! rows that pass them are worked out once per change by `problems_cache`, with one compiled
//! matcher per text.
use crate::{
    commands::register_on_workbench,
    context_menus::{
        MenuRequest, MenuTarget, PROBLEMS_FILTER_MENU, PROBLEMS_PANEL_CONTEXT, Restore,
    },
    globals::{AppHandler, ThemeExt},
    layout as l,
    output_view::input_style,
    panel::PanelView,
    problems::ProblemRow,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{AnyElement, Context, Entity, Focusable, Subscription, Window, div, prelude::*, px};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_widgets::{TextInput, TextInputEvent};

pub mod strings {
    /// The filter box's placeholder (nls 19930).
    pub const PLACEHOLDER: &str = "Filter (e.g. text, **/*.ts, !**/node_modules/**, @source:ts)";
    /// `Showing {0} of {1}` (nls 19920), the box's badge while the filter hides problems.
    pub fn showing(shown: usize, total: usize) -> String {
        format!("Showing {shown} of {total}")
    }
}

/// The view's id (`Vs.MARKERS_VIEW_ID`), the value of `focusedView` while it has the focus.
pub const MARKERS_VIEW_ID: &str = "workbench.panel.markers.view";

pub const CLEAR_FILTER_TEXT: &str = "problems.action.clearFilterText";
pub const FOCUS_FILTER: &str = "problems.action.focusFilter";
pub const FOCUS_PROBLEMS_FROM_FILTER: &str = "problems.action.focusProblemsFromFilter";
pub const COPY: &str = "problems.action.copy";
pub const COPY_MESSAGE: &str = "problems.action.copyMessage";
pub const COPY_RELATED_MESSAGE: &str = "problems.action.copyRelatedInformationMessage";
pub const OPEN: &str = "problems.action.open";
pub const OPEN_TO_SIDE: &str = "problems.action.openToSide";
pub const SHOW_QUICK_FIXES: &str = "problems.action.showQuickFixes";
pub const SHOW_MULTILINE: &str = "problems.action.showMultilineMessage";
pub const SHOW_SINGLELINE: &str = "problems.action.showSinglelineMessage";
pub const FOCUS_PROBLEMS: &str = "workbench.action.problems.focus";
pub const COLLAPSE_ALL: &str =
    "workbench.actions.treeView.workbench.panel.markers.view.collapseAll";
pub const TOGGLE_ERRORS: &str = "workbench.actions.workbench.panel.markers.view.toggleErrors";
pub const TOGGLE_WARNINGS: &str = "workbench.actions.workbench.panel.markers.view.toggleWarnings";
pub const TOGGLE_INFOS: &str = "workbench.actions.workbench.panel.markers.view.toggleInfos";
pub const TOGGLE_ACTIVE_FILE: &str =
    "workbench.actions.workbench.panel.markers.view.toggleActiveFile";
pub const TOGGLE_EXCLUDED_FILES: &str =
    "workbench.actions.workbench.panel.markers.view.toggleExcludedFiles";

/// The context keys the view sets (see [`Workbench::write_problems_context`]).
pub const PROBLEMS_CONTEXT_KEYS: [&str; 12] = [
    "problemsViewMode",
    "problemsVisibility",
    "problemFocus",
    "problemsFilterFocus",
    "relatedInformationFocus",
    "problems.filter.errors",
    "problems.filter.warnings",
    "problems.filter.info",
    "problems.filter.activeFile",
    "problems.filter.excludedFiles",
    "focusedView",
    "view.workbench.panel.markers.view.visible",
];

/// The filter text input and whether it has the focus.
pub struct ProblemsFilterBox {
    input: Entity<TextInput>,
    pub(crate) focused: bool,
    _subscriptions: Vec<Subscription>,
}

impl ProblemsFilterBox {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> ProblemsFilterBox {
        let style = input_style(cx);
        let input = cx.new(|cx| TextInput::new(strings::PLACEHOLDER, style, cx));
        let changed = cx.subscribe(&input, |wb, input, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                let text = input.read(cx).text();
                if wb.problems.filter.text != text {
                    wb.problems.filter.text = text.to_string();
                    cx.notify();
                }
            }
        });
        let handle = input.focus_handle(cx);
        let focus_in = cx.on_focus_in(&handle, window, |wb: &mut Workbench, _, cx| {
            wb.problems_filter_box.focused = true;
            cx.notify();
        });
        let focus_out = cx.on_focus_out(&handle, window, |wb: &mut Workbench, _, _, cx| {
            wb.problems_filter_box.focused = false;
            cx.notify();
        });
        ProblemsFilterBox {
            input,
            focused: false,
            _subscriptions: vec![changed, focus_in, focus_out],
        }
    }
}

impl Workbench {
    /// The filter box's text (for tests).
    pub fn problem_filter_text(&self) -> &str {
        &self.problems.filter.text
    }

    /// The box showing `text`, and the list following it.
    pub fn set_problem_filter_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let input = self.problems_filter_box.input.clone();
        input.update(cx, |i, cx| i.set_text(text.to_string(), cx));
        self.problems.filter.text = text.to_string();
        cx.notify();
    }

    /// The input of the filter box (for tests: typing goes through it).
    #[doc(hidden)]
    pub fn problem_filter_input_for_test(&self) -> Entity<TextInput> {
        self.problems_filter_box.input.clone()
    }

    /// `clearFilters`: no text, errors, warnings and infos shown, excluded files not hidden.
    /// ("Show Active File Only" stays, as in VS Code.)
    pub fn clear_problem_filters(&mut self, cx: &mut Context<Self>) {
        self.set_problem_filter_text("", cx);
        let f = &mut self.problems.filter;
        f.excluded_files = false;
        f.errors = true;
        f.warnings = true;
        f.infos = true;
        cx.notify();
    }

    /// `files.exclude` (or the workspace folder) may have changed: the matcher is compiled
    /// again the next time the rows are needed.
    pub(crate) fn problems_settings_changed(&mut self) {
        self.problems.settings_gen += 1;
    }

    /// `focusFilter` (Cmd+F in the view): the filter box takes the focus.
    pub fn focus_problem_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.problems_filter_box.input.focus_handle(cx);
        window.focus(&handle, cx);
        self.problems_filter_box
            .input
            .update(cx, |i, cx| i.select_all(cx));
    }

    /// `workbench.action.problems.focus`: the panel shows the Problems view and it has the
    /// focus.
    pub fn focus_problems_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_view = PanelView::Problems;
        self.show_panel(window, cx);
        self.focus_problems_list(window, cx);
    }

    /// The tree has the focus, or the panel when there is no tree (`MarkersView.focus`).
    fn focus_problems_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.problems_cache().rows.is_empty() {
            let panel = self.panel_focus.clone();
            window.focus(&panel, cx);
        } else {
            let list = self.problems_focus.clone();
            window.focus(&list, cx);
        }
        cx.notify();
    }

    /// The markers a copy takes: the selected one, else every marker that shows
    /// (`getSelectedMarkers`).
    fn selected_problem_markers(&self) -> Vec<nv_lsp::Marker> {
        let snapshot = self.problems_cache();
        match &self.problems.selected {
            Some((path, Some(index))) => snapshot
                .files
                .iter()
                .find(|f| f.path == *path)
                .and_then(|f| f.markers.get(*index).cloned())
                .into_iter()
                .collect(),
            Some((path, None)) => snapshot
                .visible_file(path)
                .map(|v| {
                    let file = &snapshot.files[v.file];
                    v.markers
                        .iter()
                        .map(|m| file.markers[m.index].clone())
                        .collect()
                })
                .unwrap_or_default(),
            None => snapshot
                .visible
                .iter()
                .flat_map(|v| {
                    let file = &snapshot.files[v.file];
                    v.markers.iter().map(|m| file.markers[m.index].clone())
                })
                .collect(),
        }
    }

    /// `problems.action.copy`: `[${markers}]`, each marker as its JSON, joined by commas.
    pub fn copy_problems(&mut self, cx: &mut Context<Self>) {
        let markers = self.selected_problem_markers();
        if markers.is_empty() {
            return;
        }
        let json: Vec<String> = markers.iter().map(nv_lsp::Marker::to_json).collect();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!(
            "[{}]",
            json.join(",")
        )));
    }

    /// `problems.action.copyMessage`: the messages, one per line.
    pub fn copy_problem_messages(&mut self, cx: &mut Context<Self>) {
        let markers = self.selected_problem_markers();
        if markers.is_empty() {
            return;
        }
        let messages: Vec<&str> = markers.iter().map(|m| m.message.as_str()).collect();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(messages.join("\n")));
    }

    /// The selected row is a marker (`problemFocus`).
    fn problem_marker_selected(&self) -> bool {
        matches!(self.problems.selected, Some((_, Some(_))))
    }

    /// `problems.action.open`: the problem opens in the editor.
    pub fn open_selected_problem(
        &mut self,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((path, Some(index))) = self.problems.selected.clone() {
            self.open_problem_row(ProblemRow::Marker(path, index), pin, window, cx);
        }
    }

    /// `problems.action.openToSide`: the problem opens in the group to the right of the
    /// active one (a new one when there is none).
    pub fn open_selected_problem_to_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, Some(index))) = self.problems.selected.clone() else {
            return;
        };
        let Some(range) = self.problem_marker_range(&path, index) else {
            return;
        };
        let side = self.groups.active_index() + 1;
        self.groups.focus_group(side);
        self.reveal_lsp_range(path.clone(), range, true, window, cx);
        if let Some(doc) = self.doc_for_path(&path)
            && let Some(from) =
                (0..self.groups.len()).find(|&g| self.groups.groups()[g].contains(doc))
            && from != side
        {
            self.groups.move_to_group(doc, from, side, None);
            self.focus_active_editor(window, cx);
        }
        cx.notify();
    }

    fn problem_marker_range(
        &self,
        path: &std::path::Path,
        index: usize,
    ) -> Option<nv_lsp::lsp::Range> {
        let snapshot = self.problems_cache();
        let file = snapshot.files.iter().find(|f| f.path == path)?;
        file.markers.get(index).map(|m| m.range)
    }

    /// `problems.action.showQuickFixes`: the problem opens in the editor with its quick
    /// fixes.
    pub fn show_selected_problem_fixes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, Some(index))) = self.problems.selected.clone()
            && let Some(range) = self.problem_marker_range(&path, index)
        {
            self.reveal_lsp_range(path, range, true, window, cx);
            self.quick_fix(window, cx);
        }
    }

    /// `problems.autoReveal`: when the active editor changes, the view expands its file and
    /// scrolls to it (without selecting it); a selected problem of that file stays in view.
    pub(crate) fn problems_auto_reveal(&mut self, path: &std::path::Path) {
        let on = self
            .settings
            .value("problems.autoReveal")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !on || self.problems.filter.active_file {
            return;
        }
        let snapshot = self.problems_cache();
        if snapshot.visible_file(path).is_none() {
            return;
        }
        let selected_here = self
            .problems
            .selected
            .as_ref()
            .is_some_and(|(p, m)| p == path && m.is_some());
        if !(selected_here && !self.problems.collapsed.contains(path)) {
            self.problems.collapsed.remove(path);
        }
        let rows = self.problems_cache().rows;
        let target = if selected_here {
            rows.iter()
                .position(|r| match (r, &self.problems.selected) {
                    (ProblemRow::Marker(p, i), Some((sp, Some(si)))) => p == sp && i == si,
                    _ => false,
                })
        } else {
            rows.iter()
                .position(|r| matches!(r, ProblemRow::File(p) if p == path))
        };
        if let Some(ix) = target {
            self.problems.scroll.scroll_to_item(
                ix,
                if selected_here {
                    gpui::ScrollStrategy::Nearest
                } else {
                    gpui::ScrollStrategy::Top
                },
            );
        }
    }

    /// The keys the view sets: its filter's toggles, and what has the focus.
    pub(crate) fn write_problems_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        let f = &self.problems.filter;
        let focused = self.panel_visible && self.problems_focused;
        let filter_focused = self.panel_visible && self.problems_filter_box.focused;
        ctx.set("problemsViewMode", "tree");
        // `view.${id}.visible`: the view is shown (the palette's multi-line rows need it).
        ctx.set_bool(
            "view.workbench.panel.markers.view.visible",
            self.panel_visible && self.panel_view == PanelView::Problems,
        );
        ctx.set_bool(
            "problemsVisibility",
            self.panel_visible
                && self.panel_view == PanelView::Problems
                && self.problem_filter_stats().1 > 0,
        );
        ctx.set_bool("problemFocus", focused && self.problem_marker_selected());
        ctx.set_bool("problemsFilterFocus", filter_focused);
        ctx.set_bool("relatedInformationFocus", false);
        ctx.set_bool("problems.filter.errors", f.errors);
        ctx.set_bool("problems.filter.warnings", f.warnings);
        ctx.set_bool("problems.filter.info", f.infos);
        ctx.set_bool("problems.filter.activeFile", f.active_file);
        ctx.set_bool("problems.filter.excludedFiles", f.excluded_files);
        ctx.set(
            "focusedView",
            if focused || filter_focused {
                MARKERS_VIEW_ID
            } else {
                ""
            },
        );
    }

    /// The title bar's filter box, its menu button and Collapse All.
    pub(crate) fn render_problems_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        let (total, shown) = self.problem_filter_stats();
        let badge = (total > 0 && shown != total).then(|| strings::showing(shown, total));
        let filtering = self.problems.filter.is_filtering();
        let fg = color(t, "icon.foreground");
        vec![
            div()
                .debug_selector(|| "problems-filter".into())
                .flex_none()
                .w(px(l::OUTPUT_FILTER_WIDTH))
                .h(px(l::TOOLBAR_BUTTON))
                .mr(px(4.))
                .pl(px(4.))
                .flex()
                .items_center()
                .border_1()
                .border_color(color(t, "input.border"))
                .bg(color(t, "input.background"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.problems_filter_box.input.clone()),
                )
                .children(badge.map(|text| {
                    div()
                        .debug_selector(|| "problems-filter-badge".into())
                        .flex_none()
                        .mx(px(4.))
                        .text_size(px(11.))
                        .text_color(color(t, "descriptionForeground"))
                        .child(text)
                }))
                .child(
                    div()
                        .id("problems-filter-menu")
                        .debug_selector(|| "problems-filter-menu".into())
                        .relative()
                        .flex_none()
                        .size(px(l::TOOLBAR_BUTTON - 2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(filtering, |d| {
                            d.bg(color(t, "inputOption.activeBackground"))
                        })
                        .child(icon(Icon::Filter, px(16.), fg))
                        .child(self.track_bounds("problems-filter-menu", 0))
                        .on_click(cx.listener(|wb, ev: &gpui::ClickEvent, window, cx| {
                            let anchor = wb.button_anchor("problems-filter-menu", 0, ev.position());
                            wb.show_problems_filter_menu(anchor, window, cx)
                        })),
                )
                .into_any_element(),
            crate::panel::panel_action(
                "problems-collapse-all",
                Icon::CollapseAll,
                Some(COLLAPSE_ALL),
                cx,
            )
            .into_any_element(),
        ]
    }

    pub(crate) fn show_problems_filter_menu(
        &mut self,
        anchor: nv_widgets::context_menu::Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut keys = self.overflow_keys();
        self.write_problems_context(&mut keys);
        self.show_context_menu(
            MenuRequest {
                menu: PROBLEMS_FILTER_MENU,
                keys,
                args: nv_command::Args::none(),
                anchor,
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Panel,
            },
            window,
            cx,
        );
    }

    /// A right click on a row: it is selected and the Problems context menu (Copy, Copy
    /// Message) opens at the pointer.
    pub(crate) fn show_problem_context_menu(
        &mut self,
        row: ProblemRow,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.problems.selected = Some(match row {
            ProblemRow::File(p) => (p, None),
            ProblemRow::Marker(p, i) => (p, Some(i)),
        });
        window.focus(&self.problems_focus.clone(), cx);
        // The keys are those of a focused view: the click has just focused it.
        let mut keys = self.overflow_keys();
        self.write_problems_context(&mut keys);
        keys.set_bool("problemsVisibility", true);
        keys.set_bool("problemFocus", self.problem_marker_selected());
        keys.set("focusedView", MARKERS_VIEW_ID);
        self.show_context_menu(
            MenuRequest {
                menu: PROBLEMS_PANEL_CONTEXT,
                keys,
                args: nv_command::Args::none(),
                anchor: crate::context_menus::pointer_anchor(position),
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Panel,
            },
            window,
            cx,
        );
        cx.notify();
    }
}

pub fn register_problems_commands(reg: &mut Registry<AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let mut add =
        |id: &'static str, title: &'static str, category: Option<&'static str>, f: Run| {
            register_on_workbench(reg, id, title, category, f);
        };
    add(
        CLEAR_FILTER_TEXT,
        "Clear filters text",
        Some("Problems"),
        |wb, _, cx| wb.set_problem_filter_text("", cx),
    );
    add(
        FOCUS_FILTER,
        "Focus problems filter",
        None,
        |wb, window, cx| wb.focus_problem_filter(window, cx),
    );
    add(
        FOCUS_PROBLEMS_FROM_FILTER,
        "Focus problems view",
        None,
        |wb, window, cx| wb.focus_problems_list(window, cx),
    );
    add(
        FOCUS_PROBLEMS,
        "Focus Problems (Errors, Warnings, Infos)",
        Some("View"),
        |wb, window, cx| wb.focus_problems_view(window, cx),
    );
    add(COPY, "Copy", None, |wb, _, cx| wb.copy_problems(cx));
    add(COPY_MESSAGE, "Copy Message", None, |wb, _, cx| {
        wb.copy_problem_messages(cx)
    });
    add(COPY_RELATED_MESSAGE, "Copy Message", None, |_, _, _| {
        // The view lists no related information rows yet, so none can have the focus.
    });
    add(OPEN, "Open", None, |wb, window, cx| {
        wb.open_selected_problem(true, window, cx)
    });
    add(OPEN_TO_SIDE, "Open to the Side", None, |wb, window, cx| {
        wb.open_selected_problem_to_side(window, cx)
    });
    add(SHOW_QUICK_FIXES, "Show Fixes", None, |wb, window, cx| {
        wb.show_selected_problem_fixes(window, cx)
    });
    add(
        SHOW_MULTILINE,
        "Show message in multiple lines",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.multiline = true;
            cx.notify();
        },
    );
    add(
        SHOW_SINGLELINE,
        "Show message in single line",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.multiline = false;
            cx.notify();
        },
    );
    add(COLLAPSE_ALL, "Collapse All", None, |wb, window, cx| {
        wb.problems_list_command(crate::lists::ListCommand::CollapseAll, window, cx)
    });
    add(
        TOGGLE_ERRORS,
        "Show Errors",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.filter.errors = !wb.problems.filter.errors;
            cx.notify();
        },
    );
    add(
        TOGGLE_WARNINGS,
        "Show Warnings",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.filter.warnings = !wb.problems.filter.warnings;
            cx.notify();
        },
    );
    add(TOGGLE_INFOS, "Show Infos", Some("Problems"), |wb, _, cx| {
        wb.problems.filter.infos = !wb.problems.filter.infos;
        cx.notify();
    });
    add(
        TOGGLE_ACTIVE_FILE,
        "Show Active File Only",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.filter.active_file = !wb.problems.filter.active_file;
            cx.notify();
        },
    );
    add(
        TOGGLE_EXCLUDED_FILES,
        "Show Excluded Files",
        Some("Problems"),
        |wb, _, cx| {
            wb.problems.filter.excluded_files = !wb.problems.filter.excluded_files;
            cx.notify();
        },
    );
}
