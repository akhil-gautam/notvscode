//! The diff editor (VS Code's `DiffEditorWidget`, opened by `git.openChange` and a Source
//! Control row's click): the original on the left and the modified on the right, both
//! read-only, their rows aligned with padding, scrolled together. It is refreshed with the
//! repository's status.
use crate::{
    documents::update_workbench, globals::ThemeExt, theme_ext::color, workbench::Workbench,
};
use gpui::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div, px, relative,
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
use std::path::{Path, PathBuf};

/// `LC.ENTIRE_DIFF_OVERVIEW_WIDTH`: the overview ruler's two 15px lanes at the right.
pub const DIFF_OVERVIEW_WIDTH: f32 = 30.0;
/// `diffEditor.splitViewDefaultRatio`: the original's share of the width.
pub const SPLIT_RATIO: f32 = 0.5;

/// A side of a change: a git version, the file in the working tree (its open editor's text
/// if any), or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Head,
    Index,
    WorkingTree,
    Empty,
}

/// What a diff tab compares: `file`'s `original` and `modified` sides (HEAD read at
/// `head_path`, the name before a rename), titled like VS Code's `getTitle`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub file: PathBuf,
    pub head_path: PathBuf,
    pub original: Side,
    pub modified: Side,
    pub title: String,
}

/// VS Code's `getResources` and `getTitle` for a resource of group `kind`. `None` where VS
/// Code opens the file itself: untracked, conflicted and added files (VS Code shows an added
/// file's staged text; the file is opened instead).
pub fn change_for(kind: GroupKind, r: &Resource) -> Option<Change> {
    let name = r
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (original, modified, title) = match (kind, r.status) {
        (GroupKind::Index, Status::IndexModified | Status::IndexRenamed) => {
            (Side::Head, Side::Index, "Index")
        }
        (GroupKind::Index, Status::IndexDeleted) => (Side::Head, Side::Empty, "Deleted"),
        (GroupKind::WorkingTree, Status::Modified) => {
            (Side::Index, Side::WorkingTree, "Working Tree")
        }
        (GroupKind::WorkingTree, Status::Deleted) => (Side::Index, Side::Empty, "Deleted"),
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
/// the modified pane).
pub struct DiffDoc {
    pub change: Change,
    pub editor: Entity<DiffEditor>,
}

pub struct DiffEditor {
    pub original: Entity<EditorView>,
    pub modified: Entity<EditorView>,
    /// Where each pane was when last synced: one scrolled since moves the other.
    seen: [(f32, f32); 2],
}

impl DiffEditor {
    /// Copy a pane's scroll position to the other, clamped to that one's own range.
    fn sync_scroll(&mut self, cx: &mut Context<Self>) {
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
}

impl Render for DiffEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_scroll(cx);
        let t = cx.theme();
        // `.modern-ui ... .side-by-side .editor.modified{border-left:1px solid
        // var(--vscode-surface-border)}`; the original's `diffEditor.border` is unset.
        let border = color(t, "surface.border");
        div()
            .size_full()
            .flex()
            .bg(color(t, "editor.background"))
            .child(
                div()
                    .debug_selector(|| "diff-original".into())
                    .flex_none()
                    .w(relative(SPLIT_RATIO))
                    .h_full()
                    .overflow_hidden()
                    .child(self.original.clone()),
            )
            .child(
                div()
                    .debug_selector(|| "diff-modified".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .border_l_1()
                    .border_color(border)
                    .child(self.modified.clone()),
            )
            .child(
                div()
                    .debug_selector(|| "diff-overview".into())
                    .flex_none()
                    .w(px(DIFF_OVERVIEW_WIDTH))
                    .h_full(),
            )
    }
}

/// A side's text: undecodable bytes are replaced, a missing version is empty.
fn read_side(repo: &Repository, side: Side, change: &Change, working: Option<&str>) -> String {
    let lossy = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let show = |rev, path: &Path| match repo.show(rev, path) {
        Ok(bytes) => bytes.map(lossy).unwrap_or_default(),
        Err(err) => {
            tracing::warn!(%err, "cannot read a diff side");
            String::new()
        }
    };
    match side {
        Side::Head => show(Rev::Head, &change.head_path),
        Side::Index => show(Rev::Index, &change.file),
        Side::WorkingTree => working
            .map(str::to_string)
            .or_else(|| std::fs::read(&change.file).ok().map(lossy))
            .unwrap_or_default(),
        Side::Empty => String::new(),
    }
}

/// Both sides read and laid out (`diffEditor.ignoreTrimWhitespace` is on by default).
fn panes(repo: &Repository, change: &Change, working: Option<&str>) -> (DiffPane, DiffPane) {
    let original = read_side(repo, change.original, change, working);
    let modified = read_side(repo, change.modified, change, working);
    let options = DiffOptions {
        ignore_trim_whitespace: true,
        inner: true,
    };
    let changes = diff::diff(&original, &modified, options);
    layout::side_by_side(&original, &modified, &changes)
}

/// A pane's line backgrounds, changed characters, numbers and signs.
pub fn pane_decorations(pane: &DiffPane, text: TextKind) -> Decorations {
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
    Decorations {
        lines,
        text: pane.highlights.iter().map(|r| (r.clone(), text)).collect(),
        numbers: Some(pane.rows.iter().map(|r| r.number).collect()),
        signs: true,
        ..Decorations::default()
    }
}

impl Workbench {
    /// A read-only editor for a pane of `file`'s diff, and its style: no minimap, no
    /// folding (`_adjustOptionsForSubEditor`).
    fn pane_editor(
        &self,
        pane: &DiffPane,
        file: &Path,
        cx: &mut Context<Self>,
    ) -> (Editor, EditorStyle) {
        let language = self.languages.for_path(file);
        let settings = self
            .settings
            .for_language(language.as_ref().map_or("plaintext", |l| l.config.id));
        let options = EditorOptions {
            read_only: true,
            tab_size: settings.editor.tab_size,
            insert_spaces: settings.editor.insert_spaces,
            ..EditorOptions::default()
        };
        let mut style = crate::settings::editor_style(&settings, cx);
        style.minimap = None;
        style.folding = false;
        (
            Editor::new(Buffer::new(&pane.text), language, options),
            style,
        )
    }

    /// The text of `file`'s open editor, if it has one.
    fn open_text(&self, file: &Path, cx: &Context<Self>) -> Option<String> {
        self.documents
            .iter()
            .find(|d| {
                d.diff.is_none()
                    && (d.key.as_deref() == Some(file) || d.path.as_deref() == Some(file))
            })
            .map(|d| d.view.read(cx).editor().text())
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
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let working = self.open_text(&change.file, cx);
        let read = change.clone();
        let task = cx
            .background_executor()
            .spawn(async move { panes(&repo, &read, working.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let (original, modified) = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if let Some(id) = wb.diff_doc(&change) {
                    wb.show_document(id, mode, window, cx);
                    return;
                }
                wb.insert_diff(change, &original, &modified, mode, window, cx);
            })
            .await;
        })
        .detach();
    }

    fn diff_doc(&self, change: &Change) -> Option<crate::documents::DocId> {
        self.documents
            .iter()
            .find(|d| d.diff.as_ref().is_some_and(|x| x.change == *change))
            .map(|d| d.id)
    }

    fn insert_diff(
        &mut self,
        change: Change,
        original: &DiffPane,
        modified: &DiffPane,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (left, style) = self.pane_editor(original, &change.file, cx);
        let (right, _) = self.pane_editor(modified, &change.file, cx);
        let id = self.insert_document(
            None,
            None,
            right,
            FileMeta::new_utf8(LineEnding::Lf),
            window,
            cx,
        );
        let Some(doc) = self.doc(id) else { return };
        let modified_view = doc.view.clone();
        modified_view.update(cx, |v, cx| {
            v.set_style(style.clone(), cx);
            v.set_decorations(pane_decorations(modified, TextKind::Inserted), cx);
        });
        let original_view = cx.new(|cx| {
            let mut v = EditorView::new(left, style, window, cx);
            v.set_decorations(pane_decorations(original, TextKind::Removed), cx);
            v
        });
        let editor = cx.new(|_| DiffEditor {
            original: original_view,
            modified: modified_view,
            seen: [(0.0, 0.0); 2],
        });
        self.set_diff(id, DiffDoc { change, editor }, cx);
        let replaced = self.groups.open(id, mode, None);
        self.drop_unshown(replaced);
        self.focus_active_editor(window, cx);
    }

    /// With the status: each diff tab's sides are read and laid out again, where they were
    /// scrolled.
    pub(crate) fn refresh_diffs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        let diffs: Vec<(Change, Entity<DiffEditor>)> = self
            .documents
            .iter()
            .filter_map(|d| {
                d.diff
                    .as_ref()
                    .map(|x| (x.change.clone(), x.editor.clone()))
            })
            .collect();
        for (change, editor) in diffs {
            let working = self.open_text(&change.file, cx);
            let repo = repo.clone();
            let read = change.clone();
            let task = cx
                .background_executor()
                .spawn(async move { panes(&repo, &read, working.as_deref()) });
            cx.spawn_in(window, async move |this, cx| {
                let (original, modified) = task.await;
                update_workbench(&this, cx, |wb, _, cx| {
                    let (left, _) = wb.pane_editor(&original, &change.file, cx);
                    let (right, _) = wb.pane_editor(&modified, &change.file, cx);
                    editor.update(cx, |d, cx| {
                        let at = d.modified.read(cx).scroll_position();
                        for (view, ed, pane, kind) in [
                            (&d.original, left, &original, TextKind::Removed),
                            (&d.modified, right, &modified, TextKind::Inserted),
                        ] {
                            view.update(cx, |v, cx| {
                                v.set_editor(ed, cx);
                                v.set_decorations(pane_decorations(pane, kind), cx);
                                v.set_scroll_position(at, cx);
                            });
                        }
                        d.seen = [
                            d.original.read(cx).scroll_position(),
                            d.modified.read(cx).scroll_position(),
                        ];
                        cx.notify();
                    });
                })
                .await;
            })
            .detach();
        }
    }
}
