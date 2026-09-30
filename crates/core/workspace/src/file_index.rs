//! Quick Open's file list and ranking (`anythingQuickAccess`). The index is built with
//! ripgrep's own walker (the `ignore` crate) under VS Code's file-search rules: hidden
//! files included, ignore files honoured without a git repository and without parent
//! folders' ignore files, symlinks followed, `files.exclude` + `search.exclude` applied.
//! Ranking is VS Code's fuzzy scorer ([`crate::fuzzy`]); recently opened editors come
//! first, matched contiguously like VS Code's editor history.
use crate::{
    ExcludeSet, GitIgnore,
    fuzzy::{self, ItemScore, PreparedQuery, ScoredItem},
};
use regex::Regex;
use std::{
    collections::BTreeSet,
    ops::{Bound, Range},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// VS Code `AnythingQuickAccessProvider` file results limit.
pub const MAX_FILE_RESULTS: usize = 512;
/// Files indexed at most (a guard against enormous folders).
pub const MAX_INDEXED_FILES: usize = 500_000;

pub struct FileIndex {
    root: PathBuf,
    /// Root-relative, '/'-separated.
    files: BTreeSet<String>,
    exclude: ExcludeSet,
    gitignore: Option<GitIgnore>,
}

/// One Quick Open row: VS Code shows `label` (the file name) and `description` (its folder
/// relative to the root, or `~/…` outside it). Highlights are byte ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatch {
    pub path: PathBuf,
    pub label: String,
    pub description: String,
    pub label_highlights: Vec<Range<usize>>,
    pub description_highlights: Vec<Range<usize>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickOpenResults {
    /// "recently opened".
    pub recent: Vec<FileMatch>,
    /// "file results".
    pub files: Vec<FileMatch>,
}

/// A Quick Open query split from a trailing line (and column) suffix, like VS Code's "Go to
/// file and line": `:12`, `:12:5`, `#12`, `(12,5)`, `:12:5-13:2` (the range end is not
/// kept; the editor goes to its start), and a bare `:` or `#` (the file's start).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickOpenQuery {
    pub filter: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// VS Code `quickAccess.ts` `LINE_COLON_PATTERN` (`\d` is ASCII in JS).
static LINE_COLON_PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(
        r"\s?[#:\(](?:line )?([0-9]*)(?:[#:,]([0-9]*))?(?:-([0-9]*)(?:[#:,]([0-9]*))?)?\)?:?\s*$",
    )
    .expect("valid pattern")
});

/// VS Code `extractRangeFromFilter(filter, ['@'])`.
pub fn parse_quick_open_query(query: &str) -> QuickOpenQuery {
    let q = query.trim();
    let plain = || QuickOpenQuery {
        filter: q.to_string(),
        line: None,
        column: None,
    };
    // Go to Symbol's `@` wins unless a line suffix follows it.
    if let Some(at) = q.find('@')
        && (at == 0 || !LINE_COLON_PATTERN.is_match(&q[at + 1..]))
    {
        return plain();
    }
    let Some(caps) = LINE_COLON_PATTERN.captures(q) else {
        return plain();
    };
    // JS `parseInt`: digits or nothing; an overlong number saturates.
    let number = |i: usize| {
        caps.get(i)
            .map(|m| m.as_str())
            .filter(|d| !d.is_empty())
            .map(|d| d.parse::<u32>().unwrap_or(u32::MAX))
    };
    let (line, column) = match number(1) {
        Some(line) => (line, number(2)),
        // "something:" or "something#": the start of the file.
        None => (1, None),
    };
    QuickOpenQuery {
        filter: q[..caps.get(0).map_or(q.len(), |m| m.start())].to_string(),
        line: Some(line),
        column,
    }
}

fn byte_ranges(s: &str, chars: &[Range<usize>]) -> Vec<Range<usize>> {
    let offsets: Vec<usize> = s
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .collect();
    // A match across the folder/name boundary covers the joining `/` too: clip it.
    let last = offsets.len() - 1;
    chars
        .iter()
        .filter(|r| r.start < last)
        .map(|r| offsets[r.start]..offsets[r.end.min(last)])
        .collect()
}

fn tildify(dir: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = dir.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    dir.display().to_string()
}

struct Candidate {
    path: PathBuf,
    label: String,
    description: String,
    full: String,
}

impl Candidate {
    /// `label_only` scores without the folder (VS Code `labelOnlyEditorHistoryPickAccessor`).
    fn item(&self, label_only: bool) -> ScoredItem<'_> {
        ScoredItem {
            label: &self.label,
            description: if label_only { "" } else { &self.description },
            path: &self.full,
        }
    }

    fn into_match(self, score: &ItemScore) -> FileMatch {
        FileMatch {
            label_highlights: byte_ranges(&self.label, &score.label_match),
            description_highlights: byte_ranges(&self.description, &score.description_match),
            path: self.path,
            label: self.label,
            description: self.description,
        }
    }
}

fn rank(
    candidates: Vec<Candidate>,
    query: &PreparedQuery,
    fuzzy: bool,
    label_only: bool,
    limit: usize,
) -> Vec<FileMatch> {
    let mut scored: Vec<(Candidate, ItemScore)> = candidates
        .into_iter()
        .filter_map(|c| {
            let s = fuzzy::score_item(c.item(label_only), query, fuzzy);
            (s.score > 0).then_some((c, s))
        })
        .collect();
    scored.sort_by(|(a, sa), (b, sb)| {
        fuzzy::compare_items(a.item(label_only), sa, b.item(label_only), sb, query)
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(c, s)| c.into_match(&s))
        .collect()
}

impl FileIndex {
    /// Walk `root`. `use_ignore_files` is `search.useIgnoreFiles`; `cancel` stops the walk
    /// early (what was found so far is kept).
    pub fn build(
        root: &Path,
        exclude: ExcludeSet,
        use_ignore_files: bool,
        cancel: &AtomicBool,
    ) -> FileIndex {
        let mut index = FileIndex {
            root: root.to_path_buf(),
            files: BTreeSet::new(),
            gitignore: use_ignore_files.then(|| GitIgnore::new(root, true)),
            exclude,
        };
        let rel_of = |p: &Path, root: &Path| -> Option<String> {
            Some(
                p.strip_prefix(root)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        };
        let exclude = index.exclude.clone();
        let filter_root = root.to_path_buf();
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            .parents(false)
            .require_git(false)
            .follow_links(true)
            .git_ignore(use_ignore_files)
            .git_exclude(use_ignore_files)
            .git_global(use_ignore_files)
            .ignore(use_ignore_files)
            .filter_entry(move |e| {
                let Some(rel) = rel_of(e.path(), &filter_root) else {
                    return true;
                };
                let dir = e.path().parent().map(Path::to_path_buf);
                !exclude.is_excluded(&rel, &|name| {
                    dir.as_ref().is_some_and(|d| d.join(name).exists())
                })
            })
            .build();
        for entry in walker {
            if cancel.load(Ordering::Relaxed) || index.files.len() >= MAX_INDEXED_FILES {
                break;
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            if let Some(rel) = rel_of(entry.path(), root) {
                index.files.insert(rel);
            }
        }
        index
    }

    /// An index over given root-relative paths (tests, restored caches).
    pub fn from_paths(root: &Path, files: Vec<String>) -> FileIndex {
        FileIndex {
            root: root.to_path_buf(),
            files: files.into_iter().collect(),
            exclude: ExcludeSet::default(),
            gitignore: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Root-relative paths, sorted.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(String::as_str)
    }

    fn admits(&mut self, path: &Path, is_dir: bool) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return false;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let dir = path.parent().map(Path::to_path_buf);
        let excluded = rel
            .split('/')
            .scan(String::new(), |acc, part| {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(part);
                Some(acc.clone())
            })
            .any(|prefix| {
                self.exclude.is_excluded(&prefix, &|name| {
                    dir.as_ref().is_some_and(|d| d.join(name).exists())
                })
            });
        if excluded {
            return false;
        }
        match &mut self.gitignore {
            Some(gi) => !gi.is_ignored(path, is_dir),
            None => true,
        }
    }

    /// Update from a watcher batch: vanished paths (and everything under them) leave, new
    /// files join, new folders are walked.
    pub fn apply_changes(&mut self, changed: &[PathBuf]) {
        for path in changed {
            let Ok(rel) = path.strip_prefix(&self.root) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if path.file_name().is_some_and(|n| n == ".gitignore")
                && let (Some(gi), Some(dir)) = (&mut self.gitignore, path.parent())
            {
                gi.invalidate(dir);
            }
            match std::fs::metadata(path) {
                Ok(m) if m.is_file() => {
                    if self.admits(path, false) {
                        self.files.insert(rel);
                    } else {
                        self.files.remove(&rel);
                    }
                }
                Ok(m) if m.is_dir() => {
                    if !self.admits(path, true) {
                        continue;
                    }
                    let found: Vec<PathBuf> = walk_files(path);
                    for f in found {
                        if self.admits(&f, false)
                            && let Ok(r) = f.strip_prefix(&self.root)
                        {
                            self.files.insert(r.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
                _ => self.remove_tree(&rel),
            }
        }
    }

    /// Drop `rel` and everything under it: a range of the sorted set, not a scan.
    fn remove_tree(&mut self, rel: &str) {
        self.files.remove(rel);
        let prefix = format!("{rel}/");
        let under: Vec<String> = self
            .files
            .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
            .take_while(|f| f.starts_with(&prefix))
            .cloned()
            .collect();
        for f in under {
            self.files.remove(&f);
        }
    }

    /// Rank the index and `history` (most recent first, absolute paths) for `query`. An
    /// empty query lists the history alone. Files already in the recent section are not
    /// repeated.
    pub fn search(&self, query: &str, history: &[PathBuf], limit: usize) -> QuickOpenResults {
        let prepared = fuzzy::prepare_query(query);
        let recent_candidates: Vec<Candidate> = history.iter().map(|p| self.candidate(p)).collect();
        let recent = if prepared.is_empty() {
            recent_candidates
                .into_iter()
                .take(limit)
                .map(|c| c.into_match(&ItemScore::default()))
                .collect()
        } else {
            // VS Code `getEditorHistoryPicks`: contiguous matching, on the file name alone
            // unless the query has a path separator.
            rank(
                recent_candidates,
                &prepared,
                false,
                !prepared.contains_path_separator,
                limit,
            )
        };
        if prepared.is_empty() {
            return QuickOpenResults {
                recent,
                files: Vec::new(),
            };
        }
        let files = self
            .files
            .iter()
            .map(|rel| self.root.join(rel))
            .filter(|p| !recent.iter().any(|r| r.path == *p))
            .map(|p| self.candidate(&p))
            .collect();
        QuickOpenResults {
            files: rank(files, &prepared, true, false, limit.min(MAX_FILE_RESULTS)),
            recent,
        }
    }

    fn candidate(&self, path: &Path) -> Candidate {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or(Path::new(""));
        let description = match parent.strip_prefix(&self.root) {
            Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
            Err(_) => tildify(parent),
        };
        Candidate {
            path: path.to_path_buf(),
            full: path.to_string_lossy().into_owned(),
            label,
            description,
        }
    }
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    ignore::WalkBuilder::new(dir)
        .standard_filters(false)
        .follow_links(true)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .collect()
}
