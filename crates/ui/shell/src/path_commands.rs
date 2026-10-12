//! The path commands of the Explorer's and the editor tab's menus: `copyFilePath`,
//! `copyRelativeFilePath`, `revealFileInOS` and `revealInExplorer`. They act on the resource
//! the menu was opened for (`{"path": ...}` from the Explorer, a tab's [`Target`] from an
//! editor tab) and on the active editor's file without args.
use crate::{commands::meta, globals::AppHandler, workbench::Workbench};
use gpui::{ClipboardItem, Context, Window};
use nv_command::{Args, Registry};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

impl Workbench {
    /// The file `args` name: an Explorer `path`, a tab; without either, as from the
    /// keyboard, the selection of the Explorer or of the Search results when they have the
    /// focus (VS Code's `getMultiSelectedResources`), else the active editor's file.
    pub fn args_resource(&self, args: &Args, window: &Window) -> Option<PathBuf> {
        if let Some(path) = args.get::<PathBuf>("path") {
            return Some(path);
        }
        if args.get::<u64>("doc").is_none() {
            if self.explorer_focused
                && let Some(selected) = self.explorer.as_ref().and_then(|e| e.tree.selected())
            {
                return Some(selected.to_path_buf());
            }
            if self.search_results_focused(window)
                && let Some(path) = self.search.as_ref().and_then(|s| s.selected_path())
            {
                return Some(path.to_path_buf());
            }
        }
        let doc = self.editor_target(args)?.doc?;
        self.doc(doc)?.path.clone()
    }

    /// `path` relative to the opened folder, or itself when it is outside (VS Code's
    /// `labelService.getUriLabel(uri, { relative: true })`).
    pub fn relative_path(&self, path: &Path) -> String {
        match self
            .folder
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
        {
            // The folder itself is shown by its name.
            Some(rest) if rest.as_os_str().is_empty() => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Some(rest) => rest.to_string_lossy().into_owned(),
            None => path.to_string_lossy().into_owned(),
        }
    }
}

/// `explorer.copyPathSeparator` and `explorer.copyRelativePathSeparator`: `/` or `\` replace
/// the separators of the copied path; `auto` leaves the platform's.
pub fn with_separator(path: String, separator: &str) -> String {
    match separator {
        "/" => path.replace('\\', "/"),
        "\\" => path.replace('/', "\\"),
        _ => path,
    }
}

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    f: impl Fn(&mut Workbench, PathBuf, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        meta(id, title, "File"),
        Rc::new(move |args: &Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, w, cx| {
                if let Some(path) = wb.args_resource(&args, w) {
                    f(wb, path, w, cx)
                }
            })
        }),
    )
    .expect("unique");
}

pub fn register_path_commands(reg: &mut Registry<AppHandler>) {
    register(
        reg,
        "copyFilePath",
        "Copy Path of Active File",
        |wb, path, _, cx| {
            let sep = wb.settings.settings().explorer.copy_path_separator;
            cx.write_to_clipboard(ClipboardItem::new_string(with_separator(
                path.to_string_lossy().into_owned(),
                sep,
            )));
        },
    );
    register(
        reg,
        "copyRelativeFilePath",
        "Copy Relative Path of Active File",
        |wb, path, _, cx| {
            let sep = wb.settings.settings().explorer.copy_relative_path_separator;
            cx.write_to_clipboard(ClipboardItem::new_string(with_separator(
                wb.relative_path(&path),
                sep,
            )));
        },
    );
    register(
        reg,
        "revealFileInOS",
        "Reveal in Finder",
        |_, path, _, cx| cx.reveal_path(&path),
    );
    register(
        reg,
        "revealInExplorer",
        "Reveal in Explorer View",
        |wb, path, w, cx| {
            wb.sidebar_visible = true;
            wb.sidebar_view = crate::search_view::SidebarView::Explorer;
            wb.reveal_in_explorer(path, w, cx);
        },
    );
}
