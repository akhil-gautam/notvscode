//! The Search view's context menu (`MenuId.SearchContext`) and the commands it runs:
//! Dismiss, Copy, Copy Path, Copy All, Exclude / Include File Type and Reveal in Explorer
//! View. They act on the selected result row, which a right click selects first.
use super::{ResultRow, SearchView};
use crate::{
    context_menus::{MenuRequest, Restore, SEARCH_CONTEXT, pointer_anchor},
    workbench::Workbench,
};
use gpui::{ClipboardItem, Context, Window};
use nv_command::Args;
use nv_keymap::ContextKeys;
use nv_workspace::search::LineMatch;
use std::path::Path;

/// `EOn`: a match as VS Code copies it, `line,column: preview` (1-based).
fn match_line(m: &LineMatch, ri: usize) -> String {
    let start = m.preview_range(ri).map_or(0, |r| r.start);
    let column = m
        .text
        .get(..start)
        .map_or(0, |before| before.chars().count())
        + 1;
    format!("{},{}: {}", m.line + 1, column, m.text)
}

/// `_On`: a file's path and its matches, one per line, indented two spaces.
fn file_text(path: &Path, matches: &[LineMatch]) -> String {
    let mut out = path.display().to_string();
    for m in matches {
        for ri in 0..m.ranges.len() {
            out.push_str("\n  ");
            out.push_str(&match_line(m, ri));
        }
    }
    out
}

/// `ZQr`: the glob for a file's type, `*.` and everything after the first dot of its name.
fn file_type_glob(name: &str) -> String {
    match name.split_once('.') {
        Some((_, rest)) => format!("*.{rest}"),
        None => name.to_string(),
    }
}

/// `e6r`: `glob` added to a comma separated pattern list unless it is in it.
fn with_pattern(list: &str, glob: &str) -> String {
    if list.trim().is_empty() {
        return glob.to_string();
    }
    if list.split(',').map(str::trim).any(|p| p == glob) {
        return list.to_string();
    }
    format!("{list}, {glob}")
}

/// `line` with only its match `ri`, for replacing that one.
pub(super) fn line_with_only(line: &LineMatch, ri: usize) -> Option<LineMatch> {
    Some(LineMatch {
        line: line.line,
        text: line.text.clone(),
        ranges: vec![line.ranges.get(ri)?.clone()],
        preview_ranges: line.preview_ranges.get(ri).cloned().into_iter().collect(),
        tails: line.tails.get(ri).cloned().into_iter().collect(),
    })
}

impl SearchView {
    /// Match `ri` of line `li` of file `fi` was replaced by `with`: the matches after it on
    /// the line move by the change of length. False when the replacement changes the lines
    /// (the results need a new search then).
    pub(super) fn shift_after_replace(
        &mut self,
        fi: usize,
        li: usize,
        ri: usize,
        with: &str,
    ) -> bool {
        let Some(line) = self.results.get_mut(fi).and_then(|f| f.matches.get_mut(li)) else {
            return true;
        };
        let Some(old) = line.ranges.get(ri).cloned() else {
            return true;
        };
        let spans_lines = line.tails.get(ri).is_some_and(|t| !t.is_empty());
        if spans_lines || with.contains(['\n', '\r']) {
            return false;
        }
        let delta = with.len() as isize - old.len() as isize;
        for r in line.ranges.iter_mut().skip(ri + 1) {
            let shift = |at: usize| at.saturating_add_signed(delta);
            *r = shift(r.start)..shift(r.end);
        }
        true
    }

    pub(super) fn selected_row(&self) -> Option<ResultRow> {
        match self.selected? {
            (fi, None) => Some(ResultRow::File(fi)),
            (fi, Some((li, ri))) => Some(ResultRow::Match(fi, li, ri)),
        }
    }

    /// The path of the selected row's file, whether the row is the file or one of its matches.
    pub(crate) fn selected_path(&self) -> Option<&Path> {
        let (fi, _) = self.selected?;
        self.results.get(fi).map(|f| f.path.as_path())
    }

    /// The selected file row's path.
    fn selected_file(&self) -> Option<&Path> {
        match self.selected_row()? {
            ResultRow::File(fi) => self.results.get(fi).map(|f| f.path.as_path()),
            ResultRow::Match(..) => None,
        }
    }

    /// `search.action.remove`: the selected match or file leaves the results (and so Replace
    /// All); the row now at its place is selected.
    pub(super) fn dismiss_selected(&mut self) {
        let rows = self.rows();
        let Some(row) = self.selected_row() else {
            return;
        };
        let at = rows.iter().position(|r| *r == row).unwrap_or(0);
        match row {
            ResultRow::File(fi) => {
                if fi < self.results.len() {
                    let gone = self.results.remove(fi);
                    self.collapsed.remove(&gone.path);
                }
            }
            ResultRow::Match(fi, li, ri) => {
                let Some(file) = self.results.get_mut(fi) else {
                    return;
                };
                let Some(line) = file.matches.get_mut(li) else {
                    return;
                };
                if ri < line.ranges.len() {
                    line.ranges.remove(ri);
                    if ri < line.preview_ranges.len() {
                        line.preview_ranges.remove(ri);
                    }
                    if ri < line.tails.len() {
                        line.tails.remove(ri);
                    }
                }
                if line.ranges.is_empty() {
                    file.matches.remove(li);
                }
                if file.matches.is_empty() {
                    let gone = self.results.remove(fi);
                    self.collapsed.remove(&gone.path);
                }
            }
        }
        let (files, matches) = (self.results.len(), self.match_count());
        if let Some(summary) = &mut self.summary {
            summary.files = files;
            summary.matches = matches;
        }
        let rows = self.rows();
        self.selected = rows.get(at).or(rows.last()).map(|r| match *r {
            ResultRow::File(fi) => (fi, None),
            ResultRow::Match(fi, li, ri) => (fi, Some((li, ri))),
        });
    }

    /// `search.action.copyMatch`.
    fn copy_text(&self) -> Option<String> {
        match self.selected_row()? {
            ResultRow::File(fi) => {
                let f = self.results.get(fi)?;
                Some(file_text(&f.path, &f.matches))
            }
            ResultRow::Match(fi, li, ri) => {
                Some(match_line(self.results.get(fi)?.matches.get(li)?, ri))
            }
        }
    }

    /// `search.action.copyAll`: every file with its matches, a blank line between files.
    fn copy_all_text(&self) -> String {
        self.results
            .iter()
            .filter(|f| !f.matches.is_empty())
            .map(|f| file_text(&f.path, &f.matches))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

fn copy(text: String, cx: &mut gpui::App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

impl Workbench {
    /// The menu of result row `row` for a right click at `position`: the row is selected and
    /// the results take the focus, which returns there when the menu goes away.
    pub(super) fn show_search_context_menu(
        &mut self,
        row: Option<ResultRow>,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &mut self.search else { return };
        // Blank space under the rows: the menu of the view itself (Copy All), when there is
        // something to copy.
        if row.is_none() && s.results.is_empty() {
            return;
        }
        if let Some(row) = row {
            s.selected = Some(match row {
                ResultRow::File(fi) => (fi, None),
                ResultRow::Match(fi, li, ri) => (fi, Some((li, ri))),
            });
        }
        window.focus(&s.focus, cx);
        let generation = s.results_gen;
        let file = matches!(row, Some(ResultRow::File(_)));
        let found = matches!(row, Some(ResultRow::Match(..)));
        let mut keys = ContextKeys::new();
        for key in ["editorFocus", "editorTextFocus", "textInputFocus"] {
            keys.set_bool(key, false);
        }
        keys.set_bool("fileMatchFocus", file);
        keys.set_bool("matchFocus", found);
        keys.set_bool("fileMatchOrMatchFocus", row.is_some());
        keys.set_bool("isEditableItem", row.is_some());
        keys.set_bool("fileMatchOrFolderMatchWithResourceFocus", file);
        self.show_context_menu(
            MenuRequest {
                menu: SEARCH_CONTEXT,
                keys,
                args: Args::none(),
                anchor: pointer_anchor(position),
                restore: Restore::Previous,
                label_arg: None,
                target: crate::context_menus::MenuTarget::Results(generation),
            },
            window,
            cx,
        );
    }

    /// `filesExplorer.findInFolder`: the Search view with `folder` as the only place to
    /// search (`./folder` in "files to include", shown).
    fn find_in_folder(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let include = match &self.folder {
            Some(root) => match folder.strip_prefix(root) {
                Ok(rest) if rest.as_os_str().is_empty() => "./".to_string(),
                Ok(rest) => format!("./{}", rest.display()),
                Err(_) => folder.display().to_string(),
            },
            None => folder.display().to_string(),
        };
        self.show_search(window, cx);
        if let Some(s) = &mut self.search {
            s.details_visible = true;
            s.include.update(cx, |i, cx| i.set_text(include, cx));
        }
        self.run_search(cx);
    }

    /// `search.action.excludeFileTypeFromSearch` / `includeFileTypeInSearch`: the selected
    /// file's type goes into the exclude (include) patterns and the search runs again.
    fn add_file_type_pattern(&mut self, exclude: bool, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        let Some(name) = s
            .selected_file()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
        else {
            return;
        };
        let glob = file_type_glob(&name);
        let input = if exclude { &s.exclude } else { &s.include };
        let current = input.read(cx).text().to_string();
        let merged = with_pattern(&current, &glob);
        if merged == current {
            return;
        }
        let input = input.clone();
        s.details_visible = true;
        input.update(cx, |i, cx| i.set_text(&merged, cx));
        self.run_search(cx);
    }
}

pub(super) fn register_menu_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use super::register;
    // The folder comes from the Explorer's menu (`{"path": ...}`) or its selection.
    reg.register(
        crate::commands::meta("filesExplorer.findInFolder", "Find in Folder...", "Search"),
        std::rc::Rc::new(|args: &Args, _window, cx| {
            let target = args.get::<std::path::PathBuf>("path");
            Workbench::update_active(cx, move |wb, w, cx| {
                let folder = target.or_else(|| {
                    let tree = &wb.explorer.as_ref()?.tree;
                    let sel = tree.selected()?;
                    (tree.kind(sel) == Some(nv_workspace::EntryKind::Dir))
                        .then(|| sel.to_path_buf())
                });
                if let Some(folder) = folder {
                    wb.find_in_folder(&folder, w, cx);
                }
            })
        }),
    )
    .expect("unique");
    register(
        reg,
        "search.action.remove",
        "Dismiss",
        Some("Search"),
        |wb, _, cx| {
            if let Some(s) = &mut wb.search {
                s.dismiss_selected();
                cx.notify();
            }
        },
    );
    register(
        reg,
        "search.action.replace",
        "Replace",
        Some("Search"),
        |wb, _, cx| wb.replace_selected(cx),
    );
    register(
        reg,
        "search.action.replaceAllInFile",
        "Replace All",
        Some("Search"),
        |wb, _, cx| wb.replace_selected(cx),
    );
    register(
        reg,
        "search.action.copyMatch",
        "Copy",
        Some("Search"),
        |wb, _, cx| {
            if let Some(text) = wb.search.as_ref().and_then(SearchView::copy_text) {
                copy(text, cx);
            }
        },
    );
    register(
        reg,
        "search.action.copyPath",
        "Copy Path",
        Some("Search"),
        |wb, _, cx| {
            if let Some(path) = wb
                .search
                .as_ref()
                .and_then(|s| s.selected_file())
                .map(|p| p.display().to_string())
            {
                copy(path, cx);
            }
        },
    );
    register(
        reg,
        "search.action.copyAll",
        "Copy All",
        Some("Search"),
        |wb, _, cx| {
            if let Some(s) = &wb.search {
                copy(s.copy_all_text(), cx);
            }
        },
    );
    register(
        reg,
        "search.action.excludeFileTypeFromSearch",
        "Exclude File Type from Search",
        Some("Search"),
        |wb, _, cx| wb.add_file_type_pattern(true, cx),
    );
    register(
        reg,
        "search.action.includeFileTypeInSearch",
        "Include File Type from Search",
        Some("Search"),
        |wb, _, cx| wb.add_file_type_pattern(false, cx),
    );
    register(
        reg,
        "search.action.revealInSideBar",
        "Reveal in Explorer View",
        Some("Search"),
        |wb, w, cx| {
            if let Some(path) = wb
                .search
                .as_ref()
                .and_then(|s| s.selected_file())
                .map(Path::to_path_buf)
            {
                wb.sidebar_visible = true;
                wb.sidebar_view = super::SidebarView::Explorer;
                wb.reveal_in_explorer(path, w, cx);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glob_of_a_file_type_starts_at_the_first_dot() {
        let file = |stem: &str, ext: &str| format!("{stem}.{ext}");
        assert_eq!(file_type_glob(&file("main", "rs")), file("*", "rs"));
        let double = file("test", "ts");
        assert_eq!(file_type_glob(&file("a", &double)), file("*", &double));
        assert_eq!(file_type_glob("Makefile"), "Makefile");
    }

    #[test]
    fn a_pattern_joins_the_list_once() {
        assert_eq!(with_pattern("", "*.rs"), "*.rs");
        assert_eq!(with_pattern("src/**", "*.rs"), "src/**, *.rs");
        assert_eq!(with_pattern("src/**, *.rs", "*.rs"), "src/**, *.rs");
    }
}
