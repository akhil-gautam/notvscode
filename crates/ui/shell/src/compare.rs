//! `workbench.files.action.compare*` (VS Code's `fileActions`): compare the active file with
//! the version on disk, with the clipboard, with another file, or two new untitled files. Each
//! opens a diff tab ([`crate::diff_editor`]) with no repository needed. The panes are
//! read-only, so the sides follow the open documents as they are edited
//! ([`Side::WorkingTree`], [`Side::File`], [`Side::Doc`]); only the clipboard is a snapshot,
//! as in VS Code.
use crate::{
    diff_editor::{Change, Side},
    globals::AppHandler,
    quick_open::Access,
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_workspace::OpenMode;
use std::path::PathBuf;

/// nls 18066 `{0} (in file) ↔ {1}`; both placeholders are the file name.
pub fn compare_with_saved_title(name: &str) -> String {
    format!("{name} (in file) \u{2194} {name}")
}

/// nls 17934 `Clipboard ↔ {0}`.
pub fn compare_with_clipboard_title(name: &str) -> String {
    format!("Clipboard \u{2194} {name}")
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

impl Workbench {
    /// The active editor's file on disk (not an untitled, diff or pane tab).
    fn active_file(&self) -> Option<PathBuf> {
        self.active_document()
            .filter(|d| d.diff.is_none() && d.pane.is_none() && d.virtual_name.is_none())
            .and_then(|d| d.path.clone())
    }

    fn open_compare(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        self.open_change(change, OpenMode::Pinned, window, cx);
    }

    /// `compareWithSaved`: the file as it is on disk (left) and the editor's text (right).
    /// Registered without a `when`, so a clean file compares too (the diff is empty); an
    /// untitled editor has no file to compare with.
    pub fn compare_with_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_file() else {
            return;
        };
        let name = file_name(&path);
        self.open_compare(
            Change {
                head_path: path.clone(),
                file: path,
                original: Some(Side::Disk),
                modified: Side::WorkingTree,
                title: compare_with_saved_title(&name),
            },
            window,
            cx,
        );
    }

    /// `compareWithClipboard`: the clipboard's text (left, never written anywhere) and the
    /// active file or untitled document (right).
    pub fn compare_with_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self
            .active_document()
            .filter(|d| d.diff.is_none() && d.pane.is_none() && d.virtual_name.is_none())
        else {
            return;
        };
        let name = doc.file_name();
        let (file, modified) = match &doc.path {
            Some(path) => (path.clone(), Side::WorkingTree),
            None => (PathBuf::from(&name), Side::Doc(doc.id)),
        };
        let clipboard = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .unwrap_or_default();
        self.open_compare(
            Change {
                head_path: file.clone(),
                file,
                original: Some(Side::Text(clipboard)),
                modified,
                title: compare_with_clipboard_title(&name),
            },
            window,
            cx,
        );
    }

    /// `compareNewUntitledTextFiles`: two new untitled documents, one in each of two groups
    /// side by side, and a diff tab of them in the first group. The diff panes are read-only (VS
    /// Code edits inside its diff editor), so the documents are edited in their own tabs and
    /// the diff follows them live.
    pub fn compare_new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first_group = self.groups.active_index();
        self.new_untitled(window, cx);
        let Some(left) = self.active_document().map(|d| (d.id, d.file_name())) else {
            return;
        };
        self.new_group(
            crate::editor_layout::side_by_side_direction(None),
            window,
            cx,
        );
        self.new_untitled(window, cx);
        let Some(right) = self.active_document().map(|d| (d.id, d.file_name())) else {
            return;
        };
        self.groups.focus_group(first_group);
        let title = format!("{} \u{2194} {}", left.1, right.1);
        self.open_compare(
            Change {
                head_path: PathBuf::from(&left.1),
                file: PathBuf::from(&left.1),
                original: Some(Side::Doc(left.0)),
                modified: Side::Doc(right.0),
                title,
            },
            window,
            cx,
        );
    }

    /// `compareFileWith`: Go to File; the picked file goes right, the active file left.
    pub fn compare_file_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_file() else {
            return;
        };
        self.quick_access("", window, cx);
        if let Some(Access { compare_with, .. }) = self.quick_access_mut() {
            *compare_with = Some(path);
        }
    }

    /// The picked file of Compare Active File With...
    pub(crate) fn compare_with_picked(
        &mut self,
        left: PathBuf,
        picked: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{} \u{2194} {}", file_name(&left), file_name(&picked));
        self.open_compare(
            Change {
                head_path: left.clone(),
                file: left,
                original: Some(Side::WorkingTree),
                modified: Side::File(picked),
                title,
            },
            window,
            cx,
        );
    }

    /// `selectForCompare`: remember `path` (the context key `resourceSelectedForCompare`
    /// holds from now on).
    pub fn select_for_compare(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.compare_selected = Some(path);
        cx.notify();
    }

    /// `compareFiles` ("Compare with Selected"): the remembered resource on the left, `path`
    /// on the right.
    pub fn compare_with_selected(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(left) = self.compare_selected.clone() else {
            return;
        };
        self.compare_two(left, path, window, cx);
    }

    /// `compareSelected`: two selected files, in selection order.
    pub fn compare_two(
        &mut self,
        left: PathBuf,
        right: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{} \u{2194} {}", file_name(&left), file_name(&right));
        self.open_compare(
            Change {
                head_path: left.clone(),
                file: left,
                original: Some(Side::WorkingTree),
                modified: Side::File(right),
                title,
            },
            window,
            cx,
        );
    }
}

pub fn register_compare_commands(reg: &mut Registry<AppHandler>) {
    use crate::scm::register;
    for (id, title, run) in [
        (
            "workbench.files.action.compareFileWith",
            "Compare Active File With...",
            Workbench::compare_file_with
                as fn(&mut Workbench, &mut Window, &mut Context<Workbench>),
        ),
        (
            "workbench.files.action.compareWithClipboard",
            "Compare Active File with Clipboard",
            Workbench::compare_with_clipboard,
        ),
        (
            "workbench.files.action.compareWithSaved",
            "Compare Active File with Saved",
            Workbench::compare_with_saved,
        ),
        (
            "workbench.files.action.compareNewUntitledTextFiles",
            "Compare New Untitled Text Files",
            Workbench::compare_new_untitled,
        ),
    ] {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: Some("File"),
            },
            std::rc::Rc::new(move |_, _w, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
    // `compareSelected`: the two resources the caller names (the Explorer or Open Editors
    // selection; both hold one row here, so a menu or keybinding passes `resources`). Anything
    // but exactly two does nothing, as in the bundle.
    reg.register(
        CommandMeta {
            id: CommandId("compareSelected"),
            title: "Compare Selected",
            category: None,
        },
        std::rc::Rc::new(|args, _w, cx| {
            let resources: Vec<PathBuf> = args.get("resources").unwrap_or_default();
            if let [left, right] = &resources[..] {
                let (left, right) = (left.clone(), right.clone());
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.compare_two(left.clone(), right.clone(), window, cx)
                });
            }
        }),
    )
    .expect("unique");
    // The Explorer's rows: they act on the selected file.
    register(
        reg,
        "selectForCompare",
        "Select for Compare",
        None,
        |wb, _, cx| {
            if let Some(p) = wb.explorer_selected() {
                wb.select_for_compare(p, cx);
            }
        },
    );
    register(
        reg,
        "compareFiles",
        "Compare with Selected",
        None,
        |wb, window, cx| {
            if let Some(p) = wb.explorer_selected() {
                wb.compare_with_selected(p, window, cx);
            }
        },
    );
}
