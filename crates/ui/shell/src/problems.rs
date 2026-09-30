//! The Problems view (VS Code's markers panel in tree mode): each file with problems, its
//! count, and its errors, warnings and infos with their source, code and position. A click
//! opens the file at the problem (a preview; a double click pins it).
use crate::{
    file_icons::file_icon, folder, globals::ThemeExt, layout as l, theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, UniformListScrollHandle, Window, div, prelude::*, px,
    uniform_list,
};
use nv_icons::{Icon, icon};
use nv_lsp::{Marker, Severity, lsp};
use std::{
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
};

/// The Problems view's state.
#[derive(Default)]
pub struct ProblemsView {
    pub collapsed: HashSet<PathBuf>,
    /// The selected row: a file, or one of its markers.
    pub selected: Option<(PathBuf, Option<usize>)>,
    scroll: UniformListScrollHandle,
}

/// One row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProblemRow {
    File(PathBuf),
    /// The file's `n`-th marker in Problems order.
    Marker(PathBuf, usize),
}

/// `[Ln {0}, Col {1}]` (`MARKERS_PANEL_AT_LINE_COL_NUMBER`): 1-based, the column in UTF-16
/// units like the editor's.
pub fn line_col(range: &lsp::Range) -> String {
    format!(
        "[Ln {}, Col {}]",
        range.start.line + 1,
        range.start.character + 1
    )
}

pub(crate) fn severity_icon(s: Severity) -> (Icon, &'static str) {
    match s {
        Severity::Error => (Icon::Error, "problemsErrorIcon.foreground"),
        Severity::Warning => (Icon::Warning, "problemsWarningIcon.foreground"),
        _ => (Icon::Info, "problemsInfoIcon.foreground"),
    }
}

impl Workbench {
    /// The Problems tree's rows, collapsed files without their markers.
    pub fn problem_rows(&self) -> Vec<ProblemRow> {
        let Some(store) = self.diagnostics() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (path, markers) in store.problem_files() {
            rows.push(ProblemRow::File(path.to_path_buf()));
            if !self.problems.collapsed.contains(path) {
                rows.extend((0..markers.len()).map(|i| ProblemRow::Marker(path.to_path_buf(), i)));
            }
        }
        rows
    }

    fn problem_marker(&self, path: &Path, index: usize) -> Option<&Marker> {
        let store = self.diagnostics()?;
        store
            .markers(path)
            .into_iter()
            .filter(|m| m.severity != Severity::Hint)
            .nth(index)
    }

    /// A click on a row: a file row toggles, a marker row opens its file at the problem.
    pub fn open_problem_row(
        &mut self,
        row: ProblemRow,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match row {
            ProblemRow::File(path) => {
                if !self.problems.collapsed.remove(&path) {
                    self.problems.collapsed.insert(path.clone());
                }
                self.problems.selected = Some((path, None));
                cx.notify();
            }
            ProblemRow::Marker(path, index) => {
                self.problems.selected = Some((path.clone(), Some(index)));
                let Some(range) = self.problem_marker(&path, index).map(|m| m.range) else {
                    return;
                };
                self.reveal_lsp_range(path, range, pin, window, cx);
            }
        }
    }

    pub(crate) fn render_problems(&self, cx: &Context<Self>) -> AnyElement {
        let rows = self.problem_rows();
        uniform_list(
            "problems",
            rows.len(),
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    let rows = wb.problem_rows();
                    range
                        .filter_map(|ix| Some(wb.render_problem_row(ix, rows.get(ix)?.clone(), cx)))
                        .collect()
                },
            ),
        )
        .track_scroll(&self.problems.scroll)
        .debug_selector(|| "problems-view".into())
        .flex_1()
        .into_any_element()
    }

    fn render_problem_row(
        &self,
        ix: usize,
        row: ProblemRow,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let fg = color(t, "foreground");
        let dim = color(t, "descriptionForeground");
        let selected = self.problems.selected.as_ref()
            == Some(&match &row {
                ProblemRow::File(p) => (p.clone(), None),
                ProblemRow::Marker(p, i) => (p.clone(), Some(*i)),
            });
        let click_row = row.clone();
        let base = div()
            .id(("problem-row", ix))
            .debug_selector(move || format!("problem-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .pr(px(10.))
            .flex()
            .items_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(selected, |d| {
                d.bg(color(t, "list.inactiveSelectionBackground"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                wb.open_problem_row(click_row.clone(), ev.click_count() >= 2, window, cx)
            }));
        let faded = |text: String| div().flex_none().ml(px(6.)).opacity(0.7).child(text);
        match row {
            ProblemRow::File(path) => {
                let count = self
                    .diagnostics()
                    .map(|s| {
                        s.markers(&path)
                            .iter()
                            .filter(|m| m.severity != Severity::Hint)
                            .count()
                    })
                    .unwrap_or(0);
                let collapsed = self.problems.collapsed.contains(&path);
                let dir = path
                    .parent()
                    .map(|p| match &self.folder {
                        Some(root) => p
                            .strip_prefix(root)
                            .map(|r| r.display().to_string())
                            .unwrap_or_else(|_| folder::tildify(p)),
                        None => folder::tildify(p),
                    })
                    .unwrap_or_default();
                base.child(
                    div()
                        .flex_none()
                        .w(px(l::TREE_TWISTIE_WIDTH))
                        .mr(px(l::TREE_TWISTIE_PADDING))
                        .flex()
                        .justify_center()
                        .child(icon(
                            if collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            px(16.),
                            fg,
                        )),
                )
                .child(file_icon(&path, 13., fg, cx))
                .child(div().flex_none().child(folder::folder_name(&path)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(6.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(dim)
                        .child(dir),
                )
                .child(
                    div()
                        .debug_selector(move || format!("problem-count-{ix}"))
                        .flex_none()
                        .ml(px(10.))
                        .min_w(px(l::BADGE_MIN_WIDTH))
                        .h(px(l::BADGE_HEIGHT))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(l::BADGE_HEIGHT / 2.))
                        .bg(color(t, "badge.background"))
                        .text_color(color(t, "badge.foreground"))
                        .text_size(px(11.))
                        .child(count.to_string()),
                )
            }
            ProblemRow::Marker(path, index) => {
                let Some(m) = self.problem_marker(&path, index) else {
                    return base;
                };
                let (i, key) = severity_icon(m.severity);
                // The first line of the message (the row shows one line).
                let message = m.message.lines().next().unwrap_or("").to_string();
                let source = match (&m.source, &m.code) {
                    (Some(s), Some(c)) => Some(format!("{s}({c})")),
                    (Some(s), None) => Some(s.clone()),
                    (None, Some(c)) => Some(format!("({c})")),
                    (None, None) => None,
                };
                base.child(div().flex_none().w(px(l::TREE_INDENT
                    + l::TREE_TWISTIE_WIDTH
                    + l::TREE_TWISTIE_PADDING)))
                    .child(
                        div()
                            .flex_none()
                            .h(px(l::LIST_ROW_HEIGHT))
                            .mx(px(6.))
                            .flex()
                            .items_center()
                            .child(icon(i, px(16.), color(t, key))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex_shrink(1.)
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(message),
                            )
                            .children(source.map(faded))
                            .child(faded(line_col(&m.range))),
                    )
            }
        }
    }
}
