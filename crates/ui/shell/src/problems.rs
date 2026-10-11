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
    cell::{Cell, RefCell},
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

/// The Problems view's state.
#[derive(Default)]
pub struct ProblemsView {
    pub collapsed: HashSet<PathBuf>,
    /// The selected row: a file, or one of its markers.
    pub selected: Option<(PathBuf, Option<usize>)>,
    pub(crate) scroll: UniformListScrollHandle,
    cache: RefCell<Option<ProblemsCache>>,
    /// How often the files' markers were sorted (they are again only when the store's
    /// version changes).
    pub sorts: Cell<u32>,
}

/// A file with problems and its markers in Problems order, hints left out.
#[derive(Debug)]
pub struct ProblemFile {
    pub path: PathBuf,
    pub markers: Vec<Marker>,
}

/// The sorted files, and the rows they make with the current folds, for one version of the
/// diagnostics store.
struct ProblemsCache {
    version: u64,
    files: Rc<Vec<ProblemFile>>,
    /// The folds `rows` were made for; `None` until they are.
    rows_for: Option<HashSet<PathBuf>>,
    rows: Rc<Vec<ProblemRow>>,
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
    /// The sorted files and the rows, from the cache when the diagnostics and the folds are
    /// as they were.
    fn problems_cache(&self) -> (Rc<Vec<ProblemFile>>, Rc<Vec<ProblemRow>>) {
        let Some(store) = self.diagnostics() else {
            return (Rc::default(), Rc::default());
        };
        let view = &self.problems;
        let mut cache = view.cache.borrow_mut();
        let version = store.version();
        if cache.as_ref().is_none_or(|c| c.version != version) {
            view.sorts.set(view.sorts.get() + 1);
            let files = store
                .problem_files()
                .into_iter()
                .map(|(path, markers)| ProblemFile {
                    path: path.to_path_buf(),
                    markers: markers.into_iter().cloned().collect(),
                })
                .collect();
            *cache = Some(ProblemsCache {
                version,
                files: Rc::new(files),
                rows_for: None,
                rows: Rc::default(),
            });
        }
        let c = cache.as_mut().expect("built above");
        if c.rows_for.as_ref() != Some(&view.collapsed) {
            let mut rows = Vec::new();
            for file in c.files.iter() {
                rows.push(ProblemRow::File(file.path.clone()));
                if !view.collapsed.contains(&file.path) {
                    rows.extend(
                        (0..file.markers.len()).map(|i| ProblemRow::Marker(file.path.clone(), i)),
                    );
                }
            }
            c.rows = Rc::new(rows);
            c.rows_for = Some(view.collapsed.clone());
        }
        (c.files.clone(), c.rows.clone())
    }

    /// The Problems tree's rows, collapsed files without their markers.
    pub fn problem_rows(&self) -> Vec<ProblemRow> {
        self.problems_cache().1.to_vec()
    }

    fn problem_marker(&self, path: &Path, index: usize) -> Option<Marker> {
        let (files, _) = self.problems_cache();
        let file = files.iter().find(|f| f.path == path)?;
        file.markers.get(index).cloned()
    }

    /// A `list.*` command on the Problems tree: moves over the rows, Enter opens the problem
    /// or folds the file, left and right fold and unfold a file (left on a problem goes to its
    /// file).
    pub(crate) fn problems_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::ListCommand as C;
        let rows = self.problem_rows();
        let current = self.problems.selected.as_ref().and_then(|(path, marker)| {
            rows.iter().position(|row| match row {
                ProblemRow::File(p) => marker.is_none() && p == path,
                ProblemRow::Marker(p, i) => p == path && *marker == Some(*i),
            })
        });
        let select = |wb: &mut Workbench, ix: usize| {
            wb.problems.selected = Some(match &rows[ix] {
                ProblemRow::File(p) => (p.clone(), None),
                ProblemRow::Marker(p, i) => (p.clone(), Some(*i)),
            });
            wb.problems
                .scroll
                .scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
        };
        match command {
            C::Move(mv) => {
                if let Some(ix) = crate::lists::move_row(current, rows.len(), mv) {
                    select(self, ix);
                }
            }
            C::Select | C::ToggleExpand => {
                if let Some(ix) = current {
                    self.open_problem_row(rows[ix].clone(), false, window, cx);
                }
            }
            C::Expand => {
                if let Some(ProblemRow::File(p)) = current.map(|ix| &rows[ix]) {
                    self.problems.collapsed.remove(p);
                }
            }
            C::Collapse => match current.map(|ix| &rows[ix]) {
                Some(ProblemRow::File(p)) => {
                    self.problems.collapsed.insert(p.clone());
                }
                Some(ProblemRow::Marker(p, _)) => {
                    if let Some(g) = rows.iter().position(|r| *r == ProblemRow::File(p.clone())) {
                        select(self, g);
                    }
                }
                None => {}
            },
            C::CollapseAll => {
                let files: Vec<PathBuf> = rows
                    .iter()
                    .filter_map(|r| match r {
                        ProblemRow::File(p) => Some(p.clone()),
                        ProblemRow::Marker(..) => None,
                    })
                    .collect();
                if let Some((path, Some(_))) = self.problems.selected.clone() {
                    self.problems.selected = Some((path, None));
                }
                self.problems.collapsed.extend(files);
            }
            C::Clear => self.problems.selected = None,
        }
        cx.notify();
    }

    /// A click on a row: a file row toggles, a marker row opens its file at the problem.
    pub fn open_problem_row(
        &mut self,
        row: ProblemRow,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.problems_focus, cx);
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
        let (_, rows) = self.problems_cache();
        let count = rows.len();
        let list = uniform_list(
            "problems",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|ix| Some(wb.render_problem_row(ix, rows.get(ix)?.clone(), cx)))
                        .collect()
                },
            ),
        )
        .track_scroll(&self.problems.scroll)
        .size_full();
        div()
            .id("problems-focus")
            .track_focus(&self.problems_focus)
            .debug_selector(|| "problems-view".into())
            .flex_1()
            .min_h_0()
            .child(list)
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
            .when(selected && self.problems_focused, |d| {
                d.bg(color(t, "list.activeSelectionBackground"))
                    .text_color(color(t, "list.activeSelectionForeground"))
            })
            .when(selected && !self.problems_focused, |d| {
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
                    .problems_cache()
                    .0
                    .iter()
                    .find(|f| f.path == path)
                    .map_or(0, |f| f.markers.len());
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
