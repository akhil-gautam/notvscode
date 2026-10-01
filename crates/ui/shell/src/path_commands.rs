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
    /// The file `args` name: an Explorer `path`, a tab, or the active editor's file.
    pub fn args_resource(&self, args: &Args) -> Option<PathBuf> {
        if let Some(path) = args.get::<PathBuf>("path") {
            return Some(path);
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
                if let Some(path) = wb.args_resource(&args) {
                    f(wb, path, w, cx)
                }
            })
        }),
    )
    .expect("unique");
}

/// Commands VS Code gives no Command Palette entry (menu-only).
pub const HIDDEN_PATH_COMMANDS: [&str; 4] = [
    "copyFilePath",
    "copyRelativeFilePath",
    "revealFileInOS",
    "revealInExplorer",
];

pub fn register_path_commands(reg: &mut Registry<AppHandler>) {
    register(reg, "copyFilePath", "Copy Path", |_, path, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            path.to_string_lossy().into_owned(),
        ));
    });
    register(
        reg,
        "copyRelativeFilePath",
        "Copy Relative Path",
        |wb, path, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(wb.relative_path(&path)));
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
