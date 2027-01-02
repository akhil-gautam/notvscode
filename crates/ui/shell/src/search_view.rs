//! The Search view (`workbench.view.search`, Shift+Cmd+F): VS Code's search and replace
//! widget (Match Case, Whole Word, Regex, Preserve Case; files to include/exclude), search
//! as you type after `search.searchOnTypeDebouncePeriod`, results grouped by file with a
//! match count, one row per match, Replace All after confirmation. Open editors are
//! searched and replaced in their buffers, so unsaved text counts.
use crate::commands::register_on_workbench as register;
use crate::{
    documents::{DocId, update_workbench},
    file_icons::file_icon,
    folder,
    globals::{AppHandler, ThemeExt},
    layout as l,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, PromptLevel, SharedString, StyledText, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle, busy};
use nv_workspace::OpenMode;
use nv_workspace::search::{
    self, FileResult, LineMatch, SearchOptions, SearchSummary, TextQuery, expand_glob_list,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Duration,
};

/// `search.searchOnTypeDebouncePeriod`.
pub const SEARCH_ON_TYPE_DELAY: Duration = Duration::from_millis(300);
/// Chars of a line shown before its match (`lcut(before, 26, '…')`).
const PREVIEW_BEFORE: usize = 26;
/// Chars of a line shown after its match.
const PREVIEW_AFTER: usize = 250;

pub const NO_RESULTS_MESSAGE: &str =
    "No results found. Review your configured exclusions and check your gitignore files - ";
pub const NO_FOLDER_MESSAGE: &str =
    "You have not opened or specified a folder. Only open files are currently searched - ";
/// VS Code `searchMaxResultsWarning`.
pub const LIMIT_HIT_MESSAGE: &str = "The result set only contains a subset of all matches. Be more specific in your search to narrow down the results.";

/// Which view the primary side bar shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarView {
    #[default]
    Explorer,
    Search,
    Scm,
    References,
    /// A placeholder: notvscode has no debugger.
    RunAndDebug,
    Extensions,
    /// A view container of an extension, by its id.
    Extension(&'static str),
}

pub struct SearchView {
    pub query: Entity<TextInput>,
    pub replace: Entity<TextInput>,
    pub include: Entity<TextInput>,
    pub exclude: Entity<TextInput>,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub preserve_case: bool,
    pub replace_visible: bool,
    pub details_visible: bool,
    /// "Use Exclude Settings and Ignore Files".
    pub use_excludes: bool,
    pub results: Vec<FileResult>,
    /// The query that found `results`: Replace All replaces those matches, found by it.
    pub results_query: Option<TextQuery>,
    /// The version of each open editor's text when `results` were found.
    results_versions: Vec<(DocId, u64)>,
    /// Results for untitled editors, which have no file: their `Untitled-N` name and
    /// document.
    untitled: HashMap<PathBuf, DocId>,
    pub summary: Option<SearchSummary>,
    /// A regex that does not compile, or a failed search.
    pub error: Option<String>,
    /// "Replaced 3 occurrences across 2 files." after Replace All.
    pub notice: Option<String>,
    pub collapsed: HashSet<PathBuf>,
    /// The selected result row (a match's file index, line index and range index).
    pub selected: Option<(usize, Option<(usize, usize)>)>,
    pub searching: bool,
    /// A replace is writing files on a background thread.
    replacing: bool,
    pub(crate) focus: FocusHandle,
    pub(crate) focused: bool,
    /// The results list itself has the focus (not one of the view's inputs): the result keys
    /// (`fileMatchOrMatchFocus`, ...) hold only then.
    results_focused: bool,
    /// Bumped whenever the results are replaced, for what is about to act on a row.
    results_gen: u64,
    scroll: UniformListScrollHandle,
    epoch: u64,
    cancel: Arc<AtomicBool>,
    _subscriptions: Vec<Subscription>,
}

/// What a Replace All confirmation was asked about: the results shown, the query that
/// found them and the replacement.
struct ReplaceAll {
    query: TextQuery,
    files: Vec<FileResult>,
    /// The untitled editors among `files`, as they were when the results were shown.
    untitled: HashMap<PathBuf, DocId>,
    with: String,
    preserve_case: bool,
    /// The results shown were capped (`limitHit`): not every match of the files was listed.
    limit_hit: bool,
}

/// What a replace did.
#[derive(Default)]
struct Replaced {
    replaced: usize,
    files: usize,
    failed: Option<String>,
    /// The first replacement text made.
    first_with: Option<String>,
}

impl Replaced {
    fn merge(&mut self, other: Replaced) {
        self.replaced += other.replaced;
        self.files += other.files;
        self.failed = other.failed.or(self.failed.take());
        if self.first_with.is_none() {
            self.first_with = other.first_with;
        }
    }
}

/// The confirmed matches of `f` in `text`, as (range, replacement) edits.
fn replacement_edits(
    re: &search::TextPattern,
    job: &ReplaceAll,
    text: &str,
    f: &FileResult,
) -> Result<Vec<(Range<usize>, String)>, search::SearchError> {
    search::confirmed_captures(text, re, &f.matches).map(|found| {
        found
            .iter()
            .map(|m| {
                let with = replacement_for(m, &job.with, job.query.is_regex, job.preserve_case);
                (m.range.clone(), with)
            })
            .collect::<Vec<_>>()
    })
}

/// Replace the confirmed matches in files that are not open: load, replace, save. Blocking
/// IO, so it runs on a background thread.
fn replace_on_disk(job: &ReplaceAll, files: &[FileResult]) -> Replaced {
    let mut done = Replaced::default();
    let Ok(re) = search::compile(&job.query) else {
        return done;
    };
    for f in files {
        match replace_in_file(&re, job, f, &|| {}) {
            Ok(None) => {}
            Ok(Some((n, first))) => {
                done.replaced += n;
                done.files += 1;
                done.first_with.get_or_insert(first);
            }
            Err(err) => {
                tracing::warn!(path = %f.path.display(), %err, "replace failed");
                done.failed = Some(err);
            }
        }
    }
    done
}

/// One file of [`replace_on_disk`]: the replacements made and the first replacement text,
/// `None` when nothing in it matched any more. The save checks the stamp the load saw, so a
/// file rewritten (by git, a formatter, an agent) between the two is not overwritten with
/// the replaced old text; the user searches again. `between` runs after the load.
fn replace_in_file(
    re: &search::TextPattern,
    job: &ReplaceAll,
    f: &FileResult,
    between: &dyn Fn(),
) -> Result<Option<(usize, String)>, String> {
    let loaded = nv_fs::load(&f.path).map_err(|e| e.to_string())?;
    let text = loaded.rope.to_string();
    let edits = replacement_edits(re, job, &text, f).map_err(|e| e.to_string())?;
    if edits.is_empty() {
        return Ok(None);
    }
    let out = apply_edits(&text, &edits);
    between();
    nv_fs::save_checked(
        &f.path,
        &nv_text::Rope::from_str(&out),
        &loaded.meta,
        loaded.stamp,
    )
    .map(|_| Some((edits.len(), edits[0].1.clone())))
    .map_err(|e| match e {
        nv_fs::FsError::Stale(_) => format!(
            "{}: the file changed on disk while it was replaced; search again",
            f.path.display()
        ),
        e => e.to_string(),
    })
}

/// Flips one of the search options.
type SearchToggle = fn(&mut SearchView);

/// A row of the results list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResultRow {
    File(usize),
    Match(usize, usize, usize),
}

pub(crate) fn input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
    }
}

/// "3 results in 2 files" with VS Code's four singular/plural forms.
pub fn results_message(matches: usize, files: usize) -> String {
    let r = if matches == 1 { "result" } else { "results" };
    let f = if files == 1 { "file" } else { "files" };
    format!("{matches} {r} in {files} {f}")
}

/// Replace All's question and its report afterwards (VS Code's eight forms each).
pub fn replace_messages(matches: usize, files: usize, with: &str) -> (String, String) {
    let o = if matches == 1 {
        "occurrence"
    } else {
        "occurrences"
    };
    let f = if files == 1 { "file" } else { "files" };
    if with.is_empty() {
        (
            format!("Replace {matches} {o} across {files} {f}?"),
            format!("Replaced {matches} {o} across {files} {f}."),
        )
    } else {
        (
            format!("Replace {matches} {o} across {files} {f} with '{with}'?"),
            format!("Replaced {matches} {o} across {files} {f} with '{with}'."),
        )
    }
}

/// The text replacing one match: `$1` groups for a regex, the case of the match with
/// Preserve Case.
fn replacement_for(m: &search::TextMatch, with: &str, is_regex: bool, preserve: bool) -> String {
    let text = if is_regex {
        search::expand_replacement(with, &m.groups)
    } else {
        with.to_string()
    };
    if preserve {
        nv_editor::find::case_preserved(&m.groups, &text)
    } else {
        text
    }
}

fn apply_edits(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, with) in edits {
        out.push_str(&text[at..r.start]);
        out.push_str(with);
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

mod menu;

impl SearchView {
    /// Changes whenever the results are replaced or a search starts.
    pub(crate) fn results_generation(&self) -> u64 {
        self.results_gen
    }

    fn text_query(&self, cx: &App) -> TextQuery {
        TextQuery {
            pattern: self.query.read(cx).text().to_string(),
            is_regex: self.regex,
            match_case: self.match_case,
            whole_word: self.whole_word,
        }
    }

    fn rows(&self) -> Vec<ResultRow> {
        let mut rows = Vec::new();
        for (fi, f) in self.results.iter().enumerate() {
            rows.push(ResultRow::File(fi));
            if self.collapsed.contains(&f.path) {
                continue;
            }
            for (li, m) in f.matches.iter().enumerate() {
                for ri in 0..m.ranges.len() {
                    rows.push(ResultRow::Match(fi, li, ri));
                }
            }
        }
        rows
    }

    fn match_count(&self) -> usize {
        self.results
            .iter()
            .flat_map(|f| &f.matches)
            .map(|m| m.ranges.len())
            .sum()
    }
}

impl Workbench {
    fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let make = |placeholder: &str, cx: &mut Context<Self>| {
            crate::theme_ext::themed_input(placeholder.to_string(), input_style, cx)
        };
        let query = make("Search", cx);
        let replace = make("Replace", cx);
        let include = make("e.g. *.ts, src/**/include", cx);
        let exclude = make("e.g. *.ts, src/**/exclude", cx);
        let focus = cx.focus_handle();
        let mut subs = Vec::new();
        for input in [&query, &include, &exclude] {
            subs.push(cx.subscribe(input, |wb, _, ev: &TextInputEvent, cx| {
                if *ev == TextInputEvent::Changed {
                    wb.schedule_search(cx);
                }
            }));
        }
        subs.push(cx.subscribe(&replace, |_, _, _: &TextInputEvent, cx| cx.notify()));
        subs.push(cx.on_focus_in(&focus, window, |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.focused = true;
            }
            cx.notify();
        }));
        subs.push(cx.on_focus_out(&focus, window, |wb, _, _, cx| {
            if let Some(s) = &mut wb.search {
                s.focused = false;
            }
            cx.notify();
        }));
        subs.push(cx.on_focus(&focus, window, |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.results_focused = true;
            }
            cx.notify();
        }));
        subs.push(cx.on_blur(&focus, window, |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.results_focused = false;
            }
            cx.notify();
        }));
        self.search = Some(SearchView {
            query,
            replace,
            include,
            exclude,
            match_case: false,
            whole_word: false,
            regex: false,
            preserve_case: false,
            replace_visible: false,
            details_visible: false,
            use_excludes: true,
            results: Vec::new(),
            results_query: None,
            results_versions: Vec::new(),
            untitled: HashMap::new(),
            summary: None,
            error: None,
            notice: None,
            collapsed: HashSet::new(),
            selected: None,
            searching: false,
            replacing: false,
            focus,
            focused: false,
            results_focused: false,
            results_gen: 0,
            scroll: UniformListScrollHandle::new(),
            epoch: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            _subscriptions: subs,
        });
    }

    /// `workbench.view.search`: show the Search view and focus its input.
    pub fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_search(window, cx);
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::Search;
        if let Some(s) = &self.search {
            let q = s.query.clone();
            window.focus(&q.focus_handle(cx), cx);
            q.update(cx, |i, cx| i.select_all(cx));
        }
        cx.notify();
    }

    /// `workbench.action.findInFiles`: the Search view, seeded with the editor's selection
    /// (when it is on one line).
    pub fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seed = self.active_view().and_then(|v| {
            let ed = v.read(cx).editor();
            let r = ed.selections().primary().range();
            let text = ed.rope().slice(r).into_owned();
            (!text.is_empty() && !text.contains('\n')).then_some(text)
        });
        self.show_search(window, cx);
        if let (Some(seed), Some(s)) = (seed, &self.search) {
            let q = s.query.clone();
            q.update(cx, |i, cx| {
                i.set_text(seed, cx);
                i.select_all(cx);
            });
        }
    }

    /// Search after the typing pause.
    fn schedule_search(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        s.epoch += 1;
        let (epoch, window) = (s.epoch, self.window);
        let delay = Duration::from_millis(
            self.settings
                .settings()
                .search
                .search_on_type_debounce_period,
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            busy::update_when_free(window, &this, cx, |wb, cx| {
                if wb.search.as_ref().is_some_and(|s| s.epoch == epoch) {
                    wb.run_search(cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// The workspace folder changed: the rows shown belong to the old one, so drop them and
    /// look again in the new one.
    pub(crate) fn search_again_in_new_folder(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        s.results.clear();
        s.results_query = None;
        s.results_versions.clear();
        s.summary = None;
        s.collapsed.clear();
        self.run_search(cx);
    }

    /// Search now (Enter, a toggle, Refresh).
    pub fn run_search(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        let settings = self.settings.settings().clone();
        let versions: Vec<(DocId, u64)> = self
            .documents
            .iter()
            .map(|d| (d.id, d.primary_view().read(cx).editor().version()))
            .collect();
        // Open editors by their file, untitled ones by their `Untitled-N` name.
        let mut untitled = HashMap::new();
        let docs: Vec<(PathBuf, nv_text::Rope, bool)> = self
            .documents
            .iter()
            .filter(|d| !d.loading)
            .filter_map(|d| {
                let (path, is_untitled) = match (&d.path, d.untitled) {
                    (Some(path), _) => (path.clone(), false),
                    (None, Some(n)) => (PathBuf::from(format!("Untitled-{n}")), true),
                    (None, None) => return None,
                };
                if is_untitled {
                    untitled.insert(path.clone(), d.id);
                }
                Some((
                    path,
                    d.primary_view().read(cx).editor().rope().clone(),
                    is_untitled,
                ))
            })
            .collect();
        let Some(s) = &mut self.search else { return };
        s.epoch += 1;
        s.results_gen += 1;
        s.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        s.cancel = Arc::new(AtomicBool::new(false));
        s.notice = None;
        s.selected = None;
        let query = s.text_query(cx);
        if query.pattern.is_empty() {
            s.results.clear();
            s.results_query = None;
            s.summary = None;
            s.error = None;
            s.searching = false;
            cx.notify();
            return;
        }
        let re = match search::compile(&query) {
            Ok(re) => re,
            Err(err) => {
                s.results.clear();
                s.results_query = None;
                s.summary = None;
                s.error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        s.error = None;
        s.searching = true;
        let mut options = SearchOptions::new(
            &settings.files.exclude,
            &settings.search.exclude,
            settings.search.use_ignore_files,
        );
        options.includes = expand_glob_list(s.include.read(cx).text());
        options.excludes = expand_glob_list(s.exclude.read(cx).text());
        options.use_exclude_settings_and_ignore_files = s.use_excludes;
        options.open_files = docs.iter().map(|(path, ..)| path.clone()).collect();
        let (epoch, cancel) = (s.epoch, s.cancel.clone());
        let searched = query.clone();
        let task = cx.background_executor().spawn(async move {
            let found = Mutex::new(Vec::new());
            let mut summary = SearchSummary::default();
            if let Some(root) = &folder {
                let push = |f: FileResult| {
                    if let Ok(mut v) = found.lock() {
                        v.push(f);
                    }
                };
                match search::search(root, &query, &options, &cancel, &push) {
                    Ok(s) => summary = s,
                    Err(err) => return Err(err.to_string()),
                }
            }
            let mut results = found.into_inner().unwrap_or_default();
            // Open editors count with their unsaved text (the walk left their files out):
            // those in the folder, every one without a folder, and untitled ones, under the
            // same include and exclude rules.
            let filter = search::PathFilter::new(&options);
            for (path, rope, is_untitled) in docs {
                if (!is_untitled && folder.as_ref().is_some_and(|root| !path.starts_with(root)))
                    || !filter.includes(folder.as_deref(), &path)
                {
                    continue;
                }
                let never = AtomicBool::new(false);
                let text = rope.to_string();
                let matches =
                    match search::search_text_until(&text, &re, options.max_results, &never) {
                        Ok(found) => {
                            summary.long_lines_skipped += found.long_lines_skipped;
                            found.matches
                        }
                        Err(_) => {
                            // Given up: the editor's text is left out, like a file on disk.
                            summary.too_expensive += 1;
                            Vec::new()
                        }
                    };
                if !matches.is_empty() {
                    results.push(FileResult { path, matches });
                }
            }
            results.sort_by(|a, b| nv_workspace::compare_paths(&a.path, &b.path));
            summary.files = results.len();
            summary.matches = results
                .iter()
                .flat_map(|f| &f.matches)
                .map(|m| m.ranges.len())
                .sum();
            Ok((results, summary))
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            busy::update_when_free(window, &this, cx, |wb, cx| {
                let Some(s) = &mut wb.search else { return };
                if s.epoch != epoch {
                    return;
                }
                s.searching = false;
                match outcome {
                    Ok((results, summary)) => {
                        s.results = results;
                        s.results_gen += 1;
                        s.results_query = Some(searched);
                        s.results_versions = versions;
                        s.untitled = untitled;
                        s.summary = Some(summary);
                    }
                    Err(err) => {
                        s.results.clear();
                        s.results_gen += 1;
                        s.results_query = None;
                        s.error = Some(err);
                    }
                }
                cx.notify();
            })
            .await;
        })
        .detach();
        cx.notify();
    }

    fn toggle_search_option(&mut self, f: SearchToggle, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.search {
            f(s);
            self.run_search(cx);
        }
    }

    /// Whether an open editor of `path` was edited since the results were found: one that
    /// was open then by its version, one opened since by being unsaved.
    fn search_row_edited(&self, path: &std::path::Path, cx: &App) -> bool {
        let Some(s) = &self.search else { return false };
        self.documents
            .iter()
            .filter(|d| d.path.as_deref() == Some(path))
            .any(
                |d| match s.results_versions.iter().find(|(id, _)| *id == d.id) {
                    Some((_, version)) => d.primary_view().read(cx).editor().version() != *version,
                    None => d.is_dirty(cx),
                },
            )
    }

    /// Whether the results shown are not what the query in the view finds now: the query
    /// or an option changed, or an open editor was edited, since they were found.
    fn search_results_stale(&self, cx: &App) -> bool {
        let Some(s) = &self.search else { return false };
        s.results_query.as_ref() != Some(&s.text_query(cx))
            || s.results_versions.iter().any(|(id, version)| {
                self.doc(*id)
                    .is_some_and(|d| d.primary_view().read(cx).editor().version() != *version)
            })
    }

    /// `search.action.replaceAll`: confirm, then replace the results shown. Results that
    /// are stale (the query changed, or an open editor was edited) are searched again
    /// first, so what is confirmed is what the view shows; nothing is replaced while a
    /// search runs.
    pub fn replace_all_in_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stale = self.search_results_stale(cx);
        let Some(s) = &self.search else { return };
        if !s.replace_visible || s.searching || s.replacing {
            return;
        }
        if stale {
            self.run_search(cx);
            return;
        }
        let Some(query) = s.results_query.clone() else {
            return;
        };
        if s.results.is_empty() {
            return;
        }
        let limit_hit = s.summary.is_some_and(|s| s.limit_hit);
        let job = ReplaceAll {
            query,
            files: s.results.clone(),
            untitled: s.untitled.clone(),
            with: s.replace.read(cx).text().to_string(),
            preserve_case: s.preserve_case,
            limit_hit,
        };
        let (question, _) = replace_messages(s.match_count(), s.results.len(), &job.with);
        // VS Code replaces only the results shown when the limit was hit: say so.
        let detail = limit_hit.then_some(LIMIT_HIT_MESSAGE);
        let answer = window.prompt(
            PromptLevel::Info,
            &question,
            detail,
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let started = update_workbench(&this, cx, |wb, _, cx| {
                let generation = wb.search.as_ref()?.results_gen;
                let (done, disk) = wb.replace_in_open_documents(&job, cx)?;
                if !disk.is_empty()
                    && let Some(s) = &mut wb.search
                {
                    s.replacing = true;
                }
                Some((generation, done, disk))
            })
            .await
            .flatten();
            let Some((generation, mut done, disk)) = started else {
                return;
            };
            let job = Arc::new(job);
            if !disk.is_empty() {
                let on_disk = job.clone();
                done.merge(
                    cx.background_executor()
                        .spawn(async move { replace_on_disk(&on_disk, &disk) })
                        .await,
                );
            }
            update_workbench(&this, cx, move |wb, _, cx| {
                if let Some(s) = &mut wb.search {
                    s.replacing = false;
                }
                wb.finish_replace_all(&job, done, generation, cx)
            })
            .await;
        })
        .detach();
    }

    /// Show what Replace All did. A new search started meanwhile: its results are stale
    /// now, so it runs again.
    fn finish_replace_all(
        &mut self,
        job: &ReplaceAll,
        done: Replaced,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let searched_again = self
            .search
            .as_ref()
            .is_some_and(|s| s.results_gen != generation);
        if let Some(s) = &mut self.search {
            s.results.clear();
            s.results_gen += 1;
            s.results_query = None;
            s.summary = None;
            s.selected = None;
            let message = replace_messages(done.replaced, done.files, &job.with).1;
            // A capped result set left matches of the files unlisted and unreplaced: never
            // show a bare "Replaced ..." that reads as the whole file done.
            s.notice = Some(if job.limit_hit && done.failed.is_none() {
                format!("{message} {LIMIT_HIT_MESSAGE}")
            } else {
                message
            });
            s.error = done.failed;
        }
        if searched_again {
            self.run_search(cx);
        }
        cx.notify();
    }

    /// `search.action.replace` (a match) / `search.action.replaceAllInFile` (a file row):
    /// replace the selected result, which then leaves the results and the next row is
    /// selected. Like Replace All, results that are stale are searched again first and
    /// nothing is replaced while a search runs. VS Code asks nothing here.
    pub fn replace_selected(&mut self, cx: &mut Context<Self>) {
        let stale = self.search_results_stale(cx);
        let Some(s) = &self.search else { return };
        if !s.replace_visible || s.searching || s.replacing {
            return;
        }
        if stale {
            self.run_search(cx);
            return;
        }
        let (Some(query), Some(row)) = (s.results_query.clone(), s.selected_row()) else {
            return;
        };
        let (files, single) = match row {
            ResultRow::File(fi) => (s.results.get(fi).cloned().into_iter().collect(), None),
            ResultRow::Match(fi, li, ri) => {
                let Some(file) = s.results.get(fi) else {
                    return;
                };
                let Some(line) = file
                    .matches
                    .get(li)
                    .and_then(|l| menu::line_with_only(l, ri))
                else {
                    return;
                };
                (
                    vec![FileResult {
                        path: file.path.clone(),
                        matches: vec![line],
                    }],
                    Some((fi, li, ri)),
                )
            }
        };
        let job = ReplaceAll {
            query,
            files,
            untitled: s.untitled.clone(),
            with: s.replace.read(cx).text().to_string(),
            preserve_case: s.preserve_case,
            limit_hit: s.summary.is_some_and(|s| s.limit_hit),
        };
        let generation = s.results_gen;
        let Some((done, disk)) = self.replace_in_open_documents(&job, cx) else {
            return;
        };
        if disk.is_empty() {
            self.finish_replace_selected(single, done, generation, cx);
            return;
        }
        if let Some(s) = &mut self.search {
            s.replacing = true;
        }
        let task = cx
            .background_executor()
            .spawn(async move { replace_on_disk(&job, &disk) });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let on_disk = task.await;
            busy::update_when_free(window, &this, cx, move |wb, cx| {
                if let Some(s) = &mut wb.search {
                    s.replacing = false;
                }
                let mut done = done;
                done.merge(on_disk);
                wb.finish_replace_selected(single, done, generation, cx);
            })
            .await;
        })
        .detach();
    }

    /// A single replace is written: the replaced row leaves and the next one is selected. A
    /// search that ran meanwhile has other rows: it runs again instead.
    fn finish_replace_selected(
        &mut self,
        single: Option<(usize, usize, usize)>,
        done: Replaced,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &mut self.search else { return };
        let succeeded = done.replaced > 0 && done.failed.is_none();
        s.error = done.failed;
        // Nothing replaced (the match moved or changed since, or the write failed): the row
        // stays, so it is not lost without having been replaced.
        if !succeeded {
            cx.notify();
            return;
        }
        if s.results_gen != generation {
            self.run_search(cx);
            return;
        }
        let simple = match (single, &done.first_with) {
            (Some((fi, li, ri)), Some(with)) => s.shift_after_replace(fi, li, ri, with),
            _ => true,
        };
        s.dismiss_selected();
        // A replacement that changes the lines moves the matches after it: search again.
        if !simple {
            self.run_search(cx);
        }
        cx.notify();
    }

    /// Replace the confirmed matches of `job` in the open editors (one undo step each) and
    /// report what was done, with the files that are not open: those are written on disk,
    /// off the UI thread. `None` when the query no longer compiles.
    fn replace_in_open_documents(
        &mut self,
        job: &ReplaceAll,
        cx: &mut Context<Self>,
    ) -> Option<(Replaced, Vec<FileResult>)> {
        let re = search::compile(&job.query).ok()?;
        let mut done = Replaced::default();
        let mut edited = Vec::new();
        let mut disk = Vec::new();
        for f in &job.files {
            let untitled = job.untitled.get(&f.path).copied();
            let key = f.path.canonicalize().ok();
            if let Some(doc) = self.documents.iter().find(|d| {
                !d.loading
                    && (Some(d.id) == untitled
                        || d.path.as_ref() == Some(&f.path)
                        || (key.is_some() && d.key == key))
            }) {
                let text = doc.primary_view().read(cx).editor().text();
                let edits = match replacement_edits(&re, job, &text, f) {
                    Ok(edits) => edits,
                    Err(err) => {
                        done.failed = Some(err.to_string());
                        continue;
                    }
                };
                if edits.is_empty() {
                    continue;
                }
                let applied = doc.primary_view().update(cx, |v, cx| {
                    v.update_editor(cx, |e| e.apply_replacements(&edits))
                });
                match applied {
                    Ok(()) => {
                        done.replaced += edits.len();
                        done.files += 1;
                        done.first_with.get_or_insert_with(|| edits[0].1.clone());
                        edited.push(doc.id);
                    }
                    Err(err) => done.failed = Some(err.to_string()),
                }
                continue;
            }
            if untitled.is_some() {
                // Closed since: nothing on disk to replace in.
                continue;
            }
            if self.is_moving(&f.path) {
                // Being renamed or moved: writing it now could land at the old name, or in
                // a copy the move is about to delete.
                done.failed = Some(format!(
                    "'{}' is being moved, so it was not changed.",
                    crate::folder::folder_name(&f.path)
                ));
                continue;
            }
            disk.push(f.clone());
        }
        // The edit was ours: the results are not stale because of it.
        let versions: Vec<(DocId, u64)> = edited
            .iter()
            .filter_map(|id| {
                Some((
                    *id,
                    self.doc(*id)?.primary_view().read(cx).editor().version(),
                ))
            })
            .collect();
        if let Some(s) = &mut self.search {
            for (id, version) in versions {
                for (known, v) in &mut s.results_versions {
                    if *known == id {
                        *v = version;
                    }
                }
            }
        }
        Some((done, disk))
    }

    /// Open a result: a match selects its text (preview, focus stays in the view unless
    /// `pin`); a file row toggles its matches.
    fn open_search_row(
        &mut self,
        row: ResultRow,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &mut self.search else { return };
        match row {
            ResultRow::File(fi) => {
                s.selected = Some((fi, None));
                if let Some(f) = s.results.get(fi) {
                    let p = f.path.clone();
                    if !s.collapsed.remove(&p) {
                        s.collapsed.insert(p);
                    }
                }
                cx.notify();
            }
            ResultRow::Match(fi, li, ri) => {
                s.selected = Some((fi, Some((li, ri))));
                let Some(f) = s.results.get(fi) else { return };
                // The row's offsets are those of the text searched: an editor edited
                // since would select the wrong span, so look again instead.
                let path = f.path.clone();
                if self.search_row_edited(&path, cx) {
                    self.run_search(cx);
                    return;
                }
                let Some(s) = &mut self.search else { return };
                let Some(f) = s.results.get(fi) else { return };
                let Some(m) = f.matches.get(li) else { return };
                let Some(range) = m.ranges.get(ri).cloned() else {
                    return;
                };
                let (path, line) = (f.path.clone(), m.line);
                let untitled = s.untitled.get(&path).copied();
                let mode = if pin {
                    OpenMode::Pinned
                } else {
                    OpenMode::Preview
                };
                if let Some(id) = untitled {
                    // An untitled editor closed since has nothing to show.
                    if let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) {
                        self.preserve_focus = !pin;
                        self.show_document(id, mode, window, cx);
                        select_line_range(&view, line, range, cx);
                    }
                    return;
                }
                self.preserve_focus = !pin;
                self.pending_selection = Some((path.clone(), line, range));
                self.open_path_with(path, mode, window, cx);
            }
        }
    }

    /// A search result's match, selected once its file is the active editor.
    pub(crate) fn apply_pending_selection(&mut self, cx: &mut Context<Self>) {
        // A file still loading gets its selection when the text arrives.
        let Some((path, view)) = self
            .active_document()
            .filter(|d| !d.loading)
            .and_then(|d| Some((d.path.clone()?, d.cursor_view().clone())))
        else {
            return;
        };
        if self.pending_selection.as_ref().is_none_or(|p| p.0 != path) {
            return;
        }
        let Some((_, line, range)) = self.pending_selection.take() else {
            return;
        };
        self.with_selection_source(crate::navigation::SelectionSource::Navigation, cx);
        select_line_range(&view, line, range, cx);
    }

    /// `search.action.focusNextSearchResult` (F4) / previous (Shift+F4): select and open
    /// the next match.
    pub fn step_search_result(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &self.search else { return };
        let matches: Vec<ResultRow> = {
            let mut v = Vec::new();
            for (fi, f) in s.results.iter().enumerate() {
                for (li, m) in f.matches.iter().enumerate() {
                    for ri in 0..m.ranges.len() {
                        v.push(ResultRow::Match(fi, li, ri));
                    }
                }
            }
            v
        };
        if matches.is_empty() {
            return;
        }
        let current = s.selected.and_then(|(fi, m)| {
            let (li, ri) = m?;
            matches
                .iter()
                .position(|r| *r == ResultRow::Match(fi, li, ri))
        });
        let n = matches.len();
        let next = match current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        let row = matches[next];
        if let (ResultRow::Match(fi, ..), Some(s)) = (row, &mut self.search)
            && let Some(p) = s.results.get(fi).map(|f| f.path.clone())
        {
            s.collapsed.remove(&p);
        }
        self.open_search_row(row, false, window, cx);
    }

    /// An activity bar click: show that view, or hide the side bar when it already shows.
    pub(crate) fn click_activity(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_visible && self.sidebar_view == view {
            self.hide_sidebar(window, cx);
            return;
        }
        match view {
            SidebarView::Explorer => self.focus_explorer(window, cx),
            SidebarView::Search => self.show_search(window, cx),
            SidebarView::Scm => self.show_scm(window, cx),
            SidebarView::References => self.show_references_view(window, cx),
            SidebarView::RunAndDebug | SidebarView::Extension(_) => {
                self.show_sidebar_view(view, window, cx)
            }
            SidebarView::Extensions => self.show_extensions(window, cx),
        }
    }

    /// The Search view's title actions: Refresh, Clear Search Results, Collapse All.
    pub(crate) fn render_search_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        let has_results = self.search.as_ref().is_some_and(|s| !s.results.is_empty());
        let has_query = self
            .search
            .as_ref()
            .is_some_and(|s| !s.query.read(cx).text().is_empty());
        [
            (
                "search-refresh",
                Icon::Refresh,
                "search.action.refreshSearchResults",
                has_query,
            ),
            (
                "search-clear",
                Icon::ClearAll,
                "search.action.clearSearchResults",
                has_query,
            ),
            (
                "search-collapse",
                Icon::CollapseAll,
                "search.action.collapseSearchResults",
                has_results,
            ),
        ]
        .into_iter()
        .map(|(id, i, command, enabled)| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .when(enabled, |d| {
                    d.hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                        .on_click(
                            cx.listener(move |wb, _, window, cx| {
                                wb.run_command(command, window, cx)
                            }),
                        )
                })
                .child(icon(
                    i,
                    px(16.),
                    if enabled {
                        color(t, "icon.foreground")
                    } else {
                        color(t, "disabledForeground")
                    },
                ))
                .into_any_element()
        })
        .collect()
    }

    pub(crate) fn write_search_context(&self, ctx: &mut nv_keymap::ContextKeys, cx: &App) {
        let s = self.search.as_ref();
        let visible = self.sidebar_visible && self.sidebar_view == SidebarView::Search;
        ctx.set_bool("searchViewletVisible", visible);
        ctx.set_bool("searchViewletFocus", s.is_some_and(|s| s.focused));
        ctx.set_bool(
            "replaceActive",
            visible && s.is_some_and(|s| s.replace_visible),
        );
        ctx.set_bool("hasSearchResult", s.is_some_and(|s| !s.results.is_empty()));
        // `SearchContext`: what the view's inputs hold, and whether Collapse All has an effect.
        let filled = |i: fn(&SearchView) -> &Entity<TextInput>| {
            s.is_some_and(|s| !i(s).read(cx).text().is_empty())
        };
        ctx.set_bool("viewHasSearchPattern", filled(|s| &s.query));
        ctx.set_bool("viewHasReplacePattern", filled(|s| &s.replace));
        ctx.set_bool(
            "viewHasFilePattern",
            filled(|s| &s.include) || filled(|s| &s.exclude),
        );
        ctx.set_bool(
            "viewHasSomeCollapsibleResult",
            s.is_some_and(|s| s.results.iter().any(|f| !s.collapsed.contains(&f.path))),
        );
        // The Search view is always there; the Search Editor is not implemented.
        ctx.set_bool("workbench.view.search.active", true);
        ctx.set_bool("inSearchEditor", false);
        // The focused result row, as VS Code's `Constants.SearchContext` keys name it.
        let row = s
            .filter(|s| visible && s.results_focused)
            .and_then(|s| s.selected);
        let file = row.is_some_and(|(_, m)| m.is_none());
        let found = row.is_some_and(|(_, m)| m.is_some());
        ctx.set_bool("fileMatchFocus", file);
        ctx.set_bool("matchFocus", found);
        ctx.set_bool("fileMatchOrMatchFocus", file || found);
        ctx.set_bool("fileMatchOrFolderMatchFocus", file);
        ctx.set_bool("fileMatchOrFolderMatchWithResourceFocus", file);
        ctx.set_bool("isEditableItem", row.is_some());
    }

    /// Enter in the query, include or exclude input searches; in Replace it does not.
    fn on_search_input_key(&mut self, ev: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.modified() {
            cx.stop_propagation();
            let in_replace = self
                .search
                .as_ref()
                .is_some_and(|s| s.replace.focus_handle(cx).is_focused(window));
            if !in_replace {
                self.run_search(cx);
            }
        }
    }

    pub(crate) fn render_search(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(s) = &self.search else {
            return div().into_any_element();
        };
        let t = cx.theme();
        let fg = color(t, "sideBar.foreground");
        let icon_fg = color(t, "icon.foreground");
        let toggle = |id: &'static str, i: Icon, on: bool, f: fn(&mut SearchView)| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(l::FIND_TOGGLE_SIZE))
                .ml(px(l::FIND_TOGGLE_GAP))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::FIND_TOGGLE_RADIUS))
                .border_1()
                .when(on, |d| {
                    d.bg(color(t, "inputOption.activeBackground"))
                        .border_color(color(t, "inputOption.activeBorder"))
                })
                .when(!on, |d| {
                    d.border_color(gpui::transparent_black())
                        .hover(|d| d.bg(color(t, "inputOption.hoverBackground")))
                })
                .child(icon(
                    i,
                    px(16.),
                    if on {
                        color(t, "inputOption.activeForeground")
                    } else {
                        icon_fg
                    },
                ))
                .on_click(cx.listener(move |wb, _, _, cx| wb.toggle_search_option(f, cx)))
        };
        let input_box = |id: &'static str, input: &Entity<TextInput>, toggles: Vec<AnyElement>| {
            let focused = input.focus_handle(cx).is_focused(window);
            div()
                .debug_selector(move || id.to_string())
                .flex_1()
                .min_w_0()
                .h(px(l::FIND_INPUT_HEIGHT))
                .pl(px(l::FIND_INPUT_PADDING))
                .pr(px(l::FIND_TOGGLE_GAP))
                .flex()
                .items_center()
                .rounded(px(l::FIND_INPUT_RADIUS))
                .bg(color(t, "input.background"))
                .border_1()
                .border_color(if focused {
                    color(t, "focusBorder")
                } else {
                    color(t, "input.border")
                })
                .child(div().flex_1().min_w_0().child(input.clone()))
                .children(toggles)
        };
        let search_row = input_box(
            "search-input",
            &s.query,
            vec![
                toggle(
                    "search-match-case",
                    Icon::CaseSensitive,
                    s.match_case,
                    |s| s.match_case = !s.match_case,
                )
                .into_any_element(),
                toggle("search-whole-word", Icon::WholeWord, s.whole_word, |s| {
                    s.whole_word = !s.whole_word
                })
                .into_any_element(),
                toggle("search-regex", Icon::Regex, s.regex, |s| s.regex = !s.regex)
                    .into_any_element(),
            ],
        );
        let replace_row = s.replace_visible.then(|| {
            let can_replace = !s.results.is_empty() && !s.searching && !s.replacing;
            div()
                .mt(px(l::SEARCH_ROW_GAP))
                .flex()
                .items_center()
                .child(input_box(
                    "replace-input",
                    &s.replace,
                    vec![
                        toggle(
                            "search-preserve-case",
                            Icon::PreserveCase,
                            s.preserve_case,
                            |s| s.preserve_case = !s.preserve_case,
                        )
                        .into_any_element(),
                    ],
                ))
                .child(
                    div()
                        .id("search-replace-all")
                        .debug_selector(|| "search-replace-all".into())
                        .flex_none()
                        .size(px(l::TOOLBAR_BUTTON))
                        .ml(px(l::FIND_TOGGLE_GAP))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(l::FIND_TOGGLE_RADIUS))
                        .when(can_replace, |d| {
                            d.hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                        })
                        .child(icon(
                            Icon::ReplaceAll,
                            px(16.),
                            if can_replace {
                                icon_fg
                            } else {
                                color(t, "disabledForeground")
                            },
                        ))
                        .on_click(
                            cx.listener(|wb, _, window, cx| wb.replace_all_in_search(window, cx)),
                        ),
                )
        });
        let replace_toggle = div()
            .id("search-toggle-replace")
            .debug_selector(|| "search-toggle-replace".into())
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(l::SEARCH_REPLACE_TOGGLE_WIDTH))
            .flex()
            .items_start()
            .pt(px(5.))
            .justify_center()
            .rounded(px(l::FIND_TOGGLE_RADIUS))
            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
            .child(icon(
                if s.replace_visible {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                px(16.),
                icon_fg,
            ))
            .on_click(cx.listener(|wb, _, _, cx| {
                if let Some(s) = &mut wb.search {
                    s.replace_visible = !s.replace_visible;
                }
                cx.notify();
            }));
        let details_toggle = div()
            .id("search-toggle-details")
            .debug_selector(|| "search-toggle-details".into())
            .flex_none()
            .w(px(l::SEARCH_DETAILS_TOGGLE_WIDTH))
            .h(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(l::FIND_TOGGLE_RADIUS))
            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
            .child(icon(Icon::Ellipsis, px(16.), icon_fg))
            .on_click(cx.listener(|wb, _, _, cx| {
                if let Some(s) = &mut wb.search {
                    s.details_visible = !s.details_visible;
                }
                cx.notify();
            }));
        let label = |text: &'static str| {
            div()
                .text_size(px(11.))
                .py(px(4.))
                .text_color(fg)
                .child(text)
        };
        let details = s.details_visible.then(|| {
            div()
                .flex()
                .flex_col()
                .child(label("files to include"))
                .child(
                    div()
                        .flex()
                        .child(input_box("search-include", &s.include, vec![])),
                )
                .child(label("files to exclude"))
                .child(div().flex().child(input_box(
                    "search-exclude",
                    &s.exclude,
                    vec![
                            toggle("search-use-excludes", Icon::Exclude, s.use_excludes, |s| {
                                s.use_excludes = !s.use_excludes
                            })
                            .into_any_element(),
                        ],
                )))
        });
        let widgets = div()
            .relative()
            .mt(px(l::SEARCH_WIDGETS_PADDING_Y))
            .mb(px(l::SEARCH_WIDGETS_PADDING_Y))
            .ml(px(l::SEARCH_WIDGETS_MARGIN_LEFT))
            .mr(px(l::SEARCH_WIDGETS_MARGIN_RIGHT))
            .child(replace_toggle)
            .child(
                div()
                    .ml(px(l::SEARCH_REPLACE_TOGGLE_WIDTH + 2.))
                    .flex()
                    .flex_col()
                    .on_key_down(cx.listener(|wb, ev: &KeyDownEvent, window, cx| {
                        wb.on_search_input_key(ev, window, cx)
                    }))
                    .child(div().flex().child(search_row))
                    .children(replace_row)
                    .child(
                        div()
                            .mt(px(l::SEARCH_ROW_GAP))
                            .flex()
                            .justify_end()
                            .child(details_toggle),
                    )
                    .children(details),
            );
        let message = self.render_search_message(s, cx);
        let rows = s.rows();
        let list = uniform_list(
            "search-results",
            rows.len(),
            cx.processor(move |wb: &mut Workbench, range: Range<usize>, window, cx| {
                let Some(s) = &wb.search else {
                    return Vec::new();
                };
                let rows = s.rows();
                let active = wb.search_results_focused(window);
                range
                    .filter_map(|ix| {
                        Some(crate::parts::list_item(wb.render_search_row(
                            ix,
                            *rows.get(ix)?,
                            active,
                            cx,
                        )))
                    })
                    .collect()
            }),
        )
        .track_scroll(&s.scroll)
        .flex_1();
        div()
            .id("search-view")
            .debug_selector(|| "search-view".into())
            .track_focus(&s.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(widgets)
            .children(message)
            // Blank space under the rows is the view's own: its menu offers Copy All.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|wb, ev: &MouseDownEvent, window, cx| {
                            wb.show_search_context_menu(None, ev.position, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(list),
            )
            .into_any_element()
    }

    fn render_search_message(&self, s: &SearchView, cx: &Context<Self>) -> Option<AnyElement> {
        let t = cx.theme();
        let fg = color(t, "sideBar.foreground");
        let link = color(t, "textLink.foreground");
        let text = |children: Vec<AnyElement>| {
            div()
                .debug_selector(|| "search-message".into())
                .px(px(l::SEARCH_MESSAGE_PADDING_X))
                .pb(px(4.))
                .flex()
                .flex_wrap()
                .text_color(fg)
                .children(children)
                .into_any_element()
        };
        let link_to =
            |id: &'static str,
             label: &'static str,
             f: fn(&mut Workbench, &mut Window, &mut Context<Workbench>)| {
                div()
                    .id(id)
                    .text_color(link)
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| f(wb, window, cx)))
                    .into_any_element()
            };
        if let Some(err) = &s.error {
            return Some(text(vec![div().child(err.clone()).into_any_element()]));
        }
        if let Some(notice) = &s.notice {
            return Some(text(vec![div().child(notice.clone()).into_any_element()]));
        }
        let summary = s.summary?;
        // Files whose regex gave up are left out: say so rather than show "No results".
        if summary.too_expensive > 0 && summary.matches == 0 {
            return Some(text(vec![
                div()
                    .child(nv_editor::find::TOO_EXPENSIVE)
                    .into_any_element(),
            ]));
        }
        let long_lines = (summary.long_lines_skipped > 0)
            .then(|| search::long_lines_message(summary.long_lines_skipped));
        if let Some(long_lines) = long_lines.clone().filter(|_| summary.matches == 0) {
            return Some(text(vec![div().child(long_lines).into_any_element()]));
        }
        if summary.matches == 0 {
            if self.folder.is_none() {
                return Some(text(vec![
                    div().child(NO_FOLDER_MESSAGE).into_any_element(),
                    link_to(
                        "search-open-folder",
                        "Open Folder",
                        Workbench::open_folder_dialog,
                    ),
                ]));
            }
            return Some(text(vec![
                div().child(NO_RESULTS_MESSAGE).into_any_element(),
                link_to(
                    "search-open-settings",
                    "Open Settings",
                    Workbench::open_user_settings,
                ),
            ]));
        }
        let mut children = vec![
            div()
                .child(results_message(summary.matches, summary.files))
                .into_any_element(),
        ];
        if summary.too_expensive > 0 {
            children.push(
                div()
                    .child(format!(" - {}", nv_editor::find::TOO_EXPENSIVE))
                    .into_any_element(),
            );
        }
        if let Some(long_lines) = long_lines {
            children.push(div().child(format!(" - {long_lines}")).into_any_element());
        }
        if summary.limit_hit {
            children.push(
                div()
                    .child(format!(" - {LIMIT_HIT_MESSAGE}"))
                    .into_any_element(),
            );
        }
        Some(text(children))
    }

    /// The results list itself has focus (not one of the view's inputs): its selected row
    /// shows the active selection colours.
    pub fn search_results_focused(&self, window: &Window) -> bool {
        self.search
            .as_ref()
            .is_some_and(|s| s.focus.is_focused(window))
    }

    fn render_search_row(
        &self,
        ix: usize,
        row: ResultRow,
        active: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let s = self.search.as_ref();
        let fg = color(t, "sideBar.foreground");
        let dim = color(t, "descriptionForeground");
        let selected = s.and_then(|s| s.selected)
            == Some(match row {
                ResultRow::File(fi) => (fi, None),
                ResultRow::Match(fi, li, ri) => (fi, Some((li, ri))),
            });
        let base = div()
            .id(("search-row", ix))
            .debug_selector(move || format!("search-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(selected, |d| {
                if active {
                    d.bg(color(t, "list.activeSelectionBackground"))
                        .text_color(color(t, "list.activeSelectionForeground"))
                } else {
                    d.bg(color(t, "list.inactiveSelectionBackground"))
                }
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                    wb.show_search_context_menu(Some(row), ev.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                wb.open_search_row(row, ev.click_count() >= 2, window, cx)
            }));
        let Some(s) = s else { return base };
        match row {
            ResultRow::File(fi) => {
                let Some(f) = s.results.get(fi) else {
                    return base;
                };
                let collapsed = s.collapsed.contains(&f.path);
                let name = folder::folder_name(&f.path);
                let dir = f
                    .path
                    .parent()
                    .map(|p| match &self.folder {
                        Some(root) => p
                            .strip_prefix(root)
                            .map(|r| r.display().to_string())
                            .unwrap_or_else(|_| folder::tildify(p)),
                        None => folder::tildify(p),
                    })
                    .unwrap_or_default();
                let count: usize = f.matches.iter().map(|m| m.ranges.len()).sum();
                base.child(div().flex_none().w(px(l::tree_indent(0))))
                    .child(
                        div()
                            .debug_selector(move || format!("search-twistie-{ix}"))
                            .flex_none()
                            .w(px(l::TREE_TWISTIE_WIDTH))
                            .mr(px(l::TREE_TWISTIE_PADDING))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .debug_selector(move || format!("search-chevron-{ix}"))
                                    .relative()
                                    .left(px(l::TREE_TWISTIE_SHIFT))
                                    .child(icon(
                                        if collapsed {
                                            Icon::ChevronRight
                                        } else {
                                            Icon::ChevronDown
                                        },
                                        px(16.),
                                        fg,
                                    )),
                            ),
                    )
                    .child(file_icon(&f.path, 13., fg, cx))
                    .child(div().flex_none().child(name))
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
                            .debug_selector(move || format!("search-count-{fi}"))
                            .flex_none()
                            .mr(px(4.))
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
            ResultRow::Match(fi, li, ri) => {
                let Some(m) = s.results.get(fi).and_then(|f| f.matches.get(li)) else {
                    return base;
                };
                let replace = s
                    .replace_visible
                    .then(|| s.replace.read(cx).text().to_string());
                // One level in, with the (empty) twistie's space.
                base.child(div().flex_none().w(px(l::tree_indent(1)
                    + l::TREE_TWISTIE_WIDTH
                    + l::TREE_TWISTIE_PADDING)))
                    .child(
                        div()
                            .debug_selector(move || format!("search-preview-{ix}"))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(match_preview(m, ri, replace.as_deref(), cx)),
                    )
            }
        }
    }
}

/// The match row's text: up to 26 chars before (cut at a word, `…`), the match
/// highlighted, the rest of the line; with Replace open, the match struck through and the
/// replacement after it.
/// Chars before a match `lcut` looks at: enough for its cut at a word boundary, so a row
/// costs the same however far into a long line its match is.
const PREVIEW_LOOK_BACK: usize = PREVIEW_BEFORE + 256;

/// `lcut(before, 26, '…')` over the end of `before` only.
fn preview_before(before: &str) -> String {
    match before.char_indices().rev().nth(PREVIEW_LOOK_BACK) {
        None => search::lcut(before, PREVIEW_BEFORE, "…"),
        Some((i, c)) => {
            let cut = search::lcut(&before[i + c.len_utf8()..], PREVIEW_BEFORE, "…");
            if cut.starts_with('…') {
                cut
            } else {
                format!("…{}", cut.trim_start())
            }
        }
    }
}

/// Select `range` of line `line` (a search match) in `view` and scroll it into view.
fn select_line_range(
    view: &Entity<nv_editor_view::EditorView>,
    line: u32,
    range: Range<usize>,
    cx: &mut App,
) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |e| {
            let rope = e.rope();
            if (line as usize) < rope.len_lines() {
                let start = rope.line_to_byte(line as usize);
                e.select_and_reveal(start + range.start..start + range.end);
            }
        })
    });
}

fn match_preview(m: &LineMatch, ri: usize, replace: Option<&str>, cx: &App) -> StyledText {
    let t = cx.theme();
    let line = &m.text;
    // Every match has a place in the preview; a missing one shows the text unhighlighted.
    let Some(r) = m.preview_range(ri) else {
        return StyledText::new(line.clone());
    };
    let (start, end) = (r.start, r.end);
    let before = preview_before(&line[..start]);
    let matched = &line[start..end];
    let after: String = line[end..].chars().take(PREVIEW_AFTER).collect();
    let mut text = before.clone();
    let mut highlights = Vec::new();
    let match_start = text.len();
    text.push_str(matched);
    let find_bg: Hsla = color(t, "editor.findMatchHighlightBackground");
    match replace {
        Some(with) => {
            highlights.push((
                match_start..text.len(),
                gpui::HighlightStyle {
                    background_color: Some(color(t, "diffEditor.removedTextBackground")),
                    strikethrough: Some(gpui::StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
            ));
            let at = text.len();
            text.push_str(with);
            if !with.is_empty() {
                highlights.push((
                    at..text.len(),
                    gpui::HighlightStyle {
                        background_color: Some(color(t, "diffEditor.insertedTextBackground")),
                        ..Default::default()
                    },
                ));
            }
        }
        None => highlights.push((
            match_start..text.len(),
            gpui::HighlightStyle {
                background_color: Some(find_bg),
                ..Default::default()
            },
        )),
    }
    text.push_str(&after);
    StyledText::new(SharedString::from(text)).with_highlights(highlights)
}

pub fn register_search_commands(reg: &mut Registry<AppHandler>) {
    menu::register_menu_commands(reg);
    register(
        reg,
        "workbench.view.search",
        "Show Search",
        Some("View"),
        Workbench::show_search,
    );
    register(
        reg,
        "workbench.action.findInFiles",
        "Find in Files",
        Some("Search"),
        Workbench::find_in_files,
    );
    let toggles: [(&str, &str, SearchToggle); 4] = [
        ("toggleSearchCaseSensitive", "Toggle Case Sensitive", |s| {
            s.match_case = !s.match_case
        }),
        ("toggleSearchWholeWord", "Toggle Whole Word", |s| {
            s.whole_word = !s.whole_word
        }),
        ("toggleSearchRegex", "Toggle Use Regular Expression", |s| {
            s.regex = !s.regex
        }),
        ("toggleSearchPreserveCase", "Toggle Preserve Case", |s| {
            s.preserve_case = !s.preserve_case
        }),
    ];
    for (id, title, f) in toggles {
        register(reg, id, title, Some("Search"), move |wb, window, cx| {
            // The options are the view's: set them even before it was first shown.
            wb.ensure_search(window, cx);
            wb.toggle_search_option(f, cx)
        });
    }
    register(
        reg,
        "search.action.replaceAll",
        "Replace All",
        Some("Search"),
        Workbench::replace_all_in_search,
    );
    register(
        reg,
        "search.action.refreshSearchResults",
        "Refresh",
        Some("Search"),
        |wb, _, cx| wb.run_search(cx),
    );
    register(
        reg,
        "search.action.clearSearchResults",
        "Clear Search Results",
        Some("Search"),
        |wb, _, cx| {
            if let Some(s) = &wb.search {
                let q = s.query.clone();
                q.update(cx, |i, cx| i.set_text("", cx));
            }
            wb.run_search(cx);
        },
    );
    register(
        reg,
        "search.action.collapseSearchResults",
        "Collapse All",
        Some("Search"),
        |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.collapsed = s.results.iter().map(|f| f.path.clone()).collect();
            }
            cx.notify();
        },
    );
    register(
        reg,
        "workbench.action.search.toggleQueryDetails",
        "Toggle Query Details",
        Some("Search"),
        |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.details_visible = !s.details_visible;
            }
            cx.notify();
        },
    );
    register(
        reg,
        "search.action.focusNextSearchResult",
        "Focus Next Search Result",
        Some("Search"),
        |wb, w, cx| wb.step_search_result(true, w, cx),
    );
    register(
        reg,
        "search.action.focusPreviousSearchResult",
        "Focus Previous Search Result",
        Some("Search"),
        |wb, w, cx| wb.step_search_result(false, w, cx),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file rewritten between Replace All's load and its save keeps the rewrite (X1-M6).
    #[test]
    fn replace_on_disk_does_not_overwrite_a_file_that_changed_since_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note");
        std::fs::write(&path, "foo here\n").unwrap();
        let query = TextQuery {
            pattern: "foo".into(),
            is_regex: false,
            match_case: true,
            whole_word: false,
        };
        let re = search::compile(&query).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let f = FileResult {
            path: path.clone(),
            matches: search::search_text(&text, &re, 100).unwrap(),
        };
        let job = ReplaceAll {
            query,
            files: vec![f.clone()],
            untitled: HashMap::new(),
            with: "bar".into(),
            preserve_case: false,
            limit_hit: false,
        };
        // Someone else rewrites the file after it was read.
        let rewrite = || std::fs::write(&path, "foo here, and a longer line\n").unwrap();
        let err = replace_in_file(&re, &job, &f, &rewrite).expect_err("stale");
        assert!(err.contains("changed on disk"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "foo here, and a longer line\n"
        );
        // Untouched meanwhile, it is replaced.
        std::fs::write(&path, "foo here\n").unwrap();
        assert_eq!(
            replace_in_file(&re, &job, &f, &|| {}),
            Ok(Some((1, "bar".to_string())))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "bar here\n");
    }

    /// The part of a line before a match reads as `lcut` of all of it, looking only at
    /// its end.
    #[test]
    fn the_text_before_a_match_is_cut_from_its_end_only() {
        for before in ["short ", "  the quick brown fox jumps over the lazy dog "] {
            assert_eq!(
                preview_before(before),
                search::lcut(before, PREVIEW_BEFORE, "…")
            );
        }
        let long = "word ".repeat(100_000);
        assert_eq!(
            preview_before(&long),
            search::lcut(&long, PREVIEW_BEFORE, "…")
        );
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            preview_before(&long);
        }
        assert!(
            t.elapsed() < std::time::Duration::from_millis(500),
            "{:?}",
            t.elapsed()
        );
    }
}
