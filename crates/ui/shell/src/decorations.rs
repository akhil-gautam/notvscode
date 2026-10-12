//! The Explorer's file decorations (VS Code's `explorer.decorations.*`): the colour, the
//! badge and the strike-through the Git and problems providers give a file, and what a folder
//! shows of the files below it. Everything is worked out once per change of the diagnostics,
//! the repository status or the settings (the stamp), never once per frame.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::tab_decorations::{
    DecorationData, TabDecoration, git_decoration, marker_decoration, merge,
};

/// Decorations by path: a file's own, a folder's from what lies below it.
#[derive(Default)]
pub(crate) struct FileDecorations {
    stamp: Option<(u64, u64, u64)>,
    by_path: HashMap<PathBuf, Rc<TabDecoration>>,
    rebuilds: u64,
}

/// What a folder collects of the files below it: the heaviest colour and any strike-through.
#[derive(Clone, Default)]
struct Below {
    color: Option<(u32, &'static str)>,
    strike: bool,
}

impl Below {
    fn add(&mut self, d: &DecorationData) {
        if let Some(color) = d.color
            && self.color.is_none_or(|(w, _)| d.weight > w)
        {
            self.color = Some((d.weight, color));
        }
        self.strike |= d.strikethrough;
    }

    fn data(&self) -> DecorationData {
        DecorationData {
            weight: self.color.map_or(0, |(w, _)| w),
            color: self.color.map(|(_, c)| c),
            letter: None,
            tooltip: None,
            strikethrough: self.strike,
        }
    }
}

/// The decorations of every path with something to show. `root` bounds the folders that
/// collect from below.
pub(crate) fn build(
    root: &Path,
    git: Option<&nv_scm::RepoState>,
    diagnostics: Option<&nv_lsp::DiagnosticStore>,
) -> HashMap<PathBuf, Rc<TabDecoration>> {
    // Own data and whether it bubbles up, by path.
    let mut own: HashMap<PathBuf, Vec<(DecorationData, bool)>> = HashMap::new();
    if let Some(state) = git {
        // Merge, then working tree, then index: the first group naming a path decorates it.
        for list in [&state.merge, &state.working_tree, &state.index] {
            for r in list {
                let entries = own.entry(r.path.clone()).or_default();
                if entries.iter().any(|(d, _)| d.weight == 10) {
                    continue;
                }
                use nv_scm::status::Status::{Deleted, IndexDeleted};
                let bubble = !matches!(r.status, Deleted | IndexDeleted);
                entries.push((git_decoration(r.status), bubble));
            }
        }
    }
    if let Some(store) = diagnostics {
        for path in store.files() {
            let (mut errors, mut warnings) = (0, 0);
            for marker in store.markers(path) {
                match marker.severity {
                    nv_lsp::Severity::Error => errors += 1,
                    nv_lsp::Severity::Warning => warnings += 1,
                    _ => {}
                }
            }
            if let Some(d) = marker_decoration(errors, warnings) {
                own.entry(path.to_path_buf()).or_default().push((d, true));
            }
        }
    }
    let mut below: HashMap<PathBuf, Below> = HashMap::new();
    for (path, entries) in &own {
        for (d, bubble) in entries {
            if !bubble {
                continue;
            }
            for dir in path.ancestors().skip(1) {
                if !dir.starts_with(root) || dir == root {
                    break;
                }
                below.entry(dir.to_path_buf()).or_default().add(d);
            }
        }
    }
    let mut out: HashMap<PathBuf, Rc<TabDecoration>> = HashMap::new();
    for (path, entries) in own {
        let data: Vec<DecorationData> = entries.into_iter().map(|(d, _)| d).collect();
        let b = below.remove(&path);
        let (data, bubble) = match b {
            Some(b) => {
                let mut data = data;
                data.push(b.data());
                (data, false)
            }
            None => (data, false),
        };
        if let Some(d) = merge(data, bubble).filter(|d| *d != TabDecoration::default()) {
            out.insert(path, Rc::new(d));
        }
    }
    for (path, b) in below {
        if let Some(d) = merge(vec![b.data()], true) {
            out.insert(path, Rc::new(d));
        }
    }
    out
}

impl crate::workbench::Workbench {
    /// What the Explorer draws for `path` besides its name, or `None`. The cache is rebuilt
    /// when the diagnostics, the repository status or the settings change; a call is a lookup
    /// and a reference count.
    pub(crate) fn explorer_decoration(&self, path: &Path) -> Option<Rc<TabDecoration>> {
        let stamp = self.decoration_stamp();
        let mut cache = self.explorer_decorations.borrow_mut();
        if cache.stamp != Some(stamp) {
            let on = self.decoration_settings();
            let root = self.folder.clone().unwrap_or_default();
            cache.by_path = build(
                &root,
                self.scm.state().filter(|_| on.git),
                self.diagnostics().filter(|_| on.problems),
            );
            cache.stamp = Some(stamp);
            cache.rebuilds += 1;
        }
        cache.by_path.get(path).cloned()
    }

    /// [`Workbench::explorer_decoration`], owned. For tests.
    #[doc(hidden)]
    pub fn explorer_row_decoration(&self, path: &Path) -> Option<TabDecoration> {
        self.explorer_decoration(path).map(|d| (*d).clone())
    }

    /// How many times the Explorer's decorations were worked out. For tests.
    #[doc(hidden)]
    pub fn explorer_decoration_rebuilds(&self) -> u64 {
        self.explorer_decorations.borrow().rebuilds
    }
}
