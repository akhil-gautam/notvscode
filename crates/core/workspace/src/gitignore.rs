//! .gitignore rules for the explorer, which shows ignored files dimmed like VS Code's git
//! decorations (`explorer.excludeGitIgnore` is off by default). Each directory's
//! `.gitignore` applies below it, deeper files win, `!` re-includes, and nothing inside an
//! ignored directory can be re-included (git never descends into it). `.git/info/exclude`
//! and, optionally, the user's global excludes file apply after the per-directory files.
use ignore::{
    Match,
    gitignore::{Gitignore, GitignoreBuilder},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct GitIgnore {
    root: PathBuf,
    /// Directory → its `.gitignore` (None: the directory has none).
    per_dir: HashMap<PathBuf, Option<Gitignore>>,
    info_exclude: Option<Gitignore>,
    global: Option<Gitignore>,
}

fn load(dir: &Path, file: &Path) -> Option<Gitignore> {
    if !file.is_file() {
        return None;
    }
    let mut b = GitignoreBuilder::new(dir);
    if let Some(err) = b.add(file) {
        tracing::warn!(file = %file.display(), %err, "bad ignore file; partly used");
    }
    b.build().ok()
}

impl GitIgnore {
    /// Rules for the folder `root`; `global` also reads git's `core.excludesFile`.
    pub fn new(root: &Path, global: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            per_dir: HashMap::new(),
            info_exclude: load(root, &root.join(".git/info/exclude")),
            global: global
                .then(Gitignore::global)
                .and_then(|(g, _)| (!g.is_empty()).then_some(g)),
        }
    }

    /// `.git/info/exclude` of the root.
    pub fn info_exclude_path(&self) -> PathBuf {
        self.root.join(".git/info/exclude")
    }

    /// Forget every cached `.gitignore` and re-read `.git/info/exclude` (a rescan: changes
    /// may have been missed). The global excludes file, outside the folder and read once,
    /// is kept: rescans come in batches, and each would otherwise read git's config again.
    pub fn invalidate_all(&mut self) {
        self.per_dir.clear();
        self.reload_info_exclude();
    }

    /// Forget the cached rules of `dir` (its `.gitignore` changed); `dir == root` also
    /// reloads `.git/info/exclude`.
    pub fn invalidate(&mut self, dir: &Path) {
        self.per_dir.remove(dir);
        if dir == self.root {
            self.reload_info_exclude();
        }
    }

    /// Re-read `.git/info/exclude` (it changed).
    pub fn reload_info_exclude(&mut self) {
        self.info_exclude = load(&self.root, &self.info_exclude_path());
    }

    fn rules(&mut self, dir: &Path) -> Option<&Gitignore> {
        self.per_dir
            .entry(dir.to_path_buf())
            .or_insert_with(|| load(dir, &dir.join(".gitignore")))
            .as_ref()
    }

    /// The verdict for `path` alone (not its parents): the deepest `.gitignore` with an
    /// opinion wins, then `.git/info/exclude`, then the global file.
    fn matched(&mut self, path: &Path, is_dir: bool) -> Match<()> {
        let dirs: Vec<PathBuf> = path
            .ancestors()
            .skip(1)
            .take_while(|d| d.starts_with(&self.root))
            .map(Path::to_path_buf)
            .collect();
        for dir in dirs {
            if let Some(gi) = self.rules(&dir) {
                match gi.matched(path, is_dir) {
                    Match::None => {}
                    m => return m.map(|_| ()),
                }
            }
        }
        for gi in [&self.info_exclude, &self.global].into_iter().flatten() {
            match gi.matched(path, is_dir) {
                Match::None => {}
                m => return m.map(|_| ()),
            }
        }
        Match::None
    }

    /// Whether `path` (absolute, under the root) is ignored: it matches a rule itself or
    /// sits inside an ignored directory.
    pub fn is_ignored(&mut self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return false;
        };
        let parts: Vec<_> = rel.components().collect();
        let mut at = self.root.clone();
        for (i, part) in parts.iter().enumerate() {
            at.push(part);
            let last = i + 1 == parts.len();
            if self
                .matched(&at, if last { is_dir } else { true })
                .is_ignore()
            {
                return true;
            }
        }
        false
    }
}
