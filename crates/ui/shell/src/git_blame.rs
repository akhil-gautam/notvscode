//! Git blame (the Git extension's blame status bar item and editor decoration). The active
//! file's blame is read once per (file, HEAD commit) and kept in a small LRU, never read
//! again for an edit: a line the text changed is found in HEAD through the quick diff's
//! changes (the same ones that draw the gutter), and the lookup is a bisection. A line that
//! differs from the index is `Not Committed Yet`; one that differs from HEAD but not from the
//! index is `Not Committed Yet (Staged)`.
//!
//! The status bar item (right side, priority 200) shows the template for the first cursor's
//! line; with `git.blame.editorDecoration.enabled` the editor shows the other template after
//! the end of every distinct cursor line, in `git.blame.editorDecorationForeground`.
use crate::{
    documents::DocId,
    git_settings::StoreSource,
    quick_diff::{DocChanges, Locate},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_editor_view::{DecorationOwner, InjectSide, InjectStyle, InlineDecoration};
use nv_scm::{
    BlameSettings,
    blame::{BlameHunk, BlameIndex, format_template},
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::Arc,
};

const OWNER: DecorationOwner = DecorationOwner::GIT_BLAME;
/// Files whose blame is kept (the extension keeps 100 per repository).
const CACHE_FILES: usize = 100;
const NOT_COMMITTED: &str = "Not Committed Yet";
const NOT_COMMITTED_STAGED: &str = "Not Committed Yet (Staged)";
/// `margin: 0 0 0 50px` of the annotation, as the spaces that fill it.
const MARGIN_PX: f32 = 50.0;

struct Blame {
    hunks: Vec<BlameHunk>,
    index: BlameIndex,
}

/// A file's blame as of one commit, computed with or without `git.blame.ignoreWhitespace`.
type Key = (PathBuf, String, bool);

/// What the item and the decoration say about one line.
enum Line {
    Committed(usize),
    NotCommitted,
    Staged,
}

struct StatusInfo {
    text: String,
    tooltip: String,
    /// Where a click goes: the file, the commit that last changed the line and its subject.
    open: Option<(PathBuf, String, String)>,
}

#[derive(PartialEq)]
struct SyncKey {
    doc: DocId,
    version: u64,
    selections: Vec<(usize, usize)>,
    changes_epoch: u64,
    head: String,
    settings: BlameSettings,
    blames: u64,
}

#[derive(Default)]
pub(crate) struct BlameState {
    /// Most recently used first.
    cache: VecDeque<(Key, Arc<Blame>)>,
    ignore_whitespace: bool,
    /// Blame being read, by document: an older read's result is dropped.
    loading: HashMap<DocId, Key>,
    /// Bumped when a blame arrives or the cache is dropped.
    blames: u64,
    last: Option<SyncKey>,
    /// What the status item shows, for the active document.
    status: Option<StatusInfo>,
    /// The document the annotation is on.
    decorated: Option<DocId>,
    /// How many times `git blame` was started (it is never started for an edit).
    reads: u64,
    /// The changes of a working-tree diff tab's text against its index side, by tab and
    /// layout generation.
    diff_changes: Option<(DocId, u64, Arc<DocChanges>)>,
}

impl BlameState {
    fn get(&mut self, key: &Key) -> Option<Arc<Blame>> {
        let at = self.cache.iter().position(|(k, _)| k == key)?;
        let entry = self.cache.remove(at)?;
        let blame = entry.1.clone();
        self.cache.push_front(entry);
        Some(blame)
    }

    fn put(&mut self, key: Key, blame: Arc<Blame>) {
        self.cache.retain(|(k, _)| *k != key);
        self.cache.push_front((key, blame));
        self.cache.truncate(CACHE_FILES);
    }
}

impl Workbench {
    /// How many times `git blame` was started.
    pub fn git_blame_reads(&self) -> u64 {
        self.git_blame.reads
    }

    fn blame_settings(&self) -> BlameSettings {
        BlameSettings::read(&StoreSource(&self.settings))
    }

    /// The status bar item for the active editor, if blame has something to say.
    pub(crate) fn git_blame_status_entry(&self) -> Option<crate::statusbar::StatusEntry> {
        let info = self.git_blame.status.as_ref()?;
        Some(crate::statusbar::StatusEntry {
            id: "git.blame",
            name: "Git Blame Information",
            align: crate::statusbar::Align::Right,
            priority: 200.,
            text: format!("$(git-commit) {}", info.text),
            tooltip: Some(info.tooltip.clone()),
            command: info.open.is_some().then_some("git.viewCommit"),
            kind: crate::statusbar::Kind::Standard,
        })
    }

    /// Bring the item and the annotation up to date with the active editor. Called after
    /// every editor event: it costs a comparison unless the file, its text, its selections,
    /// its diff, HEAD or a setting changed.
    pub(crate) fn git_blame_sync(&mut self, cx: &mut Context<Self>) {
        let settings = self.blame_settings();
        if settings.ignore_whitespace != self.git_blame.ignore_whitespace {
            // The keys tell the two modes apart, so blame computed the other way is never
            // used; it only waits to be evicted.
            self.git_blame.ignore_whitespace = settings.ignore_whitespace;
            self.git_blame.blames += 1;
        }
        self.git_blame_diff_changes(cx);
        let Some(target) = self.blame_target(&settings, cx) else {
            self.git_blame_clear(cx);
            return;
        };
        let key = SyncKey {
            doc: target.doc,
            version: target.version,
            selections: target.selections.clone(),
            changes_epoch: self.quick_diffs.changes_epoch(),
            head: target.head.clone(),
            settings: settings.clone(),
            blames: self.git_blame.blames,
        };
        if self.git_blame.last.as_ref() == Some(&key) {
            return;
        }
        // Only a move of the cursor shows `Not Committed Yet` (the bundle's quirk): after an
        // editor switch or a fresh diff such a line has nothing to show.
        let from_selection = self.git_blame.last.as_ref().is_some_and(|l| {
            l.doc == key.doc && l.version == key.version && l.selections != key.selections
        });
        self.git_blame.last = Some(key);
        let blame_key = (
            target.path.clone(),
            target.head.clone(),
            settings.ignore_whitespace,
        );
        let blame = match self.git_blame.get(&blame_key) {
            Some(b) => Some(b),
            None => {
                self.git_blame_load(target.doc, blame_key, cx);
                None
            }
        };
        let Some(changes) = target
            .changes
            .clone()
            .or_else(|| self.quick_diffs.changes_for(target.doc, target.version))
        else {
            // The diff for this text is still to come, and tells us again; until then the bundle
            // has nothing to say (GE 746396).
            self.git_blame_hide(cx);
            return;
        };
        let staged = target.changes.is_none() && self.quick_diffs.has_staged(target.doc);
        let now = now_seconds();
        let line_of = |row: u32| line_at(row, &changes, staged, blame.as_deref(), from_selection);
        let first = target.rows.first().copied().unwrap_or(0);
        let hide =
            !from_selection && target.selections.len() == 1 && target.selections[0] == (0, 0);
        self.git_blame.status = (settings.status_bar_enabled && !hide)
            .then(|| {
                let line = line_of(first)?;
                Some(status_info(
                    &line,
                    blame.as_deref(),
                    &settings.status_bar_template,
                    settings.short_hash_length,
                    now,
                    &target.path,
                ))
            })
            .flatten();
        let decorations: Vec<InlineDecoration> = if settings.decoration_enabled && !hide {
            let margin = "\u{a0}".repeat((MARGIN_PX / (target.font_size * 0.6)).ceil() as usize);
            target
                .rows
                .iter()
                .zip(&target.line_ends)
                .filter_map(|(row, end)| {
                    let line = line_of(*row)?;
                    let (text, tooltip) = annotation(
                        &line,
                        blame.as_deref(),
                        &settings.decoration_template,
                        settings.short_hash_length,
                        now,
                    );
                    Some(InlineDecoration {
                        offset: *end,
                        side: InjectSide::After,
                        text: format!("{margin}{text}").into(),
                        style: InjectStyle::Annotation,
                        tooltip: tooltip
                            .filter(|_| !settings.decoration_disable_hover)
                            .map(Into::into),
                        on_click: None,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.git_blame_decorate(target.doc, decorations, cx);
    }

    /// Show `decorations` in the cursor view of `doc` (the active editor) and nowhere else:
    /// the other views of it, and the document that had them, are cleared (GE 748992).
    fn git_blame_decorate(
        &mut self,
        doc: DocId,
        decorations: Vec<InlineDecoration>,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.git_blame.decorated.filter(|d| *d != doc) {
            self.git_blame_undecorate(old, cx);
        }
        let Some(d) = self.doc(doc) else { return };
        let cursor = d.cursor_view().clone();
        let views: Vec<_> = d.views().map(|(_, v)| v.clone()).collect();
        let had = self.git_blame.decorated == Some(doc);
        if decorations.is_empty() && !had {
            return;
        }
        for view in views {
            let ours = view == cursor;
            view.update(cx, |v, cx| {
                v.set_inline_decorations(
                    OWNER,
                    if ours {
                        decorations.clone()
                    } else {
                        Vec::new()
                    },
                    cx,
                )
            });
        }
        self.git_blame.decorated = (!decorations.is_empty()).then_some(doc);
    }

    fn git_blame_undecorate(&mut self, id: DocId, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc(id) {
            doc.for_each_view(cx, |v, cx| v.set_inline_decorations(OWNER, Vec::new(), cx));
        }
        if self.git_blame.decorated == Some(id) {
            self.git_blame.decorated = None;
        }
    }

    /// Nothing to say about the active editor for now: no item, no annotation.
    fn git_blame_hide(&mut self, cx: &mut Context<Self>) {
        self.git_blame.status = None;
        if let Some(id) = self.git_blame.decorated {
            self.git_blame_undecorate(id, cx);
        }
    }

    /// No file to blame: nothing shows.
    fn git_blame_clear(&mut self, cx: &mut Context<Self>) {
        self.git_blame.last = None;
        self.git_blame_hide(cx);
    }

    pub(crate) fn git_blame_closed(&mut self, id: DocId) {
        self.git_blame.loading.remove(&id);
        if self.git_blame.decorated == Some(id) {
            self.git_blame.decorated = None;
        }
    }

    /// The active editor, if it is a file that blame can be had for.
    fn blame_target(&self, settings: &BlameSettings, cx: &Context<Self>) -> Option<Target> {
        if !settings.status_bar_enabled && !settings.decoration_enabled {
            return None;
        }
        let repo = self.scm.repository()?;
        let head = self.scm.state()?.head.commit.clone()?;
        let active = self.active_document()?;
        if active.diff.is_some() {
            return self.diff_blame_target(head, cx);
        }
        let doc = Some(active)
            .filter(|d| d.pane.is_none() && d.virtual_name.is_none())
            .filter(|d| !d.loading)?;
        let path = doc.path.clone().filter(|p| p.starts_with(repo.root()))?;
        let view = doc.cursor_view().read(cx);
        let editor = view.editor();
        let rope = editor.rope();
        let ranges = editor.selections().ranges();
        let selections: Vec<(usize, usize)> = ranges.iter().map(|r| (r.anchor, r.head)).collect();
        let mut rows: Vec<u32> = Vec::new();
        for r in ranges {
            rows.push(rope.byte_to_line(r.head) as u32);
        }
        // The item follows the first selection; the annotation every distinct line.
        let first = rows[0];
        rows.sort_unstable();
        rows.dedup();
        rows.retain(|r| *r != first);
        rows.insert(0, first);
        let line_ends = rows
            .iter()
            .map(|r| rope.line_range(*r as usize).end)
            .collect();
        let language = editor.language().id;
        Some(Target {
            doc: doc.id,
            path,
            head,
            version: editor.version(),
            selections,
            rows,
            line_ends,
            font_size: self
                .settings
                .for_language(language)
                .editor
                .font_size
                .max(1.0),
            changes: None,
        })
    }

    /// Fill `diff_changes` for the active tab when it is an Index to working tree diff: the
    /// changes of its text against the index side, from the layout (the tab has no quick diff).
    fn git_blame_diff_changes(&mut self, cx: &Context<Self>) {
        let Some(d) = self
            .active_document()
            .filter(|d| d.diff.as_ref().is_some_and(is_working_diff))
        else {
            self.git_blame.diff_changes = None;
            return;
        };
        let (id, de) = (d.id, d.diff.as_ref().expect("checked").editor.read(cx));
        let generation = de.generation();
        if self
            .git_blame
            .diff_changes
            .as_ref()
            .is_some_and(|(i, g, _)| *i == id && *g == generation)
        {
            return;
        }
        let changes = match (&de.laid.base, &de.laid.modified_source) {
            (Some(base), Some(working)) => Some(Arc::new(DocChanges {
                version: generation,
                index_text: None,
                index: Some(crate::quick_diff::LineMap::new(nv_scm::diff::diff(
                    base,
                    working,
                    nv_scm::diff::DiffOptions::default(),
                ))),
                head: None,
            })),
            _ => None,
        };
        self.git_blame.diff_changes = changes.map(|c| (id, generation, c));
    }

    /// The modified side of an Index to working tree diff tab is the file as it is: blame
    /// goes by the file's lines, shown on the pane's rows. (Deviation: `git:` documents, the
    /// staged and commit diffs' modified sides, are not blamed, and a file with staged
    /// changes is blamed as if it had none.)
    fn diff_blame_target(&self, head: String, cx: &Context<Self>) -> Option<Target> {
        let doc = self.active_document().filter(|d| !d.loading)?;
        let d = doc.diff.as_ref().filter(|d| is_working_diff(d))?;
        let (_, generation, changes) = self.git_blame.diff_changes.clone()?;
        let de = d.editor.read(cx);
        let pane = if de.inline {
            &de.laid.inline
        } else {
            &de.laid.modified
        };
        let view = de.modified.read(cx);
        let editor = view.editor();
        let rope = editor.rope();
        let ranges = editor.selections().ranges();
        let selections: Vec<(usize, usize)> = ranges.iter().map(|r| (r.anchor, r.head)).collect();
        // The file's line of a pane row; padding and removed rows are not in the file.
        let file_row = |row: usize| {
            let r = pane.rows.get(row)?;
            matches!(
                r.kind,
                nv_scm::layout::RowKind::Unchanged | nv_scm::layout::RowKind::Inserted
            )
            .then_some(r.number? - 1)
        };
        let mut pane_rows: Vec<usize> = ranges.iter().map(|r| rope.byte_to_line(r.head)).collect();
        let first = *pane_rows.first()?;
        pane_rows.sort_unstable();
        pane_rows.dedup();
        pane_rows.retain(|r| *r != first);
        pane_rows.insert(0, first);
        let (rows, line_ends): (Vec<u32>, Vec<usize>) = pane_rows
            .iter()
            .filter_map(|r| Some((file_row(*r)?, rope.line_range(*r).end)))
            .unzip();
        if rows.is_empty() {
            return None;
        }
        let language = editor.language().id;
        Some(Target {
            doc: doc.id,
            path: d.change.file.clone(),
            head,
            version: generation,
            selections,
            rows,
            line_ends,
            font_size: self
                .settings
                .for_language(language)
                .editor
                .font_size
                .max(1.0),
            changes: Some(changes),
        })
    }

    /// Read the blame of `key` in the background.
    fn git_blame_load(&mut self, doc: DocId, key: Key, cx: &mut Context<Self>) {
        if self.git_blame.loading.get(&doc) == Some(&key) {
            return;
        }
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        self.git_blame.loading.insert(doc, key.clone());
        self.git_blame.reads += 1;
        let scope = self.git_log_scope();
        let task = {
            let (path, commit, ignore_whitespace) = key.clone();
            cx.background_executor().spawn(async move {
                scope.run(|| repo.blame(&path, Some(&commit), ignore_whitespace))
            })
        };
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let result = task.await;
            let _ = this.update(cx, |wb, cx| {
                if wb.git_blame.loading.get(&doc) != Some(&key) {
                    return;
                }
                wb.git_blame.loading.remove(&doc);
                // A file git cannot blame (untracked, new) is the empty blame: it is not
                // asked again before HEAD moves.
                let hunks = match result {
                    Ok(Some(hunks)) => hunks,
                    Ok(None) => Vec::new(),
                    Err(err) => {
                        tracing::warn!(%err, "git blame failed");
                        Vec::new()
                    }
                };
                let index = BlameIndex::new(&hunks);
                wb.git_blame.put(key, Arc::new(Blame { hunks, index }));
                wb.git_blame.blames += 1;
                wb.git_blame_sync(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// `git.blame.toggleStatusBarItem` and `git.blame.toggleEditorDecoration`: flip the
    /// setting in the user's file (a value that is the default leaves it).
    pub(crate) fn git_blame_toggle(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::{settings::Change, settings_commands::DirtyPolicy};
        use nv_settings::editor_model::Scope;
        let now = self.blame_settings();
        // The extension's defaults: the item on, the annotation off.
        let (on, default) = if key == "git.blame.statusBarItem.enabled" {
            (now.status_bar_enabled, true)
        } else {
            (now.decoration_enabled, false)
        };
        let value = serde_json::Value::Bool(!on);
        let change = if !on == default {
            Change::Remove(key.to_string())
        } else {
            Change::Set(key.to_string(), value)
        };
        let _ = self.write_setting(Scope::User, &change, DirtyPolicy::Refuse, window, cx);
    }

    /// `git.viewCommit` (the item's click): the file as the commit that last changed the line
    /// left it, against the commit's first parent (the empty tree for a root commit), titled
    /// `{hash} - {subject}`. The bundle opens the multi-diff of the whole commit; that waits
    /// for the multi-diff carry.
    pub(crate) fn git_blame_open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::diff_editor::{Change, Side};
        let Some((file, hash, subject)) =
            self.git_blame.status.as_ref().and_then(|s| s.open.clone())
        else {
            return;
        };
        let short: String = hash
            .chars()
            .take(self.blame_settings().short_hash_length)
            .collect();
        let commit = hash.clone();
        self.run_git_result(
            None,
            move |repo| repo.first_parent_or_empty(&commit),
            move |wb, parent, window, cx| {
                let Ok(parent) = parent else { return };
                let change = Change {
                    title: format!("{short} - {subject}"),
                    head_path: file.clone(),
                    file,
                    original: Some(Side::Commit(parent)),
                    modified: Side::Commit(hash),
                };
                wb.open_change(change, nv_workspace::OpenMode::Preview, window, cx);
            },
            window,
            cx,
        );
    }
}

fn is_working_diff(d: &crate::diff_editor::DiffDoc) -> bool {
    use crate::diff_editor::Side;
    d.change.modified == Side::WorkingTree && d.change.original == Some(Side::Index)
}

struct Target {
    doc: DocId,
    path: PathBuf,
    head: String,
    version: u64,
    selections: Vec<(usize, usize)>,
    /// The first selection's line, then the other distinct lines, ascending.
    rows: Vec<u32>,
    /// Where each of `rows` ends in the decorated view (a diff pane has rows of its own).
    line_ends: Vec<usize>,
    font_size: f32,
    /// The changes of a diff tab's modified side; none for a file tab (the quick diff's).
    changes: Option<Arc<DocChanges>>,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// What `row` of the working text is: found through the diff's changes, never by a scan.
fn line_at(
    row: u32,
    changes: &DocChanges,
    staged: bool,
    blame: Option<&Blame>,
    from_selection: bool,
) -> Option<Line> {
    let index = changes.index.as_ref()?;
    let head_row = match index.locate(row) {
        Locate::Changed => return from_selection.then_some(Line::NotCommitted),
        Locate::Same(r) if !staged => r,
        Locate::Same(_) => match changes.head.as_ref()?.locate(row) {
            Locate::Changed => return Some(Line::Staged),
            Locate::Same(r) => r,
        },
    };
    let hunk = blame?.index.hunk_at(head_row)?;
    Some(Line::Committed(hunk))
}

fn status_info(
    line: &Line,
    blame: Option<&Blame>,
    template: &str,
    short: usize,
    now: i64,
    path: &std::path::Path,
) -> StatusInfo {
    match line {
        Line::NotCommitted | Line::Staged => StatusInfo {
            text: if matches!(line, Line::Staged) {
                NOT_COMMITTED_STAGED
            } else {
                NOT_COMMITTED
            }
            .to_string(),
            tooltip: "Git Blame Information".to_string(),
            open: None,
        },
        Line::Committed(i) => {
            let h = &blame.expect("a committed line has a blame").hunks[*i];
            StatusInfo {
                text: format_template(template, h, short, now),
                tooltip: hover_text(h, short, now),
                open: Some((path.to_path_buf(), h.hash.clone(), h.summary.clone())),
            }
        }
    }
}

/// `getBlameInformationHover`, as far as plain text goes: the author, the relative and the
/// long date, the full message and the short hash. The status bar tooltip and the
/// annotation's hover are this one text.
fn hover_text(h: &BlameHunk, short: usize, now: i64) -> String {
    format!(
        "{} <{}>, {} ({})\n\n{}\n\n{}",
        h.author_name,
        h.author_email,
        format_template("${authorDateAgo}", h, short, now),
        format_template("${authorDate}", h, short, now),
        h.summary,
        format_template("${hashShort}", h, short, now)
    )
}

/// The annotation's text and hover for a line.
fn annotation(
    line: &Line,
    blame: Option<&Blame>,
    template: &str,
    short: usize,
    now: i64,
) -> (String, Option<String>) {
    match line {
        Line::NotCommitted => (NOT_COMMITTED.to_string(), None),
        Line::Staged => (NOT_COMMITTED_STAGED.to_string(), None),
        Line::Committed(i) => {
            let h = &blame.expect("a committed line has a blame").hunks[*i];
            (
                format_template(template, h, short, now),
                Some(hover_text(h, short, now)),
            )
        }
    }
}

/// `COMMANDS`' palette gates: the git extension's `commandPalette` conditions.
const BASE: &str = "config.git.enabled && !git.missing && gitOpenRepositoryCount != 0";

/// Id, title and palette condition (`None`: always listed; `Some("false")`: never).
pub const COMMANDS: &[(&str, &str, Option<&str>)] = &[
    (
        "git.stageSelectedRanges",
        "Stage Selected Ranges",
        Some("scheme-file"),
    ),
    (
        "git.revertSelectedRanges",
        "Revert Selected Ranges",
        Some("scheme-file"),
    ),
    (
        "git.unstageSelectedRanges",
        "Unstage Selected Ranges",
        Some("scheme-git"),
    ),
    (
        "git.blame.toggleStatusBarItem",
        "Toggle Git Blame Status Bar Item",
        None,
    ),
    (
        "git.blame.toggleEditorDecoration",
        "Toggle Git Blame Editor Decoration",
        None,
    ),
    ("git.viewCommit", "Open Commit", Some("false")),
];

/// The condition of a gate; the toggles have no `commandPalette` entry and are always listed.
fn when_of(gate: &str) -> String {
    match gate {
        "false" => "false".into(),
        "scheme-file" => format!("{BASE} && resourceScheme == file"),
        _ => format!("{BASE} && resourceScheme == git"),
    }
}

pub fn is_blame_command(id: &str) -> bool {
    COMMANDS.iter().any(|(c, _, _)| *c == id)
}

/// Whether the palette lists `id` under `ctx`.
pub fn palette_lists(id: &str, ctx: &nv_keymap::ContextKeys) -> bool {
    use nv_keymap::WhenExpr;
    use std::sync::OnceLock;
    static PARSED: OnceLock<HashMap<&'static str, WhenExpr>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        COMMANDS
            .iter()
            .filter_map(|(id, _, gate)| Some((*id, WhenExpr::parse(&when_of((*gate)?)).ok()?)))
            .collect()
    });
    match COMMANDS.iter().find(|(c, _, _)| *c == id) {
        Some((_, _, None)) => true,
        Some(_) => parsed.get(id).is_some_and(|e| e.eval(ctx)),
        None => false,
    }
}

pub fn register_git_blame_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::scm::register;
    register(
        reg,
        "git.stageSelectedRanges",
        "Stage Selected Ranges",
        Some("Git"),
        |wb, w, cx| wb.git_stage_selected_ranges(w, cx),
    );
    register(
        reg,
        "git.revertSelectedRanges",
        "Revert Selected Ranges",
        Some("Git"),
        |wb, w, cx| wb.git_revert_selected_ranges(w, cx),
    );
    register(
        reg,
        "git.unstageSelectedRanges",
        "Unstage Selected Ranges",
        Some("Git"),
        |wb, w, cx| wb.git_unstage_selected_ranges(w, cx),
    );
    register(
        reg,
        "git.blame.toggleStatusBarItem",
        "Toggle Git Blame Status Bar Item",
        Some("Git"),
        |wb, w, cx| wb.git_blame_toggle("git.blame.statusBarItem.enabled", w, cx),
    );
    register(
        reg,
        "git.blame.toggleEditorDecoration",
        "Toggle Git Blame Editor Decoration",
        Some("Git"),
        |wb, w, cx| wb.git_blame_toggle("git.blame.editorDecoration.enabled", w, cx),
    );
    register(
        reg,
        "git.viewCommit",
        "Open Commit",
        Some("Git"),
        |wb, w, cx| wb.git_blame_open_commit(w, cx),
    );
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn the_tooltip_and_the_annotation_hover_are_one_text() {
        let hunk = BlameHunk {
            hash: "abcdef0123456789abcdef0123456789abcdef01".into(),
            author_name: "Ann".into(),
            author_email: "ann@example.com".into(),
            author_time: 1_700_000_000,
            summary: "Fix the thing".into(),
            ranges: vec![0..1],
        };
        let blame = Blame {
            index: BlameIndex::new(std::slice::from_ref(&hunk)),
            hunks: vec![hunk],
        };
        let now = 1_700_000_100;
        let line = Line::Committed(0);
        let status = status_info(&line, Some(&blame), "${subject}", 7, now, "a".as_ref());
        let (_, hover) = annotation(&line, Some(&blame), "${subject}", 7, now);
        let tip = status.tooltip;
        assert_eq!(hover.as_deref(), Some(tip.as_str()));
        assert!(tip.starts_with("Ann <ann@example.com>, "), "{tip}");
        assert!(
            tip.contains("Fix the thing") && tip.ends_with("abcdef0"),
            "{tip}"
        );
        // The relative and the long date.
        assert!(tip.contains("now") || tip.contains("ago"), "{tip}");
        assert!(tip.contains("M)"), "{tip}");
        assert_eq!(status.open.unwrap().2, "Fix the thing");
    }
}
