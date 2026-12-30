//! The explorer's tree: the root folder's entries, loaded one directory at a time, sorted
//! folders-first by [`compare_file_names_default`], flattened into rows for the list, with VS Code's
//! list keyboard navigation. Nodes are keyed by absolute path so watcher batches map onto
//! them directly. The model does no IO except through [`read_dir_entries`], which callers
//! run off the UI thread and feed back with [`FileTree::set_children`].
use crate::{ExcludeSet, GitIgnore, SortKey, SortOptions, compare_entries};
use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    io,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
}

/// One directory entry as read from disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    /// True for directories and for symlinks to directories.
    pub is_dir: bool,
    pub is_symlink: bool,
    /// Modification time in milliseconds since the epoch, when it was read
    /// ([`read_dir_entries_with_times`]).
    pub mtime: Option<i64>,
}

/// List `dir` (not recursive). Entries whose type cannot be read are skipped.
pub fn read_dir_entries(dir: &Path) -> io::Result<Vec<DirEntryInfo>> {
    read_dir(dir, false)
}

/// [`read_dir_entries`] with each entry's modification time (a `stat` per entry): what
/// `explorer.sortOrder: "modified"` sorts by.
pub fn read_dir_entries_with_times(dir: &Path) -> io::Result<Vec<DirEntryInfo>> {
    read_dir(dir, true)
}

fn read_dir(dir: &Path, times: bool) -> io::Result<Vec<DirEntryInfo>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        let is_symlink = ft.is_symlink();
        let is_dir = if is_symlink {
            entry.path().is_dir()
        } else {
            ft.is_dir()
        };
        // Followed, like the explorer's `stat`: a link shows its target's time.
        let mtime = if times {
            std::fs::metadata(entry.path())
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
        } else {
            None
        };
        out.push(DirEntryInfo {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir,
            is_symlink,
            mtime,
        });
    }
    Ok(out)
}

#[derive(Clone, Debug)]
struct Node {
    name: String,
    kind: EntryKind,
    is_symlink: bool,
    /// Sorted children; `None` until the directory is loaded.
    children: Option<Vec<PathBuf>>,
    /// The last listing failed (no permission, gone): shown empty, and read again only
    /// when expanded again, on a watcher event inside it or on a refresh.
    load_failed: bool,
    expanded: bool,
    /// Hidden by `files.exclude` (or by .gitignore with `explorer.excludeGitIgnore`).
    excluded: bool,
    /// Shown despite matching excludes because an exception could match beneath it
    /// (VS Code's `foldersLeadingToExceptions`); its children get `isParentExcluded`.
    leading_to_exceptions: bool,
    /// Matched by .gitignore (drawn dimmed).
    ignored: bool,
    mtime: Option<i64>,
}

/// A visible row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    /// 0 for the root folder's direct children.
    pub depth: usize,
    pub kind: EntryKind,
    pub expanded: bool,
    /// Expanded but not loaded yet.
    pub loading: bool,
    pub ignored: bool,
    pub is_symlink: bool,
    /// `explorer.compactFolders`: the folders this row shows as `a/b/c`, outermost first;
    /// `path` is the last (the real folder the row expands and collapses). Empty for a row
    /// that is one entry.
    pub compressed: Vec<PathBuf>,
}

thread_local! {
    static LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A set whose every membership test adds the probes it made to the count below. It is
/// the one place [`FileTree::set_children`] asks "is this name in the listing": a scan of
/// the elements instead of a hash probe would add one per element compared.
struct ProbeSet<T: std::hash::Hash + Eq>(HashSet<T>);

impl<T: std::hash::Hash + Eq> ProbeSet<T> {
    fn new(items: impl Iterator<Item = T>) -> Self {
        ProbeSet(items.collect())
    }

    fn contains<Q>(&self, item: &Q) -> bool
    where
        T: std::borrow::Borrow<Q>,
        Q: std::hash::Hash + Eq + ?Sized,
    {
        // One hash probe.
        LOOKUPS.with(|n| n.set(n.get() + 1));
        self.0.contains(item)
    }
}

/// Membership probes [`FileTree::set_children`] made on this thread so far (the sibling
/// test of a `when` exclude and the entries that vanished): comparisons, so a scan per
/// entry shows as a count per entry times the listing. Tests bound the work of a huge
/// listing by this, not by wall time.
pub fn listing_lookup_count() -> usize {
    LOOKUPS.with(std::cell::Cell::get)
}

pub struct FileTree {
    root: PathBuf,
    nodes: BTreeMap<PathBuf, Node>,
    exclude: ExcludeSet,
    gitignore: GitIgnore,
    hide_ignored: bool,
    selected: Option<PathBuf>,
    /// Counts changes of the selection, so a cache keyed on it can tell a re-selection.
    selection_epoch: u64,
    sort: SortOptions,
    /// `explorer.compactFolders`.
    compact: bool,
    /// The visible rows, built on first use after the tree's structure last changed.
    rows_cache: RefCell<Option<Rc<Vec<Row>>>>,
    /// How many times the rows were built.
    row_builds: Cell<usize>,
}

fn sort_entries(
    nodes: &BTreeMap<PathBuf, Node>,
    a: &Path,
    b: &Path,
    sort: SortOptions,
) -> Ordering {
    fn key(n: &Node) -> SortKey<'_> {
        SortKey {
            name: &n.name,
            is_dir: n.kind == EntryKind::Dir,
            mtime: n.mtime,
        }
    }
    compare_entries(key(&nodes[a]), key(&nodes[b]), sort)
}

impl FileTree {
    pub fn new(root: &Path, exclude: ExcludeSet, gitignore: GitIgnore, hide_ignored: bool) -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            root.to_path_buf(),
            Node {
                name: root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root.display().to_string()),
                kind: EntryKind::Dir,
                is_symlink: false,
                children: None,
                load_failed: false,
                expanded: true,
                excluded: false,
                leading_to_exceptions: false,
                ignored: false,
                mtime: None,
            },
        );
        Self {
            root: root.to_path_buf(),
            nodes,
            exclude,
            gitignore,
            hide_ignored,
            selected: None,
            selection_epoch: 0,
            sort: SortOptions::default(),
            compact: false,
            rows_cache: RefCell::new(None),
            row_builds: Cell::new(0),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.nodes.contains_key(path)
    }

    pub fn kind(&self, path: &Path) -> Option<EntryKind> {
        self.nodes.get(path).map(|n| n.kind)
    }

    /// A directory in the tree whose entries have not been read.
    pub fn needs_load(&self, dir: &Path) -> bool {
        self.nodes
            .get(dir)
            .is_some_and(|n| n.kind == EntryKind::Dir && n.children.is_none())
    }

    pub fn is_expanded(&self, dir: &Path) -> bool {
        self.nodes.get(dir).is_some_and(|n| n.expanded)
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default()
    }

    fn filter_flags(
        &self,
        rel: &str,
        is_dir: bool,
        hide: bool,
        parent_excluded: bool,
        has_sibling: &dyn Fn(&str) -> bool,
    ) -> (bool, bool) {
        if self.exclude.has_exceptions() {
            let d = self
                .exclude
                .pat(rel, is_dir, parent_excluded, hide, has_sibling);
            if !d.is_excluded {
                (false, false)
            } else if d.is_visited {
                (false, true)
            } else {
                (true, false)
            }
        } else {
            (
                self.exclude.matches_exclude(rel, has_sibling) || hide,
                false,
            )
        }
    }

    /// Replace the listing of `dir` (ignored when `dir` is not a folder in the tree).
    /// Surviving entries keep their loaded children and expansion; vanished ones are
    /// dropped with their subtrees (a vanished selection moves to `dir`, or is cleared when
    /// `dir` is the root).
    pub fn set_children(&mut self, dir: &Path, entries: Vec<DirEntryInfo>) {
        self.dirty();
        if self.nodes.get(dir).is_none_or(|n| n.kind != EntryKind::Dir) {
            return;
        }
        let names = ProbeSet::new(entries.iter().map(|e| e.name.clone()));
        let parent_excluded = self
            .nodes
            .get(dir)
            .is_some_and(|p| p.excluded || p.leading_to_exceptions);
        let mut kids = Vec::with_capacity(entries.len());
        for e in entries {
            let path = dir.join(&e.name);
            let kind = if e.is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            let rel = self.rel(&path);
            let ignored = self.gitignore.is_ignored(&path, e.is_dir);
            let (excluded, leading_to_exceptions) = self.filter_flags(
                &rel,
                e.is_dir,
                self.hide_ignored && ignored,
                parent_excluded,
                &|n| names.contains(n),
            );
            match self.nodes.get_mut(&path) {
                Some(n) if n.kind == kind => {
                    n.excluded = excluded;
                    n.leading_to_exceptions = leading_to_exceptions;
                    n.ignored = ignored;
                    n.is_symlink = e.is_symlink;
                    n.mtime = e.mtime;
                }
                _ => {
                    self.remove_subtree(&path);
                    self.nodes.insert(
                        path.clone(),
                        Node {
                            name: e.name,
                            kind,
                            is_symlink: e.is_symlink,
                            children: None,
                            load_failed: false,
                            expanded: false,
                            excluded,
                            leading_to_exceptions,
                            ignored,
                            mtime: e.mtime,
                        },
                    );
                }
            }
            kids.push(path);
        }
        let old = self
            .nodes
            .get_mut(dir)
            .and_then(|n| n.children.take())
            .unwrap_or_default();
        let kept = ProbeSet::new(kids.iter());
        for gone in old.iter().filter(|p| !kept.contains(p)) {
            self.remove_subtree(gone);
        }
        let sort = self.sort;
        kids.sort_by(|a, b| sort_entries(&self.nodes, a, b, sort));
        if let Some(n) = self.nodes.get_mut(dir) {
            n.children = Some(kids);
            n.load_failed = false;
        }
        if let Some(sel) = &self.selected
            && !self.nodes.contains_key(sel)
        {
            // The root is never selectable: a delete of `selected()` must not reach it.
            self.set_selected((dir != self.root).then(|| dir.to_path_buf()));
        }
    }

    /// `explorer.sortOrder`, `.sortOrderLexicographicOptions` and `.sortOrderReverse`: every
    /// loaded folder is sorted again, in place (nothing is read). Whether this changed anything.
    pub fn set_sort(&mut self, sort: SortOptions) -> bool {
        if self.sort == sort {
            return false;
        }
        self.sort = sort;
        self.dirty();
        let dirs: Vec<PathBuf> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.children.is_some())
            .map(|(p, _)| p.clone())
            .collect();
        for dir in dirs {
            let Some(mut kids) = self.nodes.get_mut(&dir).and_then(|n| n.children.take()) else {
                continue;
            };
            kids.sort_by(|a, b| sort_entries(&self.nodes, a, b, sort));
            if let Some(n) = self.nodes.get_mut(&dir) {
                n.children = Some(kids);
            }
        }
        true
    }

    pub fn sort_options(&self) -> SortOptions {
        self.sort
    }

    /// `explorer.compactFolders`.
    pub fn set_compact(&mut self, compact: bool) {
        if self.compact != compact {
            self.compact = compact;
            self.dirty();
        }
    }

    pub fn is_compact(&self) -> bool {
        self.compact
    }

    /// Listing `dir` failed: show it empty (VS Code returns no children for a folder it
    /// cannot read) and stop a reveal there, instead of asking for it again.
    pub fn set_load_failed(&mut self, dir: &Path) {
        self.dirty();
        if self.nodes.get(dir).is_none_or(|n| n.kind != EntryKind::Dir) {
            return;
        }
        self.set_children(dir, Vec::new());
        if let Some(n) = self.nodes.get_mut(dir) {
            n.load_failed = true;
        }
    }

    fn remove_subtree(&mut self, path: &Path) {
        if let Some(node) = self.nodes.remove(path) {
            for child in node.children.unwrap_or_default() {
                self.remove_subtree(&child);
            }
        }
    }

    /// Change the exclude rules (settings changed). Recomputed for every loaded entry; no
    /// directory needs re-reading.
    pub fn set_filter(&mut self, exclude: ExcludeSet, gitignore: GitIgnore, hide_ignored: bool) {
        self.exclude = exclude;
        self.gitignore = gitignore;
        self.hide_ignored = hide_ignored;
        self.refilter();
    }

    fn refilter(&mut self) {
        self.dirty();
        let dirs: Vec<PathBuf> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.children.is_some())
            .map(|(p, _)| p.clone())
            .collect();
        for dir in dirs {
            let kids = self.nodes[&dir].children.clone().unwrap_or_default();
            let names: HashSet<String> = kids.iter().map(|k| self.nodes[k].name.clone()).collect();
            let parent_excluded = self
                .nodes
                .get(&dir)
                .is_some_and(|p| p.excluded || p.leading_to_exceptions);
            for kid in kids {
                let is_dir = self.nodes[&kid].kind == EntryKind::Dir;
                let rel = self.rel(&kid);
                let ignored = self.gitignore.is_ignored(&kid, is_dir);
                let (excluded, leading_to_exceptions) = self.filter_flags(
                    &rel,
                    is_dir,
                    self.hide_ignored && ignored,
                    parent_excluded,
                    &|n| names.contains(n),
                );
                if let Some(n) = self.nodes.get_mut(&kid) {
                    n.ignored = ignored;
                    n.excluded = excluded;
                    n.leading_to_exceptions = leading_to_exceptions;
                }
            }
        }
    }

    /// Expand `dir`. True when it still has to be loaded (call [`read_dir_entries`] and
    /// [`FileTree::set_children`]).
    pub fn expand(&mut self, dir: &Path) -> bool {
        self.dirty();
        match self.nodes.get_mut(dir) {
            Some(n) if n.kind == EntryKind::Dir => {
                // Expanding a folder that failed to list tries again (not while it is
                // already open: a reveal passing through must not retry it).
                let retry = n.load_failed && !n.expanded;
                n.expanded = true;
                n.children.is_none() || retry
            }
            _ => false,
        }
    }

    /// `autoExpandCompressedChildren`: an expanded folder (not the root) whose only listed
    /// entry is a folder opens it, and so on down the chain. The folder that still has to be
    /// loaded is returned (the caller reads it and calls this again for it); `None` when
    /// the chain ends or compact folders are off.
    pub fn auto_expand_single_child(&mut self, dir: &Path) -> Option<PathBuf> {
        if !self.compact || dir == self.root {
            return None;
        }
        let mut at = dir.to_path_buf();
        loop {
            let node = self.nodes.get(&at)?;
            if !node.expanded {
                return None;
            }
            let [only] = node.children.as_deref()? else {
                return None;
            };
            let child = self.nodes.get(only)?;
            if child.kind != EntryKind::Dir || child.excluded {
                return None;
            }
            let only = only.clone();
            if self.expand(&only) {
                return Some(only);
            }
            at = only;
        }
    }

    pub fn collapse(&mut self, dir: &Path) {
        self.dirty();
        if dir == self.root {
            return;
        }
        if let Some(n) = self.nodes.get_mut(dir) {
            n.expanded = false;
        }
    }

    /// Toggle a folder; true when expanding needs a load.
    pub fn toggle(&mut self, dir: &Path) -> bool {
        if self.is_expanded(dir) {
            self.collapse(dir);
            false
        } else {
            self.expand(dir)
        }
    }

    /// `workbench.files.action.collapseExplorerFolders`.
    pub fn collapse_all(&mut self) {
        self.dirty();
        let root = self.root.clone();
        for (p, n) in self.nodes.iter_mut() {
            if *p != root {
                n.expanded = false;
            }
        }
    }

    /// The visible rows: the root's children, and the children of every expanded folder
    /// whose ancestors are all expanded, depth first. Excluded entries are skipped.
    pub fn rows(&self) -> Vec<Row> {
        self.rows_shared().as_ref().clone()
    }

    /// [`Self::rows`] without a copy: built once per change of the tree's structure.
    pub fn rows_shared(&self) -> Rc<Vec<Row>> {
        if let Some(rows) = &*self.rows_cache.borrow() {
            return rows.clone();
        }
        self.row_builds.set(self.row_builds.get() + 1);
        let mut out = Vec::new();
        self.push_rows(&self.root, 0, &mut out);
        let rows = Rc::new(out);
        *self.rows_cache.borrow_mut() = Some(rows.clone());
        rows
    }

    /// How many times the rows were built (for tests).
    #[doc(hidden)]
    pub fn row_builds(&self) -> usize {
        self.row_builds.get()
    }

    /// Whether the open folder `dir` shows any row under it.
    pub fn has_visible_children(&self, dir: &Path) -> bool {
        let Some(n) = self.nodes.get(dir) else {
            return false;
        };
        n.kind == EntryKind::Dir
            && n.expanded
            && n.children
                .as_ref()
                .is_some_and(|kids| kids.iter().any(|k| !self.nodes[k].excluded))
    }

    fn dirty(&mut self) {
        *self.rows_cache.get_mut() = None;
    }

    fn push_rows(&self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        let Some(kids) = self.nodes.get(dir).and_then(|n| n.children.as_ref()) else {
            return;
        };
        for kid in kids {
            let n = &self.nodes[kid];
            if n.excluded {
                continue;
            }
            if self.compact && n.kind == EntryKind::Dir {
                let chain = self.chain_from(kid);
                if chain.len() > 1 {
                    let last = chain[chain.len() - 1];
                    let ln = &self.nodes[last];
                    let mut row = Self::row(last, ln, depth);
                    row.name = chain
                        .iter()
                        .map(|p| self.nodes[*p].name.as_str())
                        .collect::<Vec<_>>()
                        .join("/");
                    row.compressed = chain.iter().map(|p| (*p).clone()).collect();
                    out.push(row);
                    if ln.expanded {
                        self.push_rows(last, depth + 1, out);
                    }
                    continue;
                }
            }
            out.push(Self::row(kid, n, depth));
            if n.kind == EntryKind::Dir && n.expanded {
                self.push_rows(kid, depth + 1, out);
            }
        }
    }

    /// The folders `explorer.compactFolders` shows as one row from folder `first`: it, then
    /// its only child while that is a folder (and the folder it came from is loaded).
    fn chain_from<'a>(&'a self, first: &'a PathBuf) -> Vec<&'a PathBuf> {
        let mut chain = vec![first];
        let mut at = first;
        while let Some(kids) = self.nodes.get(at).and_then(|n| n.children.as_ref()) {
            // Every listed entry counts, the excluded ones too (the data source's children,
            // before the tree's filter).
            match kids.as_slice() {
                [only] if self.nodes[only].kind == EntryKind::Dir && !self.nodes[only].excluded => {
                    chain.push(only);
                    at = only;
                }
                _ => break,
            }
        }
        chain
    }

    fn row(path: &Path, n: &Node, depth: usize) -> Row {
        Row {
            path: path.to_path_buf(),
            name: n.name.clone(),
            depth,
            kind: n.kind,
            expanded: n.kind == EntryKind::Dir && n.expanded,
            loading: n.kind == EntryKind::Dir && n.expanded && n.children.is_none(),
            ignored: n.ignored,
            is_symlink: n.is_symlink,
            compressed: Vec::new(),
        }
    }

    /// The folders whose listing is loaded, in path order.
    pub fn loaded_dirs(&self) -> Vec<PathBuf> {
        self.nodes
            .iter()
            .filter(|(_, n)| n.children.is_some())
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Every loaded row, the children of collapsed folders too, depth first, each with
    /// whether it is visible (its ancestors are all expanded): what a tree's find filter
    /// runs over. Excluded entries are skipped.
    pub fn loaded_rows(&self) -> Vec<(Row, bool)> {
        let mut out = Vec::new();
        self.push_loaded_rows(&self.root, 0, true, &mut out);
        out
    }

    fn push_loaded_rows(&self, dir: &Path, depth: usize, shown: bool, out: &mut Vec<(Row, bool)>) {
        let Some(kids) = self.nodes.get(dir).and_then(|n| n.children.as_ref()) else {
            return;
        };
        for kid in kids {
            let n = &self.nodes[kid];
            if n.excluded {
                continue;
            }
            out.push((Self::row(kid, n, depth), shown));
            if n.kind == EntryKind::Dir {
                self.push_loaded_rows(kid, depth + 1, shown && n.expanded, out);
            }
        }
    }

    /// Folders to re-read for a watcher batch: the loaded parents of the changed paths
    /// (first seen first), or every loaded folder on a rescan. A changed `.gitignore` or
    /// `.git/info/exclude`, or a rescan, also refreshes the dimming.
    pub fn dirs_to_reload(&mut self, changed: &[PathBuf], rescan: bool) -> Vec<PathBuf> {
        let mut gitignore_changed = rescan;
        if rescan {
            self.gitignore.invalidate_all();
        }
        let info_exclude = self.gitignore.info_exclude_path();
        for p in changed {
            if p.file_name().is_some_and(|n| n == ".gitignore")
                && let Some(dir) = p.parent()
            {
                self.gitignore.invalidate(dir);
                gitignore_changed = true;
            } else if *p == info_exclude {
                self.gitignore.reload_info_exclude();
                gitignore_changed = true;
            }
        }
        if gitignore_changed {
            self.refilter();
        }
        if rescan {
            return self
                .nodes
                .iter()
                .filter(|(_, n)| n.children.is_some())
                .map(|(p, _)| p.clone())
                .collect();
        }
        let mut out: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<&Path> = HashSet::new();
        for p in changed {
            let Some(parent) = p.parent() else { continue };
            if self.nodes.get(parent).is_some_and(|n| n.children.is_some()) && seen.insert(parent) {
                out.push(parent.to_path_buf());
            }
        }
        out
    }

    // ---- selection and keyboard navigation (VS Code list semantics) ------------------

    pub fn selected(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    /// Changes whenever the selection is set (even to the same path).
    pub fn selection_epoch(&self) -> u64 {
        self.selection_epoch
    }

    fn set_selected(&mut self, path: Option<PathBuf>) {
        self.selected = path;
        self.selection_epoch += 1;
    }

    pub fn select(&mut self, path: &Path) {
        if self.nodes.contains_key(path) && path != self.root {
            self.set_selected(Some(path.to_path_buf()));
        }
    }

    pub fn clear_selection(&mut self) {
        self.set_selected(None);
    }

    fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let sel = self.selected.as_ref()?;
        rows.iter()
            .position(|r| &r.path == sel || r.compressed.contains(sel))
    }

    fn select_row(&mut self, rows: &[Row], ix: usize) {
        if let Some(r) = rows.get(ix) {
            self.set_selected(Some(r.path.clone()));
        }
    }

    /// After `path` is deleted: the next visible row past it and its subtree, else the row
    /// before it, else nothing (VS Code's explorer moves focus the same way).
    pub fn select_after_deleting(&mut self, path: &Path) {
        let rows = self.rows_shared();
        let Some(ix) = rows.iter().position(|r| r.path == path) else {
            return;
        };
        let next = rows[ix + 1..]
            .iter()
            .position(|r| !r.path.starts_with(path))
            .map(|i| ix + 1 + i);
        match next.or(ix.checked_sub(1)) {
            Some(i) => self.select_row(&rows, i),
            None => self.clear_selection(),
        }
    }

    /// `list.focusDown`: the next row (the first when nothing is selected).
    pub fn key_down(&mut self) {
        let rows = self.rows_shared();
        let ix = match self.selected_index(&rows) {
            Some(i) => (i + 1).min(rows.len().saturating_sub(1)),
            None => 0,
        };
        self.select_row(&rows, ix);
    }

    /// `list.focusUp`.
    pub fn key_up(&mut self) {
        let rows = self.rows_shared();
        let ix = match self.selected_index(&rows) {
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        self.select_row(&rows, ix);
    }

    /// `list.focusFirst` / `list.focusLast`.
    pub fn key_home(&mut self) {
        let rows = self.rows_shared();
        self.select_row(&rows, 0);
    }
    pub fn key_end(&mut self) {
        let rows = self.rows_shared();
        self.select_row(&rows, rows.len().saturating_sub(1));
    }

    /// `list.expand` (right): expand a collapsed folder, or move into an expanded one.
    /// Returns a folder that needs loading.
    pub fn key_right(&mut self) -> Option<PathBuf> {
        let sel = self.selected.clone()?;
        let node = self.nodes.get(&sel)?;
        if node.kind != EntryKind::Dir {
            return None;
        }
        if !node.expanded {
            return self.expand(&sel).then_some(sel);
        }
        let rows = self.rows_shared();
        let first = rows.iter().skip_while(|r| r.path != sel).nth(1).cloned();
        if let Some(r) = first.filter(|r| r.path.parent() == Some(sel.as_path())) {
            self.set_selected(Some(r.path));
        }
        None
    }

    /// `list.collapse` (left): collapse an expanded folder, or move to the parent folder.
    pub fn key_left(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        if self.is_expanded(&sel) && self.kind(&sel) == Some(EntryKind::Dir) {
            self.collapse(&sel);
            return;
        }
        if let Some(parent) = sel.parent()
            && parent != self.root
            && self.nodes.contains_key(parent)
        {
            self.set_selected(Some(parent.to_path_buf()));
        }
    }

    /// `workbench.files.action.showActiveFileInExplorer`: expand every ancestor of `path`
    /// and select it. Returns the outermost ancestor that still has to be loaded (call
    /// again after loading it); empty when done or when `path` is outside the root.
    pub fn reveal(&mut self, path: &Path) -> Vec<PathBuf> {
        self.dirty();
        if !path.starts_with(&self.root) || path == self.root {
            return Vec::new();
        }
        let mut ancestors: Vec<PathBuf> = path
            .ancestors()
            .skip(1)
            .take_while(|a| *a != self.root)
            .map(Path::to_path_buf)
            .collect();
        ancestors.reverse();
        if self.needs_load(&self.root.clone()) {
            return vec![self.root.clone()];
        }
        for dir in ancestors {
            if self.nodes.get(&dir).is_none_or(|n| n.load_failed) {
                return Vec::new();
            }
            if self.expand(&dir) {
                return vec![dir];
            }
        }
        self.select(path);
        Vec::new()
    }
}
