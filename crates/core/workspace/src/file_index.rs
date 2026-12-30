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
    collections::{BTreeSet, HashSet},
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
    /// `None` while a [`ChangePlan`] is being computed with them elsewhere.
    rules: Option<IndexRules>,
}

/// What decides which paths belong in the index: the exclude globs and the ignore files.
/// Planning a watcher batch needs them (and the disk), applying it does not, so they can
/// travel to a background thread and back.
pub struct IndexRules {
    root: PathBuf,
    exclude: ExcludeSet,
    gitignore: Option<GitIgnore>,
}

/// One step of a [`ChangePlan`].
#[derive(Debug)]
enum IndexOp {
    /// A path and everything under it leaves.
    Remove(String),
    /// Root-relative files join.
    Add(Vec<String>),
}

/// The index change a watcher batch amounts to, computed without touching the index.
#[derive(Debug, Default)]
pub struct ChangePlan {
    ops: Vec<IndexOp>,
    /// An ignore file changed: what it ignores changed with it, so the index is rebuilt.
    pub rebuild: bool,
}

thread_local! {
    static SYNC_STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Stats made by [`IndexRules::plan`] on this thread so far. Tests bound the work a thread
/// does (the UI thread must make none) by this count rather than by wall time.
pub fn sync_stat_count() -> usize {
    SYNC_STATS.with(std::cell::Cell::get)
}

fn stat(path: &Path) -> std::io::Result<std::fs::Metadata> {
    SYNC_STATS.with(|c| c.set(c.get() + 1));
    std::fs::metadata(path)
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
/// file and line": `:12`, `:12:5`, `#12`, `(12,5)`, a range `:12:5-13:2` (selected), and a
/// bare `:` or `#` (the file's start).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickOpenQuery {
    pub filter: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// A range's end as (line, column); the column is 1 when not given.
    pub end: Option<(u32, u32)>,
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
        end: None,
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
    let (line, column, end) = match number(1) {
        Some(line) => (
            line,
            number(2),
            number(3).map(|end| (end, number(4).unwrap_or(1))),
        ),
        // "something:" or "something#": the start of the file.
        None => (1, None, None),
    };
    QuickOpenQuery {
        filter: q[..caps.get(0).map_or(q.len(), |m| m.start())].to_string(),
        line: Some(line),
        column,
        end,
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
    let home = std::env::var_os("HOME").map(PathBuf::from);
    crate::tildify(dir, home.as_deref())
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
            rules: Some(IndexRules {
                root: root.to_path_buf(),
                gitignore: use_ignore_files.then(|| GitIgnore::new(root, true)),
                exclude,
            }),
        };
        let rel_of = |p: &Path, root: &Path| -> Option<String> {
            Some(
                p.strip_prefix(root)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        };
        let exclude = index
            .rules
            .as_ref()
            .map(|r| r.exclude.clone())
            .unwrap_or_default();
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
                if rel.is_empty() {
                    return true;
                }
                let dir = e.path().parent().map(Path::to_path_buf);
                let has_sib = |name: &str| dir.as_ref().is_some_and(|d| d.join(name).exists());
                if e.file_type().is_some_and(|t| t.is_dir()) {
                    exclude.is_dir_visited(&rel, &has_sib)
                } else {
                    !exclude.is_path_excluded(&rel, &has_sib)
                }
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
            rules: Some(IndexRules {
                root: root.to_path_buf(),
                exclude: ExcludeSet::default(),
                gitignore: None,
            }),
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

    /// The rules, to plan a batch with elsewhere. `None` while they are out already.
    pub fn take_rules(&mut self) -> Option<IndexRules> {
        self.rules.take()
    }

    pub fn restore_rules(&mut self, rules: IndexRules) {
        self.rules = Some(rules);
    }

    /// Apply a planned batch: set operations only, no disk access.
    pub fn apply_plan(&mut self, plan: ChangePlan) {
        for op in plan.ops {
            match op {
                IndexOp::Remove(rel) => self.remove_tree(&rel),
                IndexOp::Add(files) => self.files.extend(files),
            }
        }
    }

    /// Update from a watcher batch in place (plan, then apply): vanished paths (and
    /// everything under them) leave, new files join, new folders are walked. A changed
    /// ignore file is not re-filtered here; see [`ChangePlan::rebuild`].
    pub fn apply_changes(&mut self, changed: &[PathBuf]) {
        let Some(mut rules) = self.rules.take() else {
            return;
        };
        let plan = rules.plan(changed);
        self.rules = Some(rules);
        self.apply_plan(plan);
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
        let skip: HashSet<&Path> = recent.iter().map(|r| r.path.as_path()).collect();
        QuickOpenResults {
            files: self.rank_files(&prepared, &skip, limit.min(MAX_FILE_RESULTS)),
            recent,
        }
    }

    /// [`rank`] over the whole index, fast enough for every keystroke: files that cannot
    /// match are dropped by a subsequence check before anything is allocated, survivors
    /// are scored with reused buffers into one string arena per thread, spread over the
    /// cores, and only the top `limit` are fully sorted.
    fn rank_files(
        &self,
        query: &PreparedQuery,
        skip: &HashSet<&Path>,
        limit: usize,
    ) -> Vec<FileMatch> {
        let prefix = self.root.join("").to_string_lossy().into_owned();
        let pieces: Vec<&[char]> = if query.values.len() > 1 {
            query
                .values
                .iter()
                .map(|p| p.normalized_lowercase.as_slice())
                .collect()
        } else {
            vec![query.piece.normalized_lowercase.as_slice()]
        };
        // A query naming a file by its full path (the identity match) need not be a
        // subsequence of the root-relative path.
        let identity = query
            .path_normalized_lowercase
            .strip_prefix(&prefix.to_lowercase())
            .map(str::to_string);
        let files: Vec<&str> = self.files.iter().map(String::as_str).collect();
        let threads = if files.len() < PARALLEL_MIN_FILES {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
        };
        let chunk = files.len().div_ceil(threads).max(1);
        let score_chunk = |rels: &[&str]| -> ScoredChunk {
            let mut scorer = fuzzy::Scorer::default();
            let mut arena = String::new();
            let mut scored = Vec::new();
            for rel in rels {
                let possible = pieces.iter().all(|p| fuzzy::could_match(p, rel))
                    || identity
                        .as_deref()
                        .is_some_and(|id| rel.to_lowercase() == id);
                if !possible {
                    continue;
                }
                let start = arena.len();
                arena.push_str(&prefix);
                arena.push_str(rel);
                let full = &arena[start..];
                if !skip.is_empty() && skip.contains(Path::new(full)) {
                    arena.truncate(start);
                    continue;
                }
                let s = scorer.score_item(file_item(full, prefix.len()), query, true);
                if s.score == 0 {
                    arena.truncate(start);
                    continue;
                }
                scored.push((start..arena.len(), s));
            }
            (arena, scored)
        };
        let chunks: Vec<ScoredChunk> = if threads == 1 {
            vec![score_chunk(&files)]
        } else {
            std::thread::scope(|scope| {
                let handles: Vec<_> = files
                    .chunks(chunk)
                    .map(|rels| scope.spawn(|| score_chunk(rels)))
                    .collect();
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            })
        };
        let mut all: Vec<(ScoredItem, &ItemScore)> = chunks
            .iter()
            .flat_map(|(arena, scored)| {
                scored
                    .iter()
                    .map(|(r, s)| (file_item(&arena[r.clone()], prefix.len()), s))
            })
            .collect();
        let cmp = |(a, sa): &(ScoredItem, &ItemScore), (b, sb): &(ScoredItem, &ItemScore)| {
            fuzzy::compare_items(*a, sa, *b, sb, query)
        };
        if all.len() > limit && limit > 0 {
            // `compare_items` orders by (path identity, score) first: whatever ranks below
            // the `limit`-th best key cannot make the cut, so the full comparator only sees
            // the ties at the boundary.
            let key = |s: &ItemScore| (s.score == fuzzy::PATH_IDENTITY_SCORE, s.score);
            let mut keys: Vec<(bool, u32)> = all.iter().map(|(_, s)| key(s)).collect();
            let (_, cut, _) = keys.select_nth_unstable_by(limit - 1, |a, b| b.cmp(a));
            let cut = *cut;
            all.retain(|(_, s)| key(s) >= cut);
        }
        if all.len() > limit && limit > 0 {
            all.select_nth_unstable_by(limit - 1, cmp);
            all.truncate(limit);
        }
        all.sort_by(cmp);
        all.into_iter()
            .take(limit)
            .map(|(item, score)| FileMatch {
                path: PathBuf::from(item.path),
                label: item.label.to_string(),
                description: item.description.to_string(),
                label_highlights: byte_ranges(item.label, &score.label_match),
                description_highlights: byte_ranges(item.description, &score.description_match),
            })
            .collect()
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

/// One thread's scored files: their full paths in one arena string, and each one's range
/// in it with its score.
type ScoredChunk = (String, Vec<(Range<usize>, ItemScore)>);

/// Below this many files one thread ranks the index.
const PARALLEL_MIN_FILES: usize = 4096;

/// An indexed file as Quick Open scores it: `full` is the root prefix (`prefix_len` bytes)
/// then the root-relative path; the label is the file name, the description its folder.
fn file_item(full: &str, prefix_len: usize) -> ScoredItem<'_> {
    let rel = &full[prefix_len..];
    let (description, label) = rel.rsplit_once('/').unwrap_or(("", rel));
    ScoredItem {
        label,
        description,
        path: full,
    }
}

impl IndexRules {
    fn rel(&self, path: &Path) -> Option<String> {
        Some(
            path.strip_prefix(&self.root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/"),
        )
    }

    /// Whether the exclude globs drop `rel` or a folder above it. Reads the disk only for a
    /// glob with a sibling clause.
    fn excluded(&self, path: &Path, rel: &str) -> bool {
        if self.exclude.is_empty() && !self.exclude.has_exceptions() {
            return false;
        }
        let dir = path.parent().map(Path::to_path_buf);
        self.exclude.is_path_excluded(rel, &|name| {
            dir.as_ref().is_some_and(|d| d.join(name).exists())
        })
    }

    fn admits(&mut self, path: &Path, rel: &str, is_dir: bool) -> bool {
        if self.excluded(path, rel) {
            return false;
        }
        match &mut self.gitignore {
            Some(gi) => !gi.is_ignored(path, is_dir),
            None => true,
        }
    }

    /// What `changed` (a watcher batch) does to the index. Excluded paths are dropped
    /// before any disk access; a new folder is walked with the exclude rules pruning it.
    pub fn plan(&mut self, changed: &[PathBuf]) -> ChangePlan {
        let mut plan = ChangePlan::default();
        for path in changed {
            let Some(rel) = self.rel(path) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let ignore_file = path
                .file_name()
                .is_some_and(|n| n == ".gitignore" || n == ".ignore");
            if ignore_file && let (Some(gi), Some(dir)) = (&mut self.gitignore, path.parent()) {
                gi.invalidate(dir);
                plan.rebuild = true;
            }
            let excluded = self.excluded(path, &rel);
            if excluded && !self.exclude.could_exception_match_beneath(&rel) {
                continue;
            }
            match stat(path) {
                Ok(m) if m.is_file() => {
                    if self.admits(path, &rel, false) {
                        plan.ops.push(IndexOp::Add(vec![rel]));
                    } else {
                        plan.ops.push(IndexOp::Remove(rel));
                    }
                }
                Ok(m) if m.is_dir() => {
                    if !excluded && !self.admits(path, &rel, true) {
                        continue;
                    }
                    let mut found = Vec::new();
                    for f in walk_files(path, &self.exclude, &self.root) {
                        if let Some(r) = self.rel(&f)
                            && self.admits(&f, &r, false)
                        {
                            found.push(r);
                        }
                    }
                    plan.ops.push(IndexOp::Add(found));
                }
                _ => plan.ops.push(IndexOp::Remove(rel)),
            }
        }
        plan
    }
}

/// The files under `dir`, not entering folders the exclude rules drop.
fn walk_files(dir: &Path, exclude: &ExcludeSet, root: &Path) -> Vec<PathBuf> {
    let exclude = exclude.clone();
    let root = root.to_path_buf();
    ignore::WalkBuilder::new(dir)
        .standard_filters(false)
        .follow_links(true)
        .filter_entry(move |e| {
            let Ok(rel) = e.path().strip_prefix(&root) else {
                return true;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.is_empty() {
                return true;
            }
            let parent = e.path().parent().map(Path::to_path_buf);
            let has_sib = |name: &str| parent.as_ref().is_some_and(|d| d.join(name).exists());
            if e.file_type().is_some_and(|t| t.is_dir()) {
                exclude.is_dir_visited(&rel, &has_sib)
            } else {
                !exclude.is_path_excluded(&rel, &has_sib)
            }
        })
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .take(MAX_INDEXED_FILES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fast index ranking returns exactly what scoring and sorting every file does.
    #[test]
    fn fast_ranking_matches_the_plain_ranking() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut next = move |m: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % m
        };
        let words = [
            "src", "Lib", "main", "index", "Widget", "a_b", "x-y", "ReadMe", "é",
        ];
        let files: Vec<String> = (0..6_000)
            .map(|i| {
                let depth = next(4);
                let mut p = String::new();
                for _ in 0..depth {
                    p.push_str(words[next(9) as usize]);
                    p.push('/');
                }
                format!("{p}{}{}.rs", words[next(9) as usize], i % 50)
            })
            .collect();
        let ix = FileIndex::from_paths(Path::new("/ws"), files);
        for q in [
            "m",
            "src",
            "wi",
            "lib/main",
            "a b",
            "RM",
            "\"index\"",
            "é",
            "/ws/src/main1.rs",
        ] {
            let prepared = fuzzy::prepare_query(q);
            let plain = rank(
                ix.files()
                    .map(|rel| ix.candidate(&ix.root.join(rel)))
                    .collect(),
                &prepared,
                true,
                false,
                MAX_FILE_RESULTS,
            );
            let fast = ix.rank_files(&prepared, &HashSet::new(), MAX_FILE_RESULTS);
            assert_eq!(fast, plain, "query {q}");
        }
    }
}
