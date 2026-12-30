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
use nv_workspace::markers_filter::{MarkerRef, MarkersFilter, Sev, Visibility};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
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
    /// The filter box's text and the toggles of its menu (`MarkersFilters`).
    pub filter: ProblemsFilter,
    /// The matcher compiled for the filter text and toggles it was made for: one per text,
    /// not one per marker or per keystroke's frame.
    compiled: RefCell<Option<(FilterKey, Rc<MarkersFilter>)>>,
    /// How often a matcher was compiled.
    pub compiles: Cell<u32>,
    /// Bumped when `files.exclude` may have changed: the matcher is compiled again.
    pub(crate) settings_gen: u64,
    /// How often the visible markers were worked out (not on every frame).
    pub filterings: Cell<u32>,
    /// "Show message in multiple lines" (the rows are one line each so far).
    pub multiline: bool,
}

/// The filter box's text and the menu's toggles. Everything shows by default, and excluded
/// files too (`excludedFiles` is whether `files.exclude` hides files).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemsFilter {
    pub text: String,
    pub errors: bool,
    pub warnings: bool,
    pub infos: bool,
    /// Only the active editor's file.
    pub active_file: bool,
    /// `files.exclude` applies.
    pub excluded_files: bool,
}

impl Default for ProblemsFilter {
    fn default() -> Self {
        ProblemsFilter {
            text: String::new(),
            errors: true,
            warnings: true,
            infos: true,
            active_file: false,
            excluded_files: false,
        }
    }
}

impl ProblemsFilter {
    /// Whether any filter narrows the list (the filter button shows it).
    pub fn is_filtering(&self) -> bool {
        !self.errors || !self.warnings || !self.infos || self.excluded_files || self.active_file
    }
}

/// What a compiled matcher was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FilterKey {
    text: String,
    errors: bool,
    warnings: bool,
    infos: bool,
    excluded_files: bool,
    root: Option<PathBuf>,
    settings_gen: u64,
}

impl FilterKey {
    fn new(f: &ProblemsFilter, root: Option<&Path>, settings_gen: u64) -> FilterKey {
        FilterKey {
            text: f.text.clone(),
            errors: f.errors,
            warnings: f.warnings,
            infos: f.infos,
            excluded_files: f.excluded_files,
            root: root.map(Path::to_path_buf),
            settings_gen,
        }
    }

    /// Whether `f` is what this key was made for, without making a key.
    fn matches(&self, f: &ProblemsFilter, root: Option<&Path>, settings_gen: u64) -> bool {
        self.text == f.text
            && self.errors == f.errors
            && self.warnings == f.warnings
            && self.infos == f.infos
            && self.excluded_files == f.excluded_files
            && self.root.as_deref() == root
            && self.settings_gen == settings_gen
    }
}

/// What the visible markers were worked out for: the matcher's key and, under "Show Active
/// File Only", the active file.
#[derive(Clone, Debug)]
struct VisibleKey {
    filter: FilterKey,
    active: Option<PathBuf>,
}

impl VisibleKey {
    fn matches(
        &self,
        f: &ProblemsFilter,
        root: Option<&Path>,
        settings_gen: u64,
        active: Option<&Path>,
    ) -> bool {
        self.filter.matches(f, root, settings_gen)
            && self.active.as_deref() == f.active_file.then_some(active).flatten()
    }
}

/// A file that passes the filter, and the markers of it that do.
#[derive(Debug)]
pub struct VisibleFile {
    /// Index into the sorted files.
    pub file: usize,
    /// Where the filter matched the file's name.
    pub name_ranges: Vec<Range<usize>>,
    pub markers: Vec<VisibleMarker>,
}

/// A marker that passes the filter.
#[derive(Debug)]
pub struct VisibleMarker {
    /// Index into the file's markers (all of them).
    pub index: usize,
    /// Where the filter matched the first line of the message.
    pub ranges: Vec<Range<usize>>,
}

/// The sorted files, which of them and their markers pass the filter, and the rows.
#[derive(Clone)]
pub(crate) struct ProblemsSnapshot {
    pub files: Rc<Vec<ProblemFile>>,
    pub visible: Rc<Vec<VisibleFile>>,
    pub rows: Rc<Vec<ProblemRow>>,
    /// Where each file is in `files` and in `visible`: a row finds its file in one lookup,
    /// not a scan of the list.
    files_at: Rc<HashMap<PathBuf, usize>>,
    visible_at: Rc<HashMap<PathBuf, usize>>,
    /// The problems there are, and the ones that pass the filter.
    pub total: usize,
    pub shown: usize,
}

impl ProblemsSnapshot {
    fn empty() -> ProblemsSnapshot {
        ProblemsSnapshot {
            files: Rc::default(),
            visible: Rc::default(),
            rows: Rc::default(),
            files_at: Rc::default(),
            visible_at: Rc::default(),
            total: 0,
            shown: 0,
        }
    }

    pub(crate) fn visible_file(&self, path: &Path) -> Option<&VisibleFile> {
        self.visible.get(*self.visible_at.get(path)?)
    }

    /// The `index`th marker of `path`'s file, borrowed.
    pub(crate) fn marker(&self, path: &Path, index: usize) -> Option<&Marker> {
        self.files
            .get(*self.files_at.get(path)?)?
            .markers
            .get(index)
    }

    /// Where the filter matched the first line of that marker's message.
    pub(crate) fn marker_ranges(&self, path: &Path, index: usize) -> Option<&Vec<Range<usize>>> {
        let markers = &self.visible_file(path)?.markers;
        let at = markers.binary_search_by_key(&index, |m| m.index).ok()?;
        Some(&markers[at].ranges)
    }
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
    total: usize,
    /// What `visible` was worked out for; `None` until it is.
    visible_for: Option<VisibleKey>,
    visible: Rc<Vec<VisibleFile>>,
    files_at: Rc<HashMap<PathBuf, usize>>,
    visible_at: Rc<HashMap<PathBuf, usize>>,
    shown: usize,
    /// Bumped each time `visible` is.
    visible_gen: u64,
    /// The folds and `visible` `rows` were made for; `None` until they are.
    rows_for: Option<(HashSet<PathBuf>, u64)>,
    rows: Rc<Vec<ProblemRow>>,
}

pub mod strings {
    /// `MARKERS_PANEL_NO_PROBLEMS_BUILT` (nls 19941).
    pub const NO_PROBLEMS: &str = "No problems have been detected in the workspace.";
    /// `MARKERS_PANEL_NO_PROBLEMS_ACTIVE_FILE_BUILT` (nls 19940).
    pub const NO_PROBLEMS_ACTIVE_FILE: &str = "No problems have been detected in the current file.";
    /// `MARKERS_PANEL_NO_PROBLEMS_FILTERS` (nls 19942).
    pub const NO_RESULTS: &str = "No results found with provided filter criteria.";
    /// The link after it (nls 19917).
    pub const CLEAR_FILTERS: &str = "Clear Filters";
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

fn severity_of(s: Severity) -> Sev {
    match s {
        Severity::Error => Sev::Error,
        Severity::Warning => Sev::Warning,
        _ => Sev::Info,
    }
}

/// The files and markers that pass `filter` (a file only with a marker that does), and how
/// many markers that is. Under "Show Active File Only" (`active_only`) a file shows only if
/// it is `active`. Only indexes and match ranges are made, no marker is copied.
fn filter_files(
    files: &[ProblemFile],
    filter: &MarkersFilter,
    active_only: bool,
    active: Option<&Path>,
) -> (Vec<VisibleFile>, usize) {
    let mut visible = Vec::new();
    let mut shown = 0;
    for (file, f) in files.iter().enumerate() {
        if active_only && active != Some(f.path.as_path()) {
            continue;
        }
        let name = f.path.file_name().map(|n| n.to_string_lossy());
        let verdict = filter.filter_resource(&f.path, name.as_deref().unwrap_or(""));
        if verdict.visibility == Visibility::Hidden {
            continue;
        }
        let markers: Vec<VisibleMarker> = f
            .markers
            .iter()
            .enumerate()
            .filter_map(|(index, m)| {
                let v = filter.filter_marker(
                    &MarkerRef {
                        severity: severity_of(m.severity),
                        message: &m.message,
                        source: m.source.as_deref(),
                        code: m.code.as_deref(),
                    },
                    verdict.visibility,
                );
                v.shown().then(|| VisibleMarker {
                    index,
                    ranges: v.line_matches.into_iter().next().unwrap_or_default(),
                })
            })
            .collect();
        if markers.is_empty() {
            continue;
        }
        shown += markers.len();
        visible.push(VisibleFile {
            file,
            name_ranges: verdict.name_matches,
            markers,
        });
    }
    (visible, shown)
}

impl Workbench {
    /// The sorted files, the markers that pass the filter and the rows, from the cache when
    /// the diagnostics, the filter and the folds are as they were. Nothing here allocates
    /// while they are.
    pub(crate) fn problems_cache(&self) -> ProblemsSnapshot {
        let Some(store) = self.diagnostics() else {
            return ProblemsSnapshot::empty();
        };
        let view = &self.problems;
        let mut cache = view.cache.borrow_mut();
        let version = store.version();
        if cache.as_ref().is_none_or(|c| c.version != version) {
            view.sorts.set(view.sorts.get() + 1);
            let files: Vec<ProblemFile> = store
                .problem_files()
                .into_iter()
                .map(|(path, markers)| ProblemFile {
                    path: path.to_path_buf(),
                    markers: markers.into_iter().cloned().collect(),
                })
                .collect();
            let files_at = files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.path.clone(), i))
                .collect();
            *cache = Some(ProblemsCache {
                version,
                total: files.iter().map(|f| f.markers.len()).sum(),
                files: Rc::new(files),
                files_at: Rc::new(files_at),
                visible_at: Rc::default(),
                visible_for: None,
                visible: Rc::default(),
                shown: 0,
                visible_gen: 0,
                rows_for: None,
                rows: Rc::default(),
            });
        }
        let c = cache.as_mut().expect("built above");
        let root = self.folder.as_deref();
        let active = self.active_document().and_then(|d| d.path.as_deref());
        if c.visible_for
            .as_ref()
            .is_none_or(|k| !k.matches(&view.filter, root, view.settings_gen, active))
        {
            view.filterings.set(view.filterings.get() + 1);
            let filter = self.problems_matcher();
            let (visible, shown) = filter_files(&c.files, &filter, view.filter.active_file, active);
            c.visible_at = Rc::new(
                visible
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (c.files[v.file].path.clone(), i))
                    .collect(),
            );
            c.visible = Rc::new(visible);
            c.shown = shown;
            c.visible_gen += 1;
            c.visible_for = Some(VisibleKey {
                filter: FilterKey::new(&view.filter, root, view.settings_gen),
                active: view
                    .filter
                    .active_file
                    .then(|| active.map(Path::to_path_buf))
                    .flatten(),
            });
            c.rows_for = None;
        }
        if c.rows_for.as_ref().is_none_or(|(folds, generation)| {
            *generation != c.visible_gen || *folds != view.collapsed
        }) {
            let mut rows = Vec::new();
            for v in c.visible.iter() {
                let path = &c.files[v.file].path;
                rows.push(ProblemRow::File(path.clone()));
                if !view.collapsed.contains(path) {
                    rows.extend(
                        v.markers
                            .iter()
                            .map(|m| ProblemRow::Marker(path.clone(), m.index)),
                    );
                }
            }
            c.rows = Rc::new(rows);
            c.rows_for = Some((view.collapsed.clone(), c.visible_gen));
        }
        ProblemsSnapshot {
            files: c.files.clone(),
            visible: c.visible.clone(),
            rows: c.rows.clone(),
            files_at: c.files_at.clone(),
            visible_at: c.visible_at.clone(),
            total: c.total,
            shown: c.shown,
        }
    }

    /// The matcher for the filter box's text and toggles: compiled once per text (not per
    /// keystroke's frame, marker or file).
    fn problems_matcher(&self) -> Rc<MarkersFilter> {
        let view = &self.problems;
        let root = self.folder.as_deref();
        let mut compiled = view.compiled.borrow_mut();
        if let Some((key, filter)) = compiled.as_ref()
            && key.matches(&view.filter, root, view.settings_gen)
        {
            return filter.clone();
        }
        view.compiles.set(view.compiles.get() + 1);
        let f = &view.filter;
        let exclude = if f.excluded_files {
            self.settings.settings().files.exclude.clone()
        } else {
            Vec::new()
        };
        let filter = Rc::new(MarkersFilter::parse(
            &f.text, &exclude, root, f.warnings, f.errors, f.infos,
        ));
        *compiled = Some((FilterKey::new(f, root, view.settings_gen), filter.clone()));
        filter
    }

    /// The problems there are and the ones that pass the filter.
    pub fn problem_filter_stats(&self) -> (usize, usize) {
        let snapshot = self.problems_cache();
        (snapshot.total, snapshot.shown)
    }

    /// The Problems tree's rows, collapsed files without their markers.
    pub fn problem_rows(&self) -> Vec<ProblemRow> {
        self.problems_cache().rows.to_vec()
    }

    /// What a row finds for a file and a marker: the markers of the file that show, and the
    /// marker's message, from the snapshot's lookups (a test hook).
    #[doc(hidden)]
    pub fn problem_lookup_for_test(&self, path: &Path, index: usize) -> (usize, Option<String>) {
        let snapshot = self.problems_cache();
        (
            snapshot.visible_file(path).map_or(0, |v| v.markers.len()),
            snapshot.marker(path, index).map(|m| m.message.clone()),
        )
    }

    fn problem_marker(&self, path: &Path, index: usize) -> Option<Marker> {
        let snapshot = self.problems_cache();
        let file = snapshot.files.iter().find(|f| f.path == path)?;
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
        let snapshot = self.problems_cache();
        if snapshot.rows.is_empty() {
            return self.render_problems_message(&snapshot, cx);
        }
        let rows = snapshot.rows;
        let count = rows.len();
        let list = uniform_list(
            "problems",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|ix| {
                            Some(crate::parts::list_item(wb.render_problem_row(
                                ix,
                                rows.get(ix)?.clone(),
                                cx,
                            )))
                        })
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

    /// `text` with the filter's matches bold in `list.highlightForeground`.
    fn highlighted(&self, text: String, ranges: &[Range<usize>], cx: &Context<Self>) -> AnyElement {
        if ranges.is_empty() {
            return text.into_any_element();
        }
        let style = gpui::HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            color: Some(color(cx.theme(), "list.highlightForeground")),
            ..gpui::HighlightStyle::default()
        };
        gpui::StyledText::new(text)
            .with_highlights(ranges.iter().map(|r| (r.clone(), style)))
            .into_any_element()
    }

    /// What the view says when no problem shows (`renderMessage`): there are none, none in
    /// the active file, or the filter hides them all, with a link that clears the filters.
    fn render_problems_message(
        &self,
        snapshot: &ProblemsSnapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let active = self.active_document().and_then(|d| d.path.as_deref());
        let filtered = if self.problems.filter.active_file {
            active.is_some_and(|a| snapshot.files.iter().any(|f| f.path == a))
        } else {
            snapshot.total > 0
        };
        let body = div()
            .debug_selector(|| "problems-message".into())
            .flex_1()
            .min_h_0()
            .pl(px(l::PANEL_MESSAGE_PADDING))
            .line_height(px(l::LIST_ROW_HEIGHT))
            .text_color(color(t, "foreground"));
        if filtered {
            body.flex()
                .child(strings::NO_RESULTS)
                .child(
                    div()
                        .id("problems-clear-filters")
                        .debug_selector(|| "problems-clear-filters".into())
                        .ml(px(4.))
                        .cursor_pointer()
                        .text_color(color(t, "textLink.foreground"))
                        .hover(|d| d.text_color(color(t, "textLink.activeForeground")))
                        .child(strings::CLEAR_FILTERS)
                        .on_click(cx.listener(|wb, _, _, cx| wb.clear_problem_filters(cx))),
                )
                .child(".")
                .into_any_element()
        } else if self.problems.filter.active_file {
            body.child(strings::NO_PROBLEMS_ACTIVE_FILE)
                .into_any_element()
        } else {
            body.child(strings::NO_PROBLEMS).into_any_element()
        }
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
        let menu_row = row.clone();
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
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |wb, ev: &gpui::MouseDownEvent, window, cx| {
                    wb.show_problem_context_menu(menu_row.clone(), ev.position, window, cx);
                    cx.stop_propagation();
                }),
            );
        let faded = |text: String| div().flex_none().ml(px(6.)).opacity(0.7).child(text);
        match row {
            ProblemRow::File(path) => {
                let snapshot = self.problems_cache();
                let visible = snapshot.visible_file(&path);
                // The badge counts the markers that show.
                let count = visible.map_or(0, |v| v.markers.len());
                let name_ranges = visible.map(|v| v.name_ranges.clone()).unwrap_or_default();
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
                .child(div().flex_none().child(self.highlighted(
                    folder::folder_name(&path).to_string(),
                    &name_ranges,
                    cx,
                )))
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
                let snapshot = self.problems_cache();
                let Some(m) = snapshot.marker(&path, index) else {
                    return base;
                };
                let (i, key) = severity_icon(m.severity);
                // The first line of the message (the row shows one line).
                let message = m.message.lines().next().unwrap_or("").to_string();
                let ranges = snapshot
                    .marker_ranges(&path, index)
                    .cloned()
                    .unwrap_or_default();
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
                                    .child(self.highlighted(message, &ranges, cx)),
                            )
                            .children(source.map(faded))
                            .child(faded(line_col(&m.range))),
                    )
            }
        }
    }
}
