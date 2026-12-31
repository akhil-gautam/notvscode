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
use gpui::{Context, EntityId, Window};
use nv_command::{CommandId, CommandMeta};
use nv_editor_view::{DecorationOwner, InjectSide, InjectStyle, InlineDecoration};
use nv_scm::{
    BlameSettings,
    blame::{BlameHunk, BlameIndex, format_template},
    timeline::LogEntry,
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

const OWNER: DecorationOwner = DecorationOwner::GIT_BLAME;
/// Files whose blame is kept (the extension keeps 100 per repository).
const CACHE_FILES: usize = 100;
/// Commits kept for hovers before the cache starts over.
const COMMIT_CACHE: usize = 200;
const NOT_COMMITTED: &str = "Not Committed Yet";
const NOT_COMMITTED_STAGED: &str = "Not Committed Yet (Staged)";
/// `margin: 0 0 0 50px` of the annotation, as the spaces that fill it.
const MARGIN_PX: f32 = 50.0;

pub(crate) struct Blame {
    pub(crate) hunks: Vec<BlameHunk>,
    index: BlameIndex,
}

/// A file's blame as of one commit, computed with or without `git.blame.ignoreWhitespace`.
type Key = (PathBuf, String, bool);

/// A blame, and what it says of each row that was asked about.
pub(crate) type BlamedRows = (Arc<Blame>, Vec<(u32, Line)>);

/// What the item and the decoration say about one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Committed(usize),
    NotCommitted,
    Staged,
}

/// The commands the hover's links run (`isTrusted.enabledCommands` of the bundle's hover).
const HOVER_COMMANDS: [&str; 5] = [
    "notvscode.git.showCommit",
    "notvscode.git.openLineOnHost",
    "git.viewCommit",
    "git.copyContentToClipboard",
    "workbench.action.openSettings",
];

/// A rest on an annotation, waiting for the commit's log.
struct HoverReq {
    id: DocId,
    view: gpui::Entity<nv_editor_view::EditorView>,
    offset: usize,
    epoch: u64,
    short: usize,
    hover: Hover,
}

/// The commit behind one annotation and the file it was read for.
#[derive(Clone)]
struct Hover {
    hunk: BlameHunk,
    file: PathBuf,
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
    /// Focus moving between two views of one document with equal selections moves the
    /// annotation.
    view: EntityId,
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
    /// What each annotation says when hovered, in the order of the decorations.
    hovers: Vec<Option<Hover>>,
    /// Commits as the log read them for a hover (`None`: the log had none), by hash.
    commits: HashMap<String, Option<LogEntry>>,
    /// A hover's log is running.
    log_inflight: bool,
    /// The latest rest that came while a log ran: it goes when that one lands.
    log_queued: Option<HoverReq>,
    /// How many hover logs were started.
    logs: u64,
    /// How many times `git blame` was started (it is never started for an edit).
    reads: u64,
    /// The changes of a working-tree diff tab's text against its index side, by tab and
    /// layout generation.
    diff_changes: Option<(DocId, u64, Arc<DocChanges>)>,
    /// The tab and layout generation whose changes are being computed.
    diff_pending: Option<(DocId, u64)>,
    /// How many of those diffs were started.
    diffs: u64,
    /// The blame shown beside an editor, by its view, and what it was last told of.
    pub(crate) strips: HashMap<EntityId, gpui::Entity<crate::git_annotate::BlameStrip>>,
    strips_seen: (u64, u64),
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

    /// Bring the item and the annotation up to date as if nothing had been synced, for tests.
    #[doc(hidden)]
    pub fn git_blame_resync_for_test(&mut self, cx: &mut Context<Self>) {
        self.git_blame.last = None;
        self.git_blame_sync(cx);
    }

    /// How many `git log` reads annotation hovers started.
    pub fn git_blame_logs(&self) -> u64 {
        self.git_blame.logs
    }

    /// Hold the one hover log read open with no git call behind it (a rest meanwhile waits),
    /// or release it: the rest that waited is served, as when the real read finishes. For tests.
    #[doc(hidden)]
    pub fn hold_blame_log_for_test(
        &mut self,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if held {
            self.git_blame.log_inflight = true;
            return;
        }
        self.git_blame.log_inflight = false;
        if let Some(next) = self.git_blame.log_queued.take() {
            self.git_blame_hover_ready(next, window, cx);
        }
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
        self.git_strips_tell(cx);
        let settings = self.blame_settings();
        if settings.ignore_whitespace != self.git_blame.ignore_whitespace {
            // The keys tell the two modes apart, so blame computed the other way is never
            // used; it only waits to be evicted.
            self.git_blame.ignore_whitespace = settings.ignore_whitespace;
            self.git_blame.blames += 1;
        }
        self.git_blame_diff_changes(&settings, cx);
        let Some(target) = self.blame_target(&settings, cx) else {
            self.git_blame_clear(cx);
            return;
        };
        let key = SyncKey {
            doc: target.doc,
            view: target.view,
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
        let (decorations, hovers): (Vec<InlineDecoration>, Vec<Option<Hover>>) =
            if settings.decoration_enabled && !hide {
                let margin =
                    "\u{a0}".repeat((MARGIN_PX / (target.font_size * 0.6)).ceil() as usize);
                target
                    .rows
                    .iter()
                    .zip(&target.line_ends)
                    .filter_map(|(row, end)| {
                        let line = line_of(*row)?;
                        let (text, hunk) = annotation(
                            &line,
                            blame.as_deref(),
                            &settings.decoration_template,
                            settings.short_hash_length,
                            now,
                        );
                        let hover = hunk
                            .filter(|_| !settings.decoration_disable_hover)
                            .map(|h| Hover {
                                hunk: h.clone(),
                                file: target.path.clone(),
                            });
                        Some((
                            InlineDecoration {
                                offset: *end,
                                side: InjectSide::After,
                                text: format!("{margin}{text}").into(),
                                style: InjectStyle::Annotation,
                                // A marker: the hover is built when the pointer rests (the shell
                                // asks the commit's message and stat then).
                                tooltip: hover.as_ref().map(|_| "blame".into()),
                                on_click: None,
                            },
                            hover,
                        ))
                    })
                    .unzip()
            } else {
                (Vec::new(), Vec::new())
            };
        self.git_blame.hovers = hovers;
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
            self.git_blame.hovers.clear();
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
        self.git_authors.remove(&id);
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
            view: doc.cursor_view().entity_id(),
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
    /// changes of its text against the index side (the tab has no quick diff). The diff runs
    /// in the background, once per layout of the tab, and not at all while both blame
    /// settings are off; until it lands the tab has no blame (the changes are never stale).
    fn git_blame_diff_changes(&mut self, settings: &BlameSettings, cx: &mut Context<Self>) {
        let Some(d) = self
            .active_document()
            .filter(|d| d.diff.as_ref().is_some_and(is_working_diff))
            .filter(|_| settings.status_bar_enabled || settings.decoration_enabled)
        else {
            self.git_blame.diff_changes = None;
            self.git_blame.diff_pending = None;
            return;
        };
        let (id, de) = (d.id, d.diff.as_ref().expect("checked").editor.read(cx));
        let generation = de.generation();
        if self
            .git_blame
            .diff_changes
            .as_ref()
            .is_some_and(|(i, g, _)| *i == id && *g == generation)
            || self.git_blame.diff_pending == Some((id, generation))
        {
            return;
        }
        self.git_blame.diff_changes = None;
        let (Some(base), Some(working)) = (de.laid.base.clone(), de.laid.modified_source.clone())
        else {
            self.git_blame.diff_pending = None;
            return;
        };
        self.git_blame.diff_pending = Some((id, generation));
        self.git_blame.diffs += 1;
        let task = cx.background_executor().spawn(async move {
            Arc::new(DocChanges {
                version: generation,
                index_text: None,
                index: Some(crate::quick_diff::LineMap::new(nv_scm::diff::diff(
                    &base,
                    &working,
                    nv_scm::diff::DiffOptions::default(),
                ))),
                head: None,
            })
        });
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let changes = task.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                // The tab moved on (another layout, another tab, blame off): this is stale.
                if wb.git_blame.diff_pending != Some((id, generation)) {
                    return;
                }
                wb.git_blame.diff_pending = None;
                wb.git_blame.diff_changes = Some((id, generation, changes));
                wb.git_blame.blames += 1;
                wb.git_blame_sync(cx);
            })
            .await;
        })
        .detach();
    }

    /// How many diffs of a working-tree tab's text blame started.
    pub fn git_blame_diffs(&self) -> u64 {
        self.git_blame.diffs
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
            view: de.modified.entity_id(),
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
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let result = task.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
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
            })
            .await;
        })
        .detach();
    }

    /// The strips and the authors follow the blame and the text's changes.
    fn git_strips_tell(&mut self, cx: &mut Context<Self>) {
        self.git_authors_sync(cx);
        let now = (self.git_blame.blames, self.quick_diffs.changes_epoch());
        if self.git_blame.strips_seen == now {
            return;
        }
        self.git_blame.strips_seen = now;
        for strip in self.git_blame.strips.values() {
            strip.update(cx, |_, cx| cx.notify());
        }
    }

    pub(crate) fn git_line_key(&self, id: DocId) -> Option<Key> {
        let root = self.scm.repository()?.root();
        let head = self.scm.state()?.head.commit.clone()?;
        let doc = self
            .doc(id)
            .filter(|d| d.diff.is_none() && d.pane.is_none() && !d.loading)?;
        let path = doc.path.clone().filter(|p| p.starts_with(root))?;
        Some((path, head, self.git_blame.ignore_whitespace))
    }

    /// Reads the blame of `id` when it is not there yet.
    pub(crate) fn git_blame_want(&mut self, id: DocId, cx: &mut Context<Self>) {
        if let Some(key) = self.git_line_key(id)
            && self.git_blame.get(&key).is_none()
        {
            self.git_blame_load(id, key, cx);
        }
    }

    /// The blame of `id` at HEAD, when it was read.
    pub(crate) fn git_blame_of(&self, id: DocId) -> Option<Arc<Blame>> {
        let key = self.git_line_key(id)?;
        let blame = self.git_blame.cache.iter().find(|(k, _)| *k == key);
        blame.map(|(_, b)| b.clone())
    }

    /// Who last changed each of `rows` of the text `id` has now; `None` while that is being
    /// worked out.
    pub(crate) fn git_blame_rows(
        &self,
        id: DocId,
        version: u64,
        rows: impl Iterator<Item = u32>,
    ) -> Option<BlamedRows> {
        let blame = self.git_blame_of(id)?;
        let changes = self.quick_diffs.changes_for(id, version)?;
        let staged = self.quick_diffs.has_staged(id);
        let found: Vec<_> = rows
            .map(|row| (row, line_at(row, &changes, staged, Some(&blame), true)))
            .collect();
        // The empty line a file ended with is nobody's; once text follows it, it came with that.
        let lines = (0..found.len())
            .filter_map(|i| {
                let (row, line) = found[i];
                let after = || found.get(i + 1)?.1.filter(|l| *l == Line::NotCommitted);
                Some((row, line.or_else(after)?))
            })
            .collect();
        Some((blame, lines))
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

    /// The pointer rests on an annotation: its hover is the commit's markdown (the log gives
    /// the whole message and the line totals), shown after `editor.hover.delay`. `false` when
    /// the item is not an annotation.
    pub(crate) fn git_blame_hover(
        &mut self,
        id: DocId,
        from: EntityId,
        item: Option<(DecorationOwner, usize)>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((owner, index)) = item else {
            return false;
        };
        if owner != OWNER {
            return false;
        }
        let Some(hover) = self.git_blame.hovers.get(index).cloned().flatten() else {
            self.hover_new_wait();
            return true;
        };
        let Some(view) = self.doc(id).and_then(|d| d.view_by_id(from)).cloned() else {
            return true;
        };
        let language = view.read(cx).editor().language().id;
        let delay = Duration::from_millis(self.settings.for_language(language).editor.hover.delay);
        let short = self.blame_settings().short_hash_length;
        let epoch = self.hover_new_wait();
        let req = HoverReq {
            id,
            view,
            offset,
            epoch,
            short,
            hover,
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                wb.git_blame_hover_ready(req, window, cx)
            })
            .await;
        })
        .detach();
        true
    }

    /// The pointer has rested: show the commit's hover. The log (message and line totals) runs
    /// in the background without a status refresh, one at a time and kept per commit; a rest
    /// on another commit while one runs waits its turn (only the latest waits), and until the
    /// log is there the blame's subject stands for the message.
    fn git_blame_hover_ready(
        &mut self,
        req: HoverReq,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.hover_wait_is_current(req.epoch) {
            return;
        }
        let hash = req.hover.hunk.hash.clone();
        if let Some(entry) = self.git_blame.commits.get(&hash).cloned() {
            return self.git_blame_hover_show(req, entry.as_ref(), cx);
        }
        if !self.git_allowed() || self.scm.repository().is_none() {
            return self.git_blame_hover_show(req, None, cx);
        }
        if self.git_blame.log_inflight {
            self.git_blame.log_queued = Some(req);
            return;
        }
        self.git_blame.log_inflight = true;
        self.git_blame.logs += 1;
        let want = hash.clone();
        self.run_git_read(
            move |repo| repo.commit_by_hash(&want),
            move |wb, log, window, cx| {
                wb.git_blame.log_inflight = false;
                let entry = log.ok().flatten();
                if wb.git_blame.commits.len() >= COMMIT_CACHE {
                    wb.git_blame.commits.clear();
                }
                wb.git_blame.commits.insert(hash, entry.clone());
                // The pointer may have moved on meanwhile: the entry is kept, not shown.
                if wb.hover_wait_is_current(req.epoch) {
                    wb.git_blame_hover_show(req, entry.as_ref(), cx);
                }
                if let Some(next) = wb.git_blame.log_queued.take() {
                    wb.git_blame_hover_ready(next, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn git_blame_hover_show(
        &mut self,
        req: HoverReq,
        entry: Option<&LogEntry>,
        cx: &mut Context<Self>,
    ) {
        let md = hover_markdown(&req.hover.hunk, entry, req.short, now_seconds());
        // Trusted for these three commands and no other; what the commit message says is
        // escaped as well, so it can never make a link.
        let row = crate::hover::HoverRow {
            text: md,
            markdown: true,
            trust: crate::markdown_view::LinkTrust::commands(&HOVER_COMMANDS),
        };
        // The blame alone: the bundle's blame hover provider merges with the other hovers
        // at the line's end, which is ACCEPTED (final review B-8 part 2).
        self.hover_show_text(req.id, req.view, req.offset, Vec::new(), vec![row], cx);
    }

    /// `git.viewCommit` (the item's click): the file as the commit that last changed the line
    /// left it, against the commit's first parent (the empty tree for a root commit), titled
    /// `{hash} - {subject}`. The bundle opens the multi-diff of the whole commit; that waits
    /// for the multi-diff carry.
    pub(crate) fn git_blame_open_commit(
        &mut self,
        hash: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::diff_editor::{Change, Side};
        // A hover's link names its commit; the item's click is the first cursor's line.
        let named = hash.as_ref().and_then(|hash| {
            self.git_blame
                .hovers
                .iter()
                .flatten()
                .find(|h| h.hunk.hash == *hash)
                .map(|h| (h.file.clone(), hash.clone(), h.hunk.summary.clone()))
        });
        // A hash that no annotation of the editor has is not a commit of ours: nothing opens.
        if hash.is_some() && named.is_none() {
            return;
        }
        let Some((file, hash, subject)) =
            named.or_else(|| self.git_blame.status.as_ref().and_then(|s| s.open.clone()))
        else {
            return;
        };
        let short: String = hash
            .chars()
            .take(self.blame_settings().short_hash_length)
            .collect();
        let commit = hash.clone();
        self.run_git_read(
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
    /// The view the selections and the annotation are of (the cursor view of a file).
    view: EntityId,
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

/// The status bar item's tooltip as plain text (the bundle's is the same markdown as the
/// annotation's hover; the status bar shows plain text only): the author, the relative and
/// the long date, the subject and the short hash.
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

/// The annotation's text and the commit it hovers for a line.
fn annotation<'a>(
    line: &Line,
    blame: Option<&'a Blame>,
    template: &str,
    short: usize,
    now: i64,
) -> (String, Option<&'a BlameHunk>) {
    match line {
        Line::NotCommitted => (NOT_COMMITTED.to_string(), None),
        Line::Staged => (NOT_COMMITTED_STAGED.to_string(), None),
        Line::Committed(i) => {
            let h = &blame.expect("a committed line has a blame").hunks[*i];
            (format_template(template, h, short, now), Some(h))
        }
    }
}

/// `encodeURIComponent`.
fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `appendText`: the characters markdown would take as syntax, escaped.
fn escape_markdown(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\`*_{}[]()#+-!~<>&|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The `Co-authored-by:` trailers of a message, as (name, email): any line, any case
/// (the bundle's `/^Co-authored-by:\s*(.+?)\s*<(.+?)>/gim`).
fn co_authors(message: &str) -> Vec<(String, String)> {
    const KEY: &str = "co-authored-by:";
    message
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let head = l.get(..KEY.len())?;
            if !head.eq_ignore_ascii_case(KEY) {
                return None;
            }
            let (name, email) = l[KEY.len()..].trim().rsplit_once('<')?;
            let email = email.trim_end().strip_suffix('>')?;
            Some((name.trim().to_string(), email.to_string()))
        })
        .collect()
}

/// `mailto:` for a link: the characters that would end or break the markdown destination are
/// percent-encoded (an address is data, never markup).
fn mailto(email: &str) -> String {
    let mut out = String::from("mailto:");
    for b in email.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'@+".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `getBlameInformationHover` (GE 742450) as markdown: the author, the relative and the long
/// date, the co-authors, the whole message, the commit's line totals and the Open Commit,
/// Copy Commit Hash and Open Settings links. `entry` is the commit as the log reads it (its
/// message and stat); without it the blame's subject stands for the message. Not built: the
/// avatar, and the codicons before the author, the date and the links (the markdown view has
/// no icon syntax), so the links are words.
fn hover_markdown(h: &BlameHunk, entry: Option<&LogEntry>, short: usize, now: i64) -> String {
    let mut md = format!(
        "[**{}**]({}), {} ({})\n\n",
        escape_markdown(&h.author_name),
        mailto(&h.author_email),
        escape_markdown(&format_template("${authorDateAgo}", h, short, now)),
        escape_markdown(&format_template("${authorDate}", h, short, now)),
    );
    let message = entry.map_or(h.summary.as_str(), |e| e.message.as_str());
    for (name, email) in co_authors(message) {
        md.push_str(&format!(
            "[**{}**]({}) _(Co-author)_\n\n",
            escape_markdown(&name),
            mailto(&email)
        ));
    }
    // The message is text, never markup: each line escaped, a line break a paragraph break.
    md.push_str(
        &message
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .split('\n')
            .map(escape_markdown)
            .collect::<Vec<_>>()
            .join("\n\n"),
    );
    md.push_str("\n\n---\n\n");
    if let Some(stat) = entry.and_then(|e| e.short_stat) {
        let plural = |n: u32, one: &str, many: &str| {
            if n == 1 {
                one.to_string()
            } else {
                many.to_string()
            }
        };
        let mut parts = vec![format!(
            "{} {}",
            stat.files,
            plural(stat.files, "file changed", "files changed")
        )];
        if stat.insertions > 0 {
            parts.push(format!(
                "{} {}(+)",
                stat.insertions,
                plural(stat.insertions, "insertion", "insertions")
            ));
        }
        if stat.deletions > 0 {
            parts.push(format!(
                "{} {}(-)",
                stat.deletions,
                plural(stat.deletions, "deletion", "deletions")
            ));
        }
        md.push_str(&parts.join(", "));
        md.push_str("\n\n---\n\n");
    }
    let hash = encode_component(&format!("[\"{}\"]", h.hash));
    let shown: String = h.hash.chars().take(short).collect();
    md.push_str(&format!(
        "[{shown}](command:git.viewCommit?{hash} \"Open Commit\") [Copy](command:git.copyContentToClipboard?{hash} \"Copy Commit Hash\") [Show in Git](command:notvscode.git.showCommit?{hash} \"Show the Commit in the Git Tab\") [Open on Web](command:notvscode.git.openLineOnHost \"Open This Line on the Host\") | [Settings](command:workbench.action.openSettings?{} \"Open Settings\")",
        encode_component("[\"git.blame\"]")
    ));
    md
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
    (
        "git.copyContentToClipboard",
        "Copy Commit Hash",
        Some("false"),
    ),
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
    // The hover's links carry the commit: `["<hash>"]` (the bundle's arguments are the
    // repository, the hash and the repository again, and only the first one reaches a handler).
    reg.register(
        CommandMeta {
            id: CommandId("git.viewCommit"),
            title: "Open Commit",
            category: Some("Git"),
        },
        Rc::new(|args, _window, cx| {
            let hash = args.0.as_str().map(str::to_string);
            Workbench::update_active(cx, move |wb, w, cx| wb.git_blame_open_commit(hash, w, cx));
        }),
    )
    .expect("unique");
    reg.register(
        CommandMeta {
            id: CommandId("notvscode.git.showCommit"),
            title: "Show Commit in the Git Tab",
            category: Some("Git"),
        },
        Rc::new(|args, _window, cx| {
            let named = args.0.as_str().map(str::to_string);
            Workbench::update_active(cx, move |wb, w, cx| {
                // Without a commit it is the one of the cursor's line.
                let line = || Some(wb.git_blame.status.as_ref()?.open.as_ref()?.1.clone());
                if let Some(hash) = named.or_else(line) {
                    wb.git_show_commit(hash, w, cx);
                }
            });
        }),
    )
    .expect("unique");
    reg.register(
        CommandMeta {
            id: CommandId("git.copyContentToClipboard"),
            title: "Copy Commit Hash",
            category: Some("Git"),
        },
        Rc::new(|args, _window, cx| {
            if let Some(text) = args.0.as_str() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
            }
        }),
    )
    .expect("unique");
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn hunk() -> BlameHunk {
        BlameHunk {
            hash: "abcdef0123456789abcdef0123456789abcdef01".into(),
            author_name: "Ann *B*".into(),
            author_email: "ann@example.com".into(),
            author_time: 1_700_000_000,
            summary: "Fix the thing".into(),
            ranges: vec![0..1],
        }
    }

    #[test]
    fn the_status_tooltip_is_plain_text_and_the_open_target_is_the_commit() {
        let hunk = hunk();
        let blame = Blame {
            index: BlameIndex::new(std::slice::from_ref(&hunk)),
            hunks: vec![hunk],
        };
        let now = 1_700_000_100;
        let line = Line::Committed(0);
        let status = status_info(&line, Some(&blame), "${subject}", 7, now, "a".as_ref());
        let tip = status.tooltip;
        assert!(tip.starts_with("Ann *B* <ann@example.com>, "), "{tip}");
        assert!(
            tip.contains("Fix the thing") && tip.ends_with("abcdef0"),
            "{tip}"
        );
        assert_eq!(status.open.unwrap().2, "Fix the thing");
        let (_, hunk) = annotation(&line, Some(&blame), "${subject}", 7, now);
        assert_eq!(hunk.unwrap().summary, "Fix the thing");
    }

    #[test]
    fn the_hover_is_markdown_with_the_commands_links() {
        let h = hunk();
        let entry = LogEntry {
            hash: h.hash.clone(),
            author_name: h.author_name.clone(),
            author_email: h.author_email.clone(),
            author_date: h.author_time,
            commit_date: h.author_time,
            parents: Vec::new(),
            refs: String::new(),
            message: "Fix the thing\n\nBody ![x](y)\n\nCo-authored-by: Bob <bob@example.com>"
                .into(),
            short_stat: Some(nv_scm::timeline::ShortStat {
                files: 2,
                insertions: 1,
                deletions: 3,
            }),
        };
        let md = hover_markdown(&h, Some(&entry), 7, 1_700_000_100);
        assert!(
            md.starts_with("[**Ann \\*B\\***](mailto:ann@example.com), "),
            "{md}"
        );
        assert!(
            md.contains("[**Bob**](mailto:bob@example.com) _(Co-author)_"),
            "{md}"
        );
        // Blank lines of the message are paragraph breaks: its lines stay apart, escaped.
        assert!(md.contains("Fix the thing\n"), "{md}");
        assert!(md.contains("Body \\!\\[x\\]\\(y\\)"), "{md}");
        assert!(
            md.contains("2 files changed, 1 insertion(+), 3 deletions(-)"),
            "{md}"
        );
        let hash = "%5B%22abcdef0123456789abcdef0123456789abcdef01%22%5D";
        assert!(
            md.contains(&format!(
                "[abcdef0](command:git.viewCommit?{hash} \"Open Commit\")"
            )),
            "{md}"
        );
        assert!(
            md.contains(&format!(
                "(command:git.copyContentToClipboard?{hash} \"Copy Commit Hash\")"
            )),
            "{md}"
        );
        assert!(
            md.ends_with(
                "(command:workbench.action.openSettings?%5B%22git.blame%22%5D \"Open Settings\")"
            ),
            "{md}"
        );
        // Without the log: the subject stands for the message and there is no stat.
        let md = hover_markdown(&h, None, 7, 1_700_000_100);
        assert!(md.contains("Fix the thing\n\n---\n\n[abcdef0]"), "{md}");
    }

    #[test]
    fn a_commit_message_cannot_make_a_link_or_a_co_author_of_another_case() {
        let mut h = hunk();
        h.author_email = "a)b@example.com".into();
        let entry = LogEntry {
            hash: h.hash.clone(),
            author_name: h.author_name.clone(),
            author_email: "a)b@example.com".into(),
            author_date: h.author_time,
            commit_date: h.author_time,
            parents: Vec::new(),
            refs: String::new(),
            message: "[x](command:workbench.action.terminal.sendSequence?%7B%7D) \
                      <command:workbench.action.reloadWindow>\nCO-AUTHORED-BY: Eve <eve@example.com>"
                .into(),
            short_stat: None,
        };
        let md = hover_markdown(&h, Some(&entry), 7, 1_700_000_100);
        // Only the five links of ours are command links.
        assert_eq!(md.matches("](command:").count(), 5, "{md}");
        assert!(!md.replace("\\<", "").contains("<command:"), "{md}");
        // The address cannot end its own link.
        assert!(md.contains("(mailto:a%29b@example.com)"), "{md}");
        // `CO-AUTHORED-BY:` on a line of its own is a co-author too.
        assert!(
            md.contains("[**Eve**](mailto:eve@example.com) _(Co-author)_"),
            "{md}"
        );
    }
}
