//! Explorer Cut, Copy and Paste (`filesExplorer.cut/copy/paste`) and Open to the Side
//! (`explorer.openToSide`). A copy lands beside the original under VS Code's
//! `incrementFileName` and never replaces anything; a cut moves, and replacing an entry of
//! the same name is asked first, as for a drag and drop.
use crate::{documents::update_workbench, globals::AppHandler, workbench::Workbench};
use gpui::{Context, Window};
use nv_command::{Args, Registry};
use nv_workspace::EntryKind;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

/// What Cut or Copy took, until it is pasted (a cut) or replaced (a copy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerClipboard {
    pub paths: Vec<PathBuf>,
    /// A cut moves on paste and its rows are dimmed until then.
    pub cut: bool,
}

impl ExplorerClipboard {
    pub fn is_cut(&self, path: &std::path::Path) -> bool {
        self.cut && self.paths.iter().any(|p| p == path)
    }
}

impl Workbench {
    /// The entries a command applies to: the one a menu was opened on, else the selection.
    fn clipboard_subject(&self, path: Option<PathBuf>) -> Option<PathBuf> {
        let tree = &self.explorer.as_ref()?.tree;
        let path = path.or_else(|| tree.selected().map(Into::into))?;
        (path != tree.root() && tree.contains(&path)).then_some(path)
    }

    /// `filesExplorer.cut` / `filesExplorer.copy`.
    pub fn explorer_take(&mut self, path: Option<PathBuf>, cut: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.clipboard_subject(path) {
            self.explorer_clipboard = Some(ExplorerClipboard {
                paths: vec![path],
                cut,
            });
            cx.notify();
        }
    }

    /// `filesExplorer.cancelCut`.
    pub fn explorer_cancel_cut(&mut self, cx: &mut Context<Self>) {
        if self.explorer_clipboard.as_ref().is_some_and(|c| c.cut) {
            self.explorer_clipboard = None;
            cx.notify();
        }
    }

    /// The folder a paste of `source` goes into (`Lln`): the one given, the folder of a
    /// file given, or the selection's (the workspace folder when nothing is selected); when
    /// the selection is the pasted entry itself, its parent, so it lands beside itself.
    fn paste_folder(&self, path: Option<PathBuf>, source: &Path) -> Option<PathBuf> {
        let tree = &self.explorer.as_ref()?.tree;
        let path = path.or_else(|| tree.selected().map(Into::into));
        let beside = |p: &Path| p.parent().unwrap_or(tree.root()).to_path_buf();
        Some(match path {
            Some(p) if p == source => beside(&p),
            Some(p) if p == tree.root() || tree.kind(&p) == Some(EntryKind::Dir) => p,
            Some(p) => beside(&p),
            None => tree.root().to_path_buf(),
        })
    }

    /// `filesExplorer.paste`.
    pub fn explorer_paste(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = self.explorer_clipboard.clone() else {
            return;
        };
        let Some(root) = self.explorer_root() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            for from in clip.paths {
                let folder =
                    update_workbench(&this, cx, |wb, _, _| wb.paste_folder(path.clone(), &from))
                        .await
                        .flatten();
                let Some(target) = folder else {
                    return;
                };
                // Gone since (renamed, deleted): nothing to paste. The disk is read off the
                // UI thread, a copy included.
                let (source, into, cut) = (from.clone(), target.clone(), clip.cut);
                let copied = cx
                    .background_executor()
                    .spawn(async move {
                        if std::fs::symlink_metadata(&source).is_err() {
                            return None;
                        }
                        Some((!cut).then(|| nv_workspace::copy_into(&source, &into)))
                    })
                    .await;
                let applied = update_workbench(&this, cx, |wb, window, cx| {
                    if wb.explorer_root().as_deref() != Some(root.as_path()) {
                        return false;
                    }
                    match copied {
                        None => {}
                        Some(None) => wb.move_entry(from.clone(), target, None, true, window, cx),
                        Some(Some(Ok(to))) => {
                            if let Some(e) = &mut wb.explorer {
                                e.tree.expand(&target);
                                e.pending_reveal = Some(to.clone());
                            }
                            wb.load_dir(target, window, cx);
                            wb.open_pasted(to, window, cx);
                        }
                        Some(Some(Err(err))) => wb.show_op_error(err, window, cx),
                    }
                    true
                })
                .await;
                if applied != Some(true) {
                    return;
                }
            }
            update_workbench(&this, cx, |_, _, cx| cx.notify()).await;
        })
        .detach();
    }

    /// A pasted file opens pinned, the tree keeping focus (`openEditor({ pinned: true,
    /// preserveFocus: true })`); a folder is only selected.
    pub(crate) fn open_pasted(&mut self, to: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if to.is_file() {
            self.preserve_focus = true;
            self.open_path(to, window, cx);
            // `focus_active_editor` took it; had the open stopped short, it must not outlive
            // this paste and swallow the next editor's focus.
            self.preserve_focus = false;
        }
    }

    /// Open to the Side for an editor row: the editor of `group` shows in the group to its
    /// right (a new one when there is none), where it takes the focus.
    pub fn open_editor_to_side(
        &mut self,
        group: usize,
        doc: crate::documents::DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .groups
            .groups()
            .get(group)
            .is_some_and(|g| g.contains(doc))
        {
            return;
        }
        self.groups.focus_group(group + 1);
        let side = self.groups.active_index();
        self.groups
            .open(doc, nv_workspace::OpenMode::Pinned, Some(side));
        self.focus_active_editor(window, cx);
    }

    /// `explorer.openToSide` (Ctrl+Enter): the file opens in the group right of the active
    /// one, a new group when there is none.
    pub fn explorer_open_to_side(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.clipboard_subject(path) else {
            return;
        };
        if self.explorer.as_ref().and_then(|e| e.tree.kind(&path)) != Some(EntryKind::File) {
            return;
        }
        let side = self.groups.active_index() + 1;
        self.groups.focus_group(side);
        self.open_path(path.clone(), window, cx);
        // A document shows in one group only here: a file open elsewhere comes to the side.
        if let Some(doc) = self.doc_for_path(&path)
            && let Some(from) =
                (0..self.groups.len()).find(|&g| self.groups.groups()[g].contains(doc))
            && from != side
        {
            self.groups.move_to_group(doc, from, side, None);
            self.focus_active_editor(window, cx);
        }
        // The file has its tab in `side` already (its text arrives later), and a load that
        // fails closes the tab and, as for any editor, the group: nothing is left empty.
        cx.notify();
    }
}

/// Commands that act on the entry a menu was opened on (`{"path": ...}`) or the selection.
pub fn register_clipboard_commands(reg: &mut Registry<AppHandler>) {
    type Action = fn(&mut Workbench, Option<PathBuf>, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Action); 4] = [
        ("filesExplorer.cut", "Cut", |wb, p, _, cx| {
            wb.explorer_take(p, true, cx)
        }),
        ("filesExplorer.copy", "Copy", |wb, p, _, cx| {
            wb.explorer_take(p, false, cx)
        }),
        ("filesExplorer.paste", "Paste", |wb, p, w, cx| {
            wb.explorer_paste(p, w, cx)
        }),
        ("explorer.openToSide", "Open to the Side", |wb, p, w, cx| {
            wb.explorer_open_to_side(p, w, cx)
        }),
    ];
    for (id, title, action) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            Rc::new(move |args: &Args, _window, cx| {
                let path = args.get::<PathBuf>("path");
                // An Open Editors row names its editor: it shows in the group to the side.
                let tab = args
                    .get::<usize>("group")
                    .zip(args.get::<crate::documents::DocId>("doc"));
                Workbench::update_active(cx, move |wb, w, cx| match tab {
                    Some((group, doc)) if id == "explorer.openToSide" => {
                        wb.open_editor_to_side(group, doc, w, cx)
                    }
                    _ => action(wb, path, w, cx),
                })
            }),
        )
        .expect("unique");
    }
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("filesExplorer.cancelCut"),
            title: "Cancel Cut",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| wb.explorer_cancel_cut(cx))
        }),
    )
    .expect("unique");
}
