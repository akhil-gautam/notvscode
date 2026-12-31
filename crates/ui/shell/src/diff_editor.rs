//! The diff editor (VS Code's `DiffEditorWidget`, opened by `git.openChange` and a Source
//! Control row's click): the original on the left and the modified on the right, both
//! read-only, their rows aligned with padding, scrolled together; or one inline pane
//! (`diffEditor.renderSideBySide` off, `toggle.diff.renderSideBySide`). Alt+F5 and
//! Shift+Alt+F5 go from change to change. It is refreshed with the repository's status.
use crate::{
    documents::update_workbench, globals::ThemeExt, theme_ext::color, workbench::Workbench,
};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div, prelude::FluentBuilder, px, relative,
};
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{
    EditorStyle, EditorView,
    plan::{Decorations, LineKind, TextKind},
};
use nv_fs::FileMeta;
use nv_scm::{
    GroupKind, Repository, Resource, Rev, Status,
    diff::{self, DiffOptions},
    layout::{self, DiffPane, RowKind},
};
use nv_text::{Buffer, LineEnding};
use nv_workspace::OpenMode;
use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

/// `LC.ENTIRE_DIFF_OVERVIEW_WIDTH`: the overview ruler's two 15px lanes at the right.
pub const DIFF_OVERVIEW_WIDTH: f32 = 30.0;
/// `diffEditor.splitViewDefaultRatio`: the original's share of the width.
pub const SPLIT_RATIO: f32 = 0.5;
/// How long typing pauses before a compare tab follows the edit: every edit restarts the wait,
/// so the diff runs once the typing has stopped (a trailing debounce). The bundle's diff editor
/// reschedules its content-changed signal on a 200 ms `RunOnceScheduler` (WB ~2085465).
pub const DIFF_FOLLOW_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

/// A side of a change: a git version, or the file in the working tree (its open editor's
/// text if any), or (the compare commands) the file as it is on disk, another file, or a
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Head,
    Index,
    WorkingTree,
    /// `change.file` as it is on disk, whatever its open editor holds.
    Disk,
    /// Another file, read from disk.
    File(PathBuf),
    /// A text with no file behind it: the clipboard, as it was when the compare opened.
    Text(String),
    /// An open document's text as it is now, whatever the tab holds: an untitled editor, or a
    /// file's. The pane follows the document as it is edited.
    Doc(crate::documents::DocId),
    /// `change.file` in a commit (`git show <rev>:<path>`): the Timeline's `je(uri, ref)`. The
    /// version a commit holds never changes, so it is read once, like HEAD.
    Commit(String),
}

/// What a diff tab compares: `file`'s `original` and `modified` sides (HEAD read at
/// `head_path`, the name before a rename), titled like VS Code's `getTitle`. With no
/// `original` it is one read-only editor on `modified` (VS Code opens the right resource
/// alone when a change has no left one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub file: PathBuf,
    pub head_path: PathBuf,
    pub original: Option<Side>,
    pub modified: Side,
    pub title: String,
}

impl Change {
    /// Two sides compared (a text compare editor), not one version shown.
    pub fn compares(&self) -> bool {
        self.original.is_some()
    }

    /// A side is a git version: the diff needs the repository.
    pub fn needs_git(&self) -> bool {
        [Some(&self.modified), self.original.as_ref()]
            .into_iter()
            .flatten()
            .any(|s| matches!(s, Side::Head | Side::Index | Side::Commit(_)))
    }
}

/// VS Code's `getLeftResource`, `getRightResource` and `getTitle` for a resource of group
/// `kind`. `None` where VS Code opens the file itself: untracked, intent-to-add and
/// conflicted files.
pub fn change_for(kind: GroupKind, r: &Resource) -> Option<Change> {
    let name = r
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (original, modified, title) = match (kind, r.status) {
        (GroupKind::Index, Status::IndexModified | Status::IndexRenamed) => {
            (Some(Side::Head), Side::Index, "Index")
        }
        (GroupKind::Index, Status::IndexAdded) => (None, Side::Index, "Index"),
        // Both deletions show the file at HEAD.
        (GroupKind::Index, Status::IndexDeleted) | (GroupKind::WorkingTree, Status::Deleted) => {
            (None, Side::Head, "Deleted")
        }
        (GroupKind::WorkingTree, Status::Modified) => {
            (Some(Side::Index), Side::WorkingTree, "Working Tree")
        }
        (GroupKind::WorkingTree, Status::TypeChanged) => {
            (Some(Side::Head), Side::WorkingTree, "Type changed")
        }
        (GroupKind::WorkingTree, Status::IntentToRename) => {
            (Some(Side::Head), Side::WorkingTree, "Intent to add")
        }
        _ => return None,
    };
    Some(Change {
        file: r.path.clone(),
        head_path: r.original.clone().unwrap_or_else(|| r.path.clone()),
        original,
        modified,
        title: format!("{name} ({title})"),
    })
}

/// A diff tab's document: what it compares and the two panes (the document's own view is
/// the modified pane, or the inline one).
pub struct DiffDoc {
    pub change: Change,
    pub editor: Entity<DiffEditor>,
}

/// Both sides laid out side by side and inline.
#[derive(Clone, Debug, Default)]
pub struct Laid {
    pub original: DiffPane,
    pub modified: DiffPane,
    pub inline: DiffPane,
    /// The git text of the original side (HEAD or the index), kept so that following an edit of
    /// the working side never reads the blob again; a git state change reads it afresh. With
    /// `modified_source`, these are the two persistent extra copies a compare tab holds beyond
    /// its panes.
    pub base: Option<Arc<String>>,
    /// The text of the modified side when it is the index or the working tree, as read (line endings and all):
    /// the panes show it with padding rows and their own line endings, so the commands that
    /// write the index work from this.
    ///
    /// `None` when the side was not valid UTF-8 or could not be read: the commands that write
    /// the index or the file never work from text that is not the bytes' own.
    pub modified_source: Option<Arc<String>>,
    /// `base` is the original side's own text, not one with undecodable bytes replaced or a
    /// read that failed (a layout that did not read it has none, and `base` is `None`).
    pub base_exact: bool,
}

pub struct DiffEditor {
    pub original: Entity<EditorView>,
    /// The modified pane; inline or single, the only one.
    pub modified: Entity<EditorView>,
    pub inline: bool,
    /// One version shown, not compared ([`Change::compares`] is false).
    pub single: bool,
    pub laid: Laid,
    /// Where each pane was when last synced: one scrolled since moves the other.
    seen: [(f32, f32); 2],
    /// Bumped by each refresh; a slower, older read that lands later is dropped.
    generation: u64,
    /// Bumped each time the panes are shown; a pane edit found after a newer showing is
    /// dropped.
    shown: u64,
}

impl DiffEditor {
    /// How many times the tab was laid out again since it opened.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Copy a pane's scroll position to the other, clamped to that one's own range.
    fn sync_scroll(&mut self, cx: &mut Context<Self>) {
        if self.inline || self.single {
            return;
        }
        let now = [
            self.original.read(cx).scroll_position(),
            self.modified.read(cx).scroll_position(),
        ];
        let Some(moved) = (0..2).find(|&i| now[i] != self.seen[i]) else {
            return;
        };
        let other = if moved == 0 {
            &self.modified
        } else {
            &self.original
        };
        let landed = other.update(cx, |v, cx| v.set_scroll_position(now[moved], cx));
        self.seen = if moved == 0 {
            [now[0], landed]
        } else {
            [landed, now[1]]
        };
    }

    /// The shown pane's changes (rows) and its view: what change navigation moves through.
    fn changes(&self) -> (&[std::ops::Range<u32>], &Entity<EditorView>) {
        let pane = if self.inline {
            &self.laid.inline
        } else {
            &self.laid.modified
        };
        (&pane.changes, &self.modified)
    }
}

impl Render for DiffEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_scroll(cx);
        let t = cx.theme();
        if self.single {
            return div()
                .size_full()
                .flex()
                .bg(color(t, "editor.background"))
                .child(
                    div()
                        .debug_selector(|| "diff-modified".into())
                        .size_full()
                        .overflow_hidden()
                        .child(self.modified.clone()),
                );
        }
        // `.modern-ui ... .side-by-side .editor.modified{border-left:1px solid
        // var(--vscode-surface-border)}`; the original's `diffEditor.border` is unset.
        let border = color(t, "surface.border");
        let modified = div()
            .debug_selector(|| "diff-modified".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(self.modified.clone());
        div()
            .size_full()
            .flex()
            .bg(color(t, "editor.background"))
            .when(!self.inline, |d| {
                d.child(
                    div()
                        .debug_selector(|| "diff-original".into())
                        .flex_none()
                        .w(relative(SPLIT_RATIO))
                        .h_full()
                        .overflow_hidden()
                        .child(self.original.clone()),
                )
            })
            .child(if self.inline {
                modified
            } else {
                modified.border_l_1().border_color(border)
            })
            .child(
                div()
                    .debug_selector(|| "diff-overview".into())
                    .flex_none()
                    .w(px(DIFF_OVERVIEW_WIDTH))
                    .h_full(),
            )
    }
}

/// The texts of the open editors a change reads, taken on the UI thread before the sides are
/// read elsewhere: the editor of `change.file` (the working tree side), those of other files
/// named by a [`Side::File`], and those of [`Side::Doc`] documents.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub working: Option<Arc<String>>,
    pub files: Vec<(PathBuf, Arc<String>)>,
    pub docs: Vec<(crate::documents::DocId, Arc<String>)>,
}

/// The text of each open editor taken during one refresh, shared by every tab that reads it.
type Snapshots = HashMap<crate::documents::DocId, Arc<String>>;

/// A side's text and whether it is exact: undecodable bytes are replaced for display and a
/// side that could not be read is empty, and neither is exact. A missing version is empty and
/// exact. A live editor's text and a clipboard text are borrowed, not copied.
fn read_side<'a>(
    repo: Option<&Repository>,
    side: &'a Side,
    change: &Change,
    live: &'a Live,
) -> (Cow<'a, str>, bool) {
    let decode = |b: Vec<u8>| match String::from_utf8(b) {
        Ok(text) => (Cow::Owned(text), true),
        Err(e) => (
            Cow::Owned(String::from_utf8_lossy(e.as_bytes()).into_owned()),
            false,
        ),
    };
    let git = |read: Option<Result<Option<Vec<u8>>, nv_scm::ScmError>>| match read {
        Some(Ok(bytes)) => bytes.map_or((Cow::Borrowed(""), true), decode),
        Some(Err(err)) => {
            tracing::warn!(%err, "cannot read a diff side");
            (Cow::Borrowed(""), false)
        }
        None => (Cow::Borrowed(""), false),
    };
    // A file that is not there is empty; one that cannot be read is not exact.
    let file = |path: &Path| match std::fs::read(path) {
        Ok(bytes) => decode(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Cow::Borrowed(""), true),
        Err(_) => (Cow::Borrowed(""), false),
    };
    let held = |t: Option<&'a Arc<String>>| t.map(|t| (Cow::Borrowed(t.as_str()), true));
    match side {
        Side::Head => git(repo.map(|r| r.show(Rev::Head, &change.head_path))),
        Side::Index => git(repo.map(|r| r.show(Rev::Index, &change.file))),
        Side::Commit(rev) => git(repo.map(|r| r.show_at(rev, &change.file))),
        Side::WorkingTree => held(live.working.as_ref()).unwrap_or_else(|| file(&change.file)),
        Side::Disk => file(&change.file),
        Side::File(path) => held(live.files.iter().find(|(p, _)| p == path).map(|(_, t)| t))
            .unwrap_or_else(|| file(path)),
        Side::Text(text) => (Cow::Borrowed(text), true),
        Side::Doc(id) => held(live.docs.iter().find(|(d, _)| d == id).map(|(_, t)| t))
            .unwrap_or((Cow::Borrowed(""), true)),
    }
}

/// Both sides read and laid out (`diffEditor.ignoreTrimWhitespace`); a single version is
/// its text as it is. `base` is the original side's git text from an earlier layout of the
/// same change: with it, a git side is not read again.
fn lay_out(
    repo: Option<&Repository>,
    change: &Change,
    live: &Live,
    ignore_trim: bool,
    base: Option<Arc<String>>,
) -> Laid {
    let (modified, modified_exact) = read_side(repo, &change.modified, change, live);
    let Some(original) = &change.original else {
        let text = if modified.contains('\r') {
            modified.replace("\r\n", "\n")
        } else {
            modified.into_owned()
        };
        let pane = DiffPane {
            text,
            ..DiffPane::default()
        };
        return Laid {
            modified: pane.clone(),
            inline: pane,
            ..Laid::default()
        };
    };
    let mut base_exact = true;
    let base = match base {
        Some(b) => Some(b),
        None if matches!(original, Side::Head | Side::Index | Side::Commit(_)) => {
            // A commit's original side has the name from before a rename.
            let old = matches!(original, Side::Commit(_)).then(|| Change {
                file: change.head_path.clone(),
                ..change.clone()
            });
            let (text, exact) = read_side(repo, original, old.as_ref().unwrap_or(change), live);
            base_exact = exact;
            Some(Arc::new(text.into_owned()))
        }
        None => None,
    };
    let original = match &base {
        Some(b) => Cow::Borrowed(b.as_str()),
        None => read_side(repo, original, change, live).0,
    };
    let options = DiffOptions {
        ignore_trim_whitespace: ignore_trim,
        inner: true,
    };
    let changes = diff::diff(&original, &modified, options);
    let (left, right) = layout::side_by_side(&original, &modified, &changes);
    let modified_source = (modified_exact
        && matches!(change.modified, Side::Index | Side::WorkingTree))
    .then(|| Arc::new(modified.clone().into_owned()));
    Laid {
        base_exact,
        modified_source,
        original: left,
        modified: right,
        inline: layout::inline(&original, &modified, &changes),
        base,
    }
}

/// A pane's line backgrounds, numbers and signs, and its changed characters (removed on
/// removed rows, inserted elsewhere).
pub fn pane_decorations(pane: &DiffPane) -> Decorations {
    let mut lines: Vec<(std::ops::Range<u32>, LineKind)> = Vec::new();
    for (ix, row) in pane.rows.iter().enumerate() {
        let kind = match row.kind {
            RowKind::Unchanged => continue,
            RowKind::Removed => LineKind::Removed,
            RowKind::Inserted => LineKind::Inserted,
            RowKind::Padding => LineKind::Padding,
        };
        let ix = ix as u32;
        match lines.last_mut() {
            Some((range, k)) if *k == kind && range.end == ix => range.end += 1,
            _ => lines.push((ix..ix + 1, kind)),
        }
    }
    // Where each row starts in the pane's text.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(pane.text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let mut text: Vec<(std::ops::Range<usize>, TextKind)> = pane
        .highlights
        .iter()
        .map(|r| {
            let row = starts.partition_point(|&s| s <= r.start).saturating_sub(1);
            let removed = pane
                .rows
                .get(row)
                .is_some_and(|x| x.kind == RowKind::Removed);
            let kind = if removed {
                TextKind::Removed
            } else {
                TextKind::Inserted
            };
            (r.clone(), kind)
        })
        .collect();
    text.sort_by_key(|(r, _)| (r.start, r.end));
    Decorations {
        lines,
        text,
        numbers: Some(pane.rows.iter().map(|r| r.number).collect()),
        signs: true,
        ..Decorations::default()
    }
}

impl Workbench {
    /// A read-only editor for a pane of `file`'s diff, and its style: no minimap, no
    /// folding (`_adjustOptionsForSubEditor`). Both panes keep the glyph margin: only the
    /// original's is off, and only while the inline view hides it. A `single` version is
    /// a plain read-only editor.
    fn pane_editor(
        &self,
        pane: &DiffPane,
        file: &Path,
        single: bool,
        cx: &mut Context<Self>,
    ) -> (Editor, EditorStyle) {
        let language = self.language_for(file);
        let settings = self
            .settings
            .for_language(language.as_ref().map_or("plaintext", |l| l.config.id));
        let options = EditorOptions {
            read_only: true,
            tab_size: settings.editor.tab_size,
            insert_spaces: settings.editor.insert_spaces,
            large_file_optimizations: settings.editor.display.large_file_optimizations,
            ..EditorOptions::default()
        };
        let mut style = self.editor_style_for(&settings, cx);
        if !single {
            style.minimap = None;
            style.folding = false;
        }
        let mut editor = Editor::new(Buffer::new(&pane.text), language, options);
        crate::settings::apply_editor_options(&mut editor, &settings);
        (editor, style)
    }

    /// `diffEditor.renderSideBySide`, unless toggled this session.
    pub fn diff_side_by_side(&self) -> bool {
        self.diff_side_by_side
            .unwrap_or(self.settings.settings().diff_editor.render_side_by_side)
    }

    /// Show `diff`'s layout in its panes, side by side or inline, keeping the scroll row.
    /// With `keep` (a refresh, or the inline toggle) a pane whose text is unchanged keeps
    /// its editor, and one whose text changed moves its selections and scroll through the
    /// edit: that edit is found off the UI thread, and dropped if the panes were shown
    /// again meanwhile.
    fn show_panes(
        &self,
        diff: &Entity<DiffEditor>,
        file: &Path,
        keep: bool,
        cx: &mut Context<Self>,
    ) {
        let single = diff.read(cx).single;
        let inline = !single && !self.diff_side_by_side();
        // Back to side by side, the original pane takes the modified one's scroll.
        let align = !single && !inline && diff.read(cx).inline;
        let laid = diff.read(cx).laid.clone();
        let at = diff.read(cx).modified.read(cx).scroll_position();
        let panes = if single {
            vec![(diff.read(cx).modified.clone(), laid.modified)]
        } else if inline {
            vec![(diff.read(cx).modified.clone(), laid.inline)]
        } else {
            vec![
                (diff.read(cx).original.clone(), laid.original),
                (diff.read(cx).modified.clone(), laid.modified),
            ]
        };
        let shown = diff.update(cx, |d, _| {
            d.shown += 1;
            d.shown
        });
        let mut moved = Vec::new();
        for (view, pane) in panes {
            let (editor, style) = self.pane_editor(&pane, file, single, cx);
            let decorations = if single {
                Decorations::default()
            } else {
                pane_decorations(&pane)
            };
            let old = view.read(cx).editor().text();
            if keep && old != pane.text {
                moved.push((view, editor, style, decorations, old));
                continue;
            }
            view.update(cx, |v, cx| {
                if !keep {
                    v.set_editor(editor, cx);
                    v.set_scroll_position(at, cx);
                }
                show_pane_style(v, style, decorations, cx);
            });
        }
        if moved.is_empty() {
            set_inline(diff, inline, align, cx);
            return;
        }
        let texts: Vec<(String, String)> = moved
            .iter()
            .map(|(_, editor, _, _, old)| (old.clone(), editor.text()))
            .collect();
        let task = cx.background_executor().spawn(async move {
            texts
                .into_iter()
                .map(|(old, new)| {
                    let edits = diff::line_edits(&old, &new);
                    (old, new, edits)
                })
                .collect::<Vec<_>>()
        });
        let (diff, window) = (diff.clone(), self.window);
        cx.spawn(async move |_, cx| {
            let edits = task.await;
            // A busy app moves the panes a frame later.
            nv_widgets::busy::update_window_when_free(window, cx, |_, cx| {
                if diff.read(cx).shown != shown {
                    return;
                }
                for ((view, editor, style, decorations, _), (old, new, edits)) in
                    moved.into_iter().zip(edits)
                {
                    view.update(cx, |v, cx| {
                        if v.editor().text() == old {
                            let map = |p| map_offset(&old, &new, &edits, p);
                            v.replace_editor_keeping_view(editor, map, cx);
                        } else {
                            v.replace_editor_keeping_view(editor, |p| p, cx);
                        }
                        show_pane_style(v, style, decorations, cx);
                    });
                }
                set_inline(&diff, inline, align, cx);
            })
            .await;
        })
        .detach();
    }

    /// The open editors' texts `change` reads (see [`Live`]); a text taken for an earlier tab
    /// of the same refresh is shared, not copied again.
    fn live_texts(&self, change: &Change, snaps: &mut Snapshots, cx: &Context<Self>) -> Live {
        let mut snap = |id: crate::documents::DocId| {
            snaps
                .entry(id)
                .or_insert_with(|| {
                    Arc::new(
                        self.doc(id)
                            .map(|d| d.primary_view().read(cx).editor().text())
                            .unwrap_or_default(),
                    )
                })
                .clone()
        };
        let mut live = Live {
            working: self.open_doc(&change.file).map(&mut snap),
            ..Live::default()
        };
        for side in [Some(&change.modified), change.original.as_ref()]
            .into_iter()
            .flatten()
        {
            match side {
                Side::File(path) => {
                    if let Some(id) = self.open_doc(path) {
                        live.files.push((path.clone(), snap(id)));
                    }
                }
                Side::Doc(id) if self.doc(*id).is_some() => live.docs.push((*id, snap(*id))),
                _ => {}
            }
        }
        live
    }

    /// Whether `change` shows what document `id` holds (so an edit of it changes the diff).
    fn change_follows(&self, change: &Change, id: crate::documents::DocId) -> bool {
        let Some(doc) = self.doc(id) else {
            return false;
        };
        let path = doc.path.as_deref();
        [Some(&change.modified), change.original.as_ref()]
            .into_iter()
            .flatten()
            .any(|side| match side {
                Side::Doc(d) => *d == id,
                Side::WorkingTree => path.is_some_and(|p| p == change.file),
                Side::File(f) => path.is_some_and(|p| p == f),
                _ => false,
            })
    }

    /// An edit of document `id`: the diff tabs that show it are laid out again once the typing
    /// pauses (every edit restarts the wait), so a compare follows the live text. Only those
    /// tabs are laid out, and a git side is not read again.
    pub(crate) fn diffs_follow_edit(
        &mut self,
        id: crate::documents::DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .documents
            .iter()
            .filter_map(|d| d.diff.as_ref())
            .any(|d| self.change_follows(&d.change, id))
        {
            return;
        }
        if !self.diff_edited.contains(&id) {
            self.diff_edited.push(id);
        }
        self.diff_follow_generation += 1;
        let generation = self.diff_follow_generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DIFF_FOLLOW_DELAY).await;
            update_workbench(&this, cx, |wb, window, cx| {
                // A later edit restarted the wait and will run the refresh.
                if wb.diff_follow_generation == generation {
                    let edited = std::mem::take(&mut wb.diff_edited);
                    wb.refresh_diffs_following(&edited, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// The document open for `file`, if it has one (a diff tab is not one).
    pub(crate) fn open_doc(&self, file: &Path) -> Option<crate::documents::DocId> {
        self.documents
            .iter()
            .find(|d| {
                d.diff.is_none()
                    && !d.loading
                    && (d.key.as_deref() == Some(file) || d.path.as_deref() == Some(file))
            })
            .map(|d| d.id)
    }

    /// `git.openChange` and a Source Control row's click: the change's diff tab (the one
    /// already open, else a new one), or the file where VS Code opens it.
    pub fn open_resource(
        &mut self,
        kind: GroupKind,
        resource: Resource,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match change_for(kind, &resource) {
            Some(change) => self.open_change(change, mode, window, cx),
            None if resource.path.is_file() => self.open_path_with(resource.path, mode, window, cx),
            None => {}
        }
    }

    pub fn open_change(
        &mut self,
        change: Change,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.diff_doc(&change) {
            self.show_document(id, mode, window, cx);
            return;
        }
        let repo = self.scm.repository().cloned();
        if repo.is_none() && change.needs_git() {
            return;
        }
        let live = self.live_texts(&change, &mut Snapshots::new(), cx);
        let ignore_trim = self.settings.settings().diff_editor.ignore_trim_whitespace;
        let read = change.clone();
        let scope = self.git_log_scope();
        let task = cx.background_executor().spawn(async move {
            scope.run(|| lay_out(repo.as_ref(), &read, &live, ignore_trim, None))
        });
        cx.spawn_in(window, async move |this, cx| {
            let laid = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if let Some(id) = wb.diff_doc(&change) {
                    wb.show_document(id, mode, window, cx);
                    return;
                }
                wb.insert_diff(change, laid, mode, window, cx);
            })
            .await;
        })
        .detach();
    }

    pub(crate) fn diff_doc(&self, change: &Change) -> Option<crate::documents::DocId> {
        self.documents
            .iter()
            .find(|d| d.diff.as_ref().is_some_and(|x| x.change == *change))
            .map(|d| d.id)
    }

    pub(crate) fn insert_diff(
        &mut self,
        change: Change,
        laid: Laid,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let empty = DiffPane::default();
        let single = !change.compares();
        let (left, style) = self.pane_editor(&empty, &change.file, single, cx);
        let (right, _) = self.pane_editor(&empty, &change.file, single, cx);
        let id = self.insert_document(
            None,
            None,
            right,
            FileMeta::new_utf8(LineEnding::Lf),
            window,
            cx,
        );
        let Some(doc) = self.doc(id) else { return };
        let modified = doc.primary_view().clone();
        let original = cx.new(|cx| EditorView::new(left, style, window, cx));
        let editor = cx.new(|_| DiffEditor {
            original,
            modified,
            inline: false,
            single,
            laid,
            seen: [(0.0, 0.0); 2],
            generation: 0,
            shown: 0,
        });
        self.show_panes(&editor, &change.file, false, cx);
        self.set_diff(id, DiffDoc { change, editor }, cx);
        let replaced = self.groups.open(id, mode, None);
        self.drop_unshown(replaced);
        self.focus_active_editor(window, cx);
    }

    fn diff_editors(&self) -> Vec<(Change, Entity<DiffEditor>)> {
        self.documents
            .iter()
            .filter_map(|d| {
                d.diff
                    .as_ref()
                    .map(|x| (x.change.clone(), x.editor.clone()))
            })
            .collect()
    }

    /// With the status: each diff tab's sides are read and laid out again (the git sides too,
    /// since the repository changed), keeping each pane's cursor, selection and scroll.
    pub(crate) fn refresh_diffs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_where(|_, _| true, false, window, cx);
    }

    /// The diff tabs that show any of the edited documents `ids` are laid out again with the
    /// git sides they already hold: an edit changes the working side only.
    pub(crate) fn refresh_diffs_following(
        &mut self,
        ids: &[crate::documents::DocId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_where(
            |wb, change| ids.iter().any(|id| wb.change_follows(change, *id)),
            true,
            window,
            cx,
        );
    }

    fn refresh_where(
        &mut self,
        wanted: impl Fn(&Self, &Change) -> bool,
        keep_git_sides: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.scm.repository().cloned();
        let ignore_trim = self.settings.settings().diff_editor.ignore_trim_whitespace;
        let mut snaps = Snapshots::new();
        for (change, editor) in self.diff_editors() {
            if !wanted(self, &change) || repo.is_none() && change.needs_git() {
                continue;
            }
            let live = self.live_texts(&change, &mut snaps, cx);
            let repo = repo.clone();
            let read = change.clone();
            let (generation, base) = editor.update(cx, |d, _| {
                d.generation += 1;
                let base = keep_git_sides
                    .then(|| d.laid.base.clone().filter(|_| d.laid.base_exact))
                    .flatten();
                (d.generation, base)
            });
            let scope = self.git_log_scope();
            let task = cx.background_executor().spawn(async move {
                scope.run(|| lay_out(repo.as_ref(), &read, &live, ignore_trim, base))
            });
            cx.spawn_in(window, async move |this, cx| {
                let laid = task.await;
                update_workbench(&this, cx, |wb, _, cx| {
                    let current = editor.update(cx, |d, _| {
                        let current = d.generation == generation;
                        if current {
                            d.laid = laid;
                        }
                        current
                    });
                    if current {
                        wb.show_panes(&editor, &change.file, true, cx);
                    }
                })
                .await;
            })
            .detach();
        }
    }

    /// `toggle.diff.renderSideBySide`: every diff tab inline or side by side (VS Code writes
    /// `diffEditor.renderSideBySide`; here it lasts the session). The modified pane keeps
    /// its cursor and scroll on the same text, as VS Code keeps its editor; a single
    /// version is a plain editor, which it leaves alone.
    pub fn toggle_diff_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.diff_side_by_side = Some(!self.diff_side_by_side());
        for (change, editor) in self.diff_editors() {
            if !editor.read(cx).single {
                self.show_panes(&editor, &change.file, true, cx);
            }
        }
        self.focus_active_editor(window, cx);
    }

    /// Where editor commands and the clipboard go: a diff tab's original pane while it has
    /// focus, else the active document's view (VS Code acts on the focused sub-editor).
    ///
    /// The focus is read live from the window, never from a view's cached flag: that flag
    /// changes only when a frame is drawn, and a command can run before the next one (a
    /// context menu row gives the focus back and runs its command at once).
    pub fn focused_view(&self, window: &Window, cx: &gpui::App) -> Option<Entity<EditorView>> {
        // The text or its find widget, as the cached flag counts them.
        let live = |v: &Entity<EditorView>| v.read(cx).contains_focus_in(window, cx);
        // The Source Control input is a code editor of its own: with the focus there, the
        // editor commands (undo, cut, word moves, ...) act on it, never on the document.
        if let Some(input) = self.scm_input()
            && live(input)
        {
            return Some(input.clone());
        }
        let doc = self.active_document()?;
        if let Some(d) = &doc.diff {
            let original = &d.editor.read(cx).original;
            if live(original) {
                return Some(original.clone());
            }
        }
        // A Markdown preview has no text to act on, and its source is not shown.
        if self.active_markdown_preview().is_some() {
            return None;
        }
        self.active_view()
    }

    /// The active tab's diff editor, else the first one showing (VS Code's
    /// `navigateInDiffEditor` takes the active or a visible one); a single version is not
    /// one.
    fn visible_diff(&self) -> Option<Entity<DiffEditor>> {
        let diff_of = |id| {
            self.doc(id)
                .and_then(|d| d.diff.as_ref())
                .filter(|d| d.change.compares())
                .map(|d| d.editor.clone())
        };
        self.groups.active_doc().and_then(diff_of).or_else(|| {
            self.groups
                .groups()
                .iter()
                .filter_map(|g| g.active_doc())
                .find_map(diff_of)
        })
    }

    /// `workbench.action.compareEditor.nextChange` / `previousChange` (VS Code `goToDiff`):
    /// the cursor to the first row of the next or previous change, wrapping, revealed in the
    /// center.
    pub fn go_to_change(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(diff) = self.visible_diff() else {
            return;
        };
        let (target, view) = {
            let d = diff.read(cx);
            let (changes, view) = d.changes();
            let ed = view.read(cx).editor();
            let row = ed.cursor_position().0.saturating_sub(1);
            let last = ed.rope().len_lines().saturating_sub(1) as u32;
            let target = if next {
                changes
                    .iter()
                    .find(|c| row != last && c.start > row)
                    .or(changes.first())
            } else {
                changes
                    .iter()
                    .rev()
                    .find(|c| c.start < row)
                    .or(changes.last())
            };
            (target.map(|c| c.start), view.clone())
        };
        let Some(target) = target else { return };
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let offset = e.rope().line_to_byte(target as usize);
                e.go_to_offset(offset);
            })
        });
    }

    pub(crate) fn write_diff_context(
        &self,
        window: Option<&Window>,
        ctx: &mut nv_keymap::ContextKeys,
        cx: &gpui::App,
    ) {
        // Read live with a window: the keys a right click's menu is built from (F3-I1).
        let has_focus =
            |v: &Entity<EditorView>| crate::workbench::editor_text_focused(window, v, cx);
        let compare = self
            .active_document()
            .and_then(|d| d.diff.as_ref())
            .filter(|x| x.change.compares());
        ctx.set_bool("textCompareEditorVisible", self.visible_diff().is_some());
        ctx.set_bool("textCompareEditorActive", compare.is_some());
        let focused = self.active_document().is_some_and(|d| {
            d.diff
                .as_ref()
                .filter(|x| x.change.compares())
                .is_some_and(|x| {
                    let e = x.editor.read(cx);
                    has_focus(&e.original) || has_focus(&e.modified)
                })
        });
        ctx.set_bool("isInDiffEditor", focused);
        ctx.set_bool("operationInProgress", self.git_operation_in_progress());
        // The modified (right) editor has the focus; only the left one, or none, leaves it off.
        let right = self.active_document().is_some_and(|d| {
            d.diff
                .as_ref()
                .filter(|x| x.change.compares())
                .is_some_and(|x| has_focus(&x.editor.read(cx).modified))
        });
        ctx.set_bool("isInDiffRightEditor", right);
        if let Some(original) = self.visible_diff().map(|d| d.read(cx).original.clone())
            && has_focus(&original)
        {
            crate::workbench::write_editor_context(window, &original, ctx, cx);
        }
    }
}

pub fn register_diff_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::scm::register;
    register(
        reg,
        "toggle.diff.renderSideBySide",
        "Toggle Inline View",
        Some("Compare"),
        Workbench::toggle_diff_inline,
    );
    register(
        reg,
        "workbench.action.compareEditor.nextChange",
        "Go to Next Change",
        None,
        |wb, _, cx| wb.go_to_change(true, cx),
    );
    register(
        reg,
        "workbench.action.compareEditor.previousChange",
        "Go to Previous Change",
        None,
        |wb, _, cx| wb.go_to_change(false, cx),
    );
}

/// A pane's style (a new one drops the shaped rows, so only a changed one is set) and its
/// decorations.
fn show_pane_style(
    v: &mut EditorView,
    style: EditorStyle,
    decorations: Decorations,
    cx: &mut Context<EditorView>,
) {
    if *v.style() != style {
        v.set_style(style, cx);
    }
    v.set_decorations(decorations, cx);
}

/// The panes now show inline or side by side; they are in sync as they stand, or (with
/// `align`) once the original pane is scrolled to the modified one, as `sync_scroll` does.
fn set_inline(diff: &Entity<DiffEditor>, inline: bool, align: bool, cx: &mut App) {
    diff.update(cx, |d, cx| {
        d.inline = inline;
        if align {
            let at = d.modified.read(cx).scroll_position();
            d.original.update(cx, |v, cx| v.set_scroll_position(at, cx));
        }
        d.seen = [
            d.original.read(cx).scroll_position(),
            d.modified.read(cx).scroll_position(),
        ];
        cx.notify();
    });
}

/// Where offset `p` of `old` lands in `new` through `edits` (whole-line edits): an
/// unchanged line moves with the edits above it; a position on a replaced line stays on
/// the same row of the replacement, its (character) column clamped to that row (a row the replacement
/// lacks goes to the line after it).
fn map_offset(
    old: &str,
    new: &str,
    edits: &[(std::ops::Range<usize>, std::ops::Range<usize>)],
    p: usize,
) -> usize {
    let mut delta: isize = 0;
    for (o, m) in edits {
        if p < o.start {
            break;
        }
        if p < o.end {
            let block = &old[o.start..p];
            let row = block.matches('\n').count();
            // The column in characters, so a replacement of other widths keeps the same
            // character column.
            let column = block[block.rfind('\n').map_or(0, |i| i + 1)..]
                .chars()
                .count();
            let mut start = m.start;
            for (r, line) in new[m.clone()].split_inclusive('\n').enumerate() {
                if r == row {
                    let body = line.strip_suffix('\n').unwrap_or(line);
                    let body = body.strip_suffix('\r').unwrap_or(body);
                    let width = body
                        .char_indices()
                        .nth(column)
                        .map_or(body.len(), |(i, _)| i);
                    return start + width;
                }
                start += line.len();
            }
            return m.end;
        }
        delta = m.end as isize - o.end as isize;
    }
    (p as isize + delta).clamp(0, new.len() as isize) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where `old`'s offset `p` lands in `new`.
    fn mapped(old: &str, new: &str, p: usize) -> usize {
        map_offset(old, new, &diff::line_edits(old, new), p)
    }

    #[test]
    fn a_multi_row_block_maps_row_by_row() {
        let old = "a\nold one\nold two\nz\n";
        let new = "a\nnew1\nnew2\nnew3\nz\n";
        // Column 5 of the block's second row, clamped to "new2".
        let p = old.find("old two").unwrap() + 5;
        assert_eq!(mapped(old, new, p), new.find("new2").unwrap() + 4);
        // Column 1 of the first row stays at column 1.
        let p = old.find("old one").unwrap() + 1;
        assert_eq!(mapped(old, new, p), new.find("new1").unwrap() + 1);
        // A row the replacement lacks goes to the line after it.
        let old = "a\nb1\nb2\nb3\nz\n";
        let new = "a\nc1\nz\n";
        let p = old.find("b3").unwrap() + 1;
        assert_eq!(mapped(old, new, p), new.find('z').unwrap());
        // Lines below move with the edit.
        let p = old.find('z').unwrap() + 1;
        assert_eq!(mapped(old, new, p), new.find('z').unwrap() + 1);
    }

    #[test]
    fn a_deleted_block_maps_to_the_line_after_it() {
        let old = "a\nb\nc\nd\n";
        let new = "a\nd\n";
        let after = new.find('d').unwrap();
        assert_eq!(mapped(old, new, old.find('b').unwrap()), after);
        assert_eq!(mapped(old, new, old.find('c').unwrap() + 1), after);
        // Above it stays, below it moves up.
        assert_eq!(mapped(old, new, 1), 1);
        assert_eq!(mapped(old, new, old.find('d').unwrap() + 1), after + 1);
    }

    #[test]
    fn crlf_lines_clamp_before_the_line_ending() {
        let old = "a\r\nold line\r\nz\r\n";
        let new = "a\r\nnew\r\nz\r\n";
        let end_of_old = old.find("old line").unwrap() + "old line".len();
        assert_eq!(
            mapped(old, new, end_of_old),
            new.find("new").unwrap() + 3,
            "before the \\r, not after it"
        );
        assert_eq!(
            mapped(old, new, old.find("old").unwrap() + 2),
            new.find("new").unwrap() + 2
        );
    }

    #[test]
    fn the_column_counts_characters() {
        // After two characters, whatever their width in bytes.
        let old = "x\néé tail\ny\n";
        let new = "x\nab cdef\ny\n";
        let p = old.find("é").unwrap() + "éé".len();
        assert_eq!(mapped(old, new, p), new.find("ab").unwrap() + 2);
        let old = "x\nab cd\ny\n";
        let new = "x\n日本語\ny\n";
        let p = old.find("ab").unwrap() + 2;
        assert_eq!(mapped(old, new, p), new.find('日').unwrap() + "日本".len());
        // Past the end of a shorter line: its end, on a character boundary.
        let p = old.find("cd").unwrap() + 2;
        assert_eq!(
            mapped(old, new, p),
            new.find('日').unwrap() + "日本語".len()
        );
    }
}
