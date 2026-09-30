//! Workspace text search and replace (the Search view). Queries follow VS Code's
//! `createRegExp` and ripgrep arguments (`rg --hidden --no-require-git --crlf`, literal
//! unless regex, case-insensitive unless "Match Case", whole word as `\b` around word
//! characters); files are walked with ripgrep's walker; "files to include/exclude" expand
//! like VS Code's query builder. Regexes use the `regex` crate: no look-around or
//! backreferences (VS Code falls back to PCRE2 for those).
use crate::ExcludeSet;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use nv_settings::ExcludeValue;
use regex::{Captures, Regex, RegexBuilder};
use std::{
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// VS Code `search.maxResults`.
pub const MAX_RESULTS: usize = 20_000;
/// Longest preview line kept (the rest of a minified line is cut).
pub const MAX_PREVIEW_BYTES: usize = 10_000;
/// Files larger than this are not searched: every walker thread would otherwise read a
/// multi-GB log into memory before looking at it.
pub const MAX_SEARCH_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// ripgrep's binary detection window: a NUL byte here means "binary, skip".
const BINARY_SNIFF: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextQuery {
    pub pattern: String,
    pub is_regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    #[error("empty search pattern")]
    Empty,
    #[error("{0}")]
    Regex(String),
    #[error("{0}")]
    Io(String),
}

/// VS Code `strings.createRegExp` for the search view.
pub fn compile(q: &TextQuery) -> Result<Regex, SearchError> {
    if q.pattern.is_empty() {
        return Err(SearchError::Empty);
    }
    let mut source = if q.is_regex {
        q.pattern.clone()
    } else {
        regex::escape(&q.pattern)
    };
    if q.whole_word {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        if word(source.chars().next()) {
            source.insert_str(0, "\\b");
        }
        if word(source.chars().last()) {
            source.push_str("\\b");
        }
    }
    RegexBuilder::new(&source)
        .case_insensitive(!q.match_case)
        .multi_line(true)
        .crlf(true)
        .build()
        .map_err(|e| SearchError::Regex(e.to_string()))
}

/// Split a "files to include/exclude" box on commas outside braces and expand each glob
/// like VS Code's `QueryBuilder.parseSearchPaths`: `./x` is the folder-relative path and
/// everything under it, anything else matches at any depth (`**/x` and `**/x/**`) with
/// trailing slashes trimmed and a leading `.` read as `*.` (`.ts` is `*.ts`).
pub fn expand_glob_list(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut cur) = (0usize, String::new());
    for c in input.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    let mut out = Vec::new();
    for p in parts {
        let p = p.trim().replace('\\', "/");
        if p.is_empty() {
            continue;
        }
        // A search path (`./x`): the folder-relative path, and everything under it unless
        // it already ends in `**` (VS Code `resolveOneSearchPathPattern`).
        if let Some(rel) = p.strip_prefix("./").or((p == ".").then_some("")) {
            let rel = rel.trim_end_matches('/');
            if rel.is_empty() {
                out.push("**".to_string());
                continue;
            }
            out.push(rel.to_string());
            if !rel.ends_with("**") {
                out.push(format!("{rel}/**"));
            }
            continue;
        }
        // `../x` is a search path outside the folder: nothing searched here matches it.
        if p == ".." || p.starts_with("../") {
            continue;
        }
        let p = p.trim_start_matches('/').trim_end_matches('/');
        if p.is_empty() {
            continue;
        }
        // ".js" means "*.js".
        let p = if p.starts_with('.') {
            format!("*{p}")
        } else {
            p.to_string()
        };
        for g in [format!("**/{p}/**"), format!("**/{p}")] {
            let g = g.replace("**/**", "**");
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct SearchOptions {
    /// Expanded "files to include" globs (empty: every file).
    pub includes: Vec<String>,
    /// Expanded "files to exclude" globs.
    pub excludes: Vec<String>,
    /// The "Use Exclude Settings and Ignore Files" toggle.
    pub use_exclude_settings_and_ignore_files: bool,
    /// `files.exclude` + `search.exclude`.
    pub settings_excludes: Vec<(String, ExcludeValue)>,
    /// `search.useIgnoreFiles`.
    pub use_ignore_files: bool,
    pub max_results: usize,
    /// Larger files are skipped ([`MAX_SEARCH_FILE_BYTES`]).
    pub max_file_size: u64,
}

impl SearchOptions {
    pub fn new(
        files_exclude: &[(String, ExcludeValue)],
        search_exclude: &[(String, ExcludeValue)],
        use_ignore_files: bool,
    ) -> Self {
        Self {
            includes: Vec::new(),
            excludes: Vec::new(),
            use_exclude_settings_and_ignore_files: true,
            settings_excludes: files_exclude
                .iter()
                .chain(search_exclude)
                .cloned()
                .collect(),
            use_ignore_files,
            max_results: MAX_RESULTS,
            max_file_size: MAX_SEARCH_FILE_BYTES,
        }
    }
}

/// One line with matches. `line` is 0-based; `ranges` are byte ranges in the line. `text`
/// is the line, or for a line longer than [`MAX_PREVIEW_BYTES`] a window of it starting
/// `preview_start` bytes in, a little before the first match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    pub line: u32,
    pub text: String,
    pub preview_start: usize,
    pub ranges: Vec<Range<usize>>,
}

impl LineMatch {
    /// Match `i` as a byte range in `text`, clipped to it; `None` when the match lies
    /// outside the preview window.
    pub fn preview_range(&self, i: usize) -> Option<Range<usize>> {
        let r = self.ranges.get(i)?;
        let start = r.start.checked_sub(self.preview_start)?;
        if start > self.text.len() || !self.text.is_char_boundary(start) {
            return None;
        }
        let mut end = r
            .end
            .saturating_sub(self.preview_start)
            .min(self.text.len());
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        Some(start..end.max(start))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileResult {
    pub path: PathBuf,
    pub matches: Vec<LineMatch>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchSummary {
    pub files: usize,
    pub matches: usize,
    /// Stopped at `max_results`.
    pub limit_hit: bool,
}

/// Bytes of a long line kept before its first match in the preview.
const PREVIEW_LEAD_BYTES: usize = MAX_PREVIEW_BYTES / 5;

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Matches of `re` in `text`, grouped by the line each match starts on (a match that spans
/// lines is clipped to its first line), at most `limit` matches. Lines end at `\n` (a
/// `\r` before it is not part of the line). One pass: each line's end is found once.
pub fn search_text(text: &str, re: &Regex, limit: usize) -> Vec<LineMatch> {
    let bytes = text.as_bytes();
    let mut out: Vec<LineMatch> = Vec::new();
    let mut count = 0;
    let mut line = 0u32;
    let mut line_start = 0usize;
    let mut line_end: Option<usize> = None;
    let mut scanned = 0usize;
    for m in re.find_iter(text) {
        if m.start() == m.end() {
            continue;
        }
        if count >= limit {
            break;
        }
        // Advance the line counter to the match start.
        for (i, b) in bytes[scanned..m.start()].iter().enumerate() {
            if *b == b'\n' {
                line += 1;
                line_start = scanned + i + 1;
                line_end = None;
            }
        }
        scanned = m.start();
        let end = *line_end.get_or_insert_with(|| {
            let lf = bytes[m.start()..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(text.len(), |i| m.start() + i);
            if lf > line_start && bytes[lf - 1] == b'\r' {
                lf - 1
            } else {
                lf
            }
        });
        let range = (m.start() - line_start)..(m.end().min(end).max(m.start()) - line_start);
        match out.last_mut() {
            Some(last) if last.line == line => last.ranges.push(range),
            _ => {
                let line_text = &text[line_start..end.max(m.start())];
                let preview_start = if line_text.len() > MAX_PREVIEW_BYTES {
                    floor_char_boundary(line_text, range.start.saturating_sub(PREVIEW_LEAD_BYTES))
                } else {
                    0
                };
                let preview_end = floor_char_boundary(
                    line_text,
                    (preview_start + MAX_PREVIEW_BYTES).min(line_text.len()),
                );
                out.push(LineMatch {
                    line,
                    text: line_text[preview_start..preview_end].to_string(),
                    preview_start,
                    ranges: vec![range],
                });
            }
        }
        count += 1;
    }
    out
}

fn globset(patterns: &[String]) -> GlobSet {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        match GlobBuilder::new(p).literal_separator(true).build() {
            Ok(g) => {
                b.add(g);
            }
            Err(err) => tracing::warn!(pattern = p, %err, "invalid search glob; skipped"),
        }
    }
    b.build().unwrap_or_else(|_| GlobSet::empty())
}

/// The file's text, or `None` for a binary file (a NUL in the first 8 KiB, read before the
/// rest), one over `max_size`, or one that cannot be read.
fn read_text(path: &Path, max_size: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size > max_size {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0).saturating_add(1));
    (&mut f)
        .take(BINARY_SNIFF as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.contains(&0) {
        return None;
    }
    // The file may have grown since `metadata`: read no more than the limit.
    f.take(max_size.saturating_sub(bytes.len() as u64))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// Search every file under `root`, calling `on_file` (from worker threads) for each file
/// with matches. Stops at `options.max_results` matches or when `cancel` is set.
pub fn search(
    root: &Path,
    query: &TextQuery,
    options: &SearchOptions,
    cancel: &AtomicBool,
    on_file: &(dyn Fn(FileResult) + Sync),
) -> Result<SearchSummary, SearchError> {
    let re = compile(query)?;
    let use_rules = options.use_exclude_settings_and_ignore_files;
    let ignore_files = use_rules && options.use_ignore_files;
    let settings_excludes = if use_rules {
        ExcludeSet::new(&options.settings_excludes)
    } else {
        ExcludeSet::default()
    };
    let includes = globset(&options.includes);
    let excludes = globset(&options.excludes);
    let has_includes = !options.includes.is_empty();
    let matches = AtomicUsize::new(0);
    let files = AtomicUsize::new(0);
    let limit_hit = AtomicBool::new(false);
    let rel = |p: &Path| -> Option<String> {
        Some(
            p.strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/"),
        )
    };
    let prune_root = root.to_path_buf();
    let prune_settings = settings_excludes.clone();
    let prune_user = excludes.clone();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .parents(false)
        .require_git(false)
        .follow_links(true)
        .git_ignore(ignore_files)
        .git_exclude(ignore_files)
        .git_global(ignore_files)
        .ignore(ignore_files)
        .filter_entry(move |e| {
            let Ok(r) = e.path().strip_prefix(&prune_root) else {
                return true;
            };
            let r = r.to_string_lossy().replace('\\', "/");
            if r.is_empty() {
                return true;
            }
            let dir = e.path().parent().map(Path::to_path_buf);
            !(prune_user.is_match(&r)
                || prune_settings.is_excluded(&r, &|name| {
                    dir.as_ref().is_some_and(|d| d.join(name).exists())
                }))
        })
        .build_parallel();
    walker.run(|| {
        Box::new(|entry| {
            use ignore::WalkState;
            if cancel.load(Ordering::Relaxed) || limit_hit.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                return WalkState::Continue;
            }
            let path = entry.path();
            let Some(r) = rel(path) else {
                return WalkState::Continue;
            };
            if has_includes && !includes.is_match(&r) {
                return WalkState::Continue;
            }
            let Some(text) = read_text(path, options.max_file_size) else {
                return WalkState::Continue;
            };
            let left = options
                .max_results
                .saturating_sub(matches.load(Ordering::Relaxed));
            if left == 0 {
                // The limit is hit only by a match past it, not by any further file.
                if search_text(&text, &re, 1).is_empty() {
                    return WalkState::Continue;
                }
                limit_hit.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            let found = search_text(&text, &re, left);
            if found.is_empty() {
                return WalkState::Continue;
            }
            let n: usize = found.iter().map(|m| m.ranges.len()).sum();
            let before = matches.fetch_add(n, Ordering::Relaxed);
            if before >= options.max_results {
                matches.fetch_sub(n, Ordering::Relaxed);
                limit_hit.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            let keep = options.max_results - before;
            let found = if n > keep {
                matches.fetch_sub(n - keep, Ordering::Relaxed);
                limit_hit.store(true, Ordering::Relaxed);
                truncate_matches(found, keep)
            } else {
                found
            };
            if cancel.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            files.fetch_add(1, Ordering::Relaxed);
            on_file(FileResult {
                path: path.to_path_buf(),
                matches: found,
            });
            if limit_hit.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            WalkState::Continue
        })
    });
    Ok(SearchSummary {
        files: files.load(Ordering::Relaxed),
        matches: matches.load(Ordering::Relaxed),
        limit_hit: limit_hit.load(Ordering::Relaxed),
    })
}

fn truncate_matches(found: Vec<LineMatch>, mut keep: usize) -> Vec<LineMatch> {
    let mut out = Vec::new();
    for mut m in found {
        if keep == 0 {
            break;
        }
        m.ranges.truncate(keep);
        keep -= m.ranges.len();
        out.push(m);
    }
    out
}

/// VS Code's replace pattern in regex mode: `$0`/`$&` the match, `$1`–`$99` groups (kept
/// literally when the group does not exist), `\n`, `\t`, `\\`.
pub fn expand_replacement(replacement: &str, caps: &Captures) -> String {
    let mut out = String::new();
    let b: Vec<char> = replacement.chars().collect();
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1)) {
            ('\\', Some('n')) => {
                out.push('\n');
                i += 2;
            }
            ('\\', Some('t')) => {
                out.push('\t');
                i += 2;
            }
            ('\\', Some('\\')) => {
                out.push('\\');
                i += 2;
            }
            ('$', Some('&')) => {
                out.push_str(caps.get(0).map_or("", |m| m.as_str()));
                i += 2;
            }
            ('$', Some(d)) if d.is_ascii_digit() => {
                let two = b
                    .get(i + 2)
                    .filter(|c| c.is_ascii_digit())
                    .map(|c| format!("{d}{c}"));
                let (num, used) = match two {
                    Some(t) if t.parse::<usize>().is_ok_and(|n| n < caps.len()) => (t, 3),
                    _ => (d.to_string(), 2),
                };
                let n: usize = num.parse().unwrap_or(usize::MAX);
                match caps.get(n) {
                    Some(m) => out.push_str(m.as_str()),
                    None if n < caps.len() => {}
                    None => out.extend(&b[i..i + used]),
                }
                i += used;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// VS Code `lcut`: the end of `text` (leading whitespace trimmed) at most about `n` chars
/// long, cut at a word boundary and marked with `prefix`. The Search view shows this much
/// of a line before its match.
pub fn lcut(text: &str, n: usize, prefix: &str) -> String {
    let trimmed = text.trim_start();
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let len = chars.len();
    if len < n {
        return trimmed.to_string();
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    // `\b` positions: between a word and a non-word char (and at the ends next to words).
    let mut cut = 0;
    for i in 1..len {
        if is_word(chars[i - 1].1) != is_word(chars[i].1) {
            if len - i < n {
                break;
            }
            cut = i;
        }
    }
    if cut == 0 {
        return trimmed.to_string();
    }
    format!("{prefix}{}", trimmed[chars[cut].0..].trim_start())
}

/// Replace every match in `text`. Returns the new text and the number of replacements.
/// Empty matches are skipped, as in [`search_text`] and [`replacement_edits`], so the disk
/// gets exactly the replacements the Search view previews.
pub fn replace_in_text(
    text: &str,
    re: &Regex,
    replacement: &str,
    is_regex: bool,
) -> (String, usize) {
    let edits = replacement_edits(text, re, replacement, is_regex);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, with) in &edits {
        out.push_str(&text[at..r.start]);
        out.push_str(with);
        at = r.end;
    }
    out.push_str(&text[at..]);
    (out, edits.len())
}

/// The replacements for `text` as byte-range edits (for a file open in an editor, whose
/// buffer is edited instead of the disk).
pub fn replacement_edits(
    text: &str,
    re: &Regex,
    replacement: &str,
    is_regex: bool,
) -> Vec<(Range<usize>, String)> {
    re.captures_iter(text)
        .filter_map(|caps| {
            let m = caps.get(0)?;
            (!m.is_empty()).then(|| {
                let with = if is_regex {
                    expand_replacement(replacement, &caps)
                } else {
                    replacement.to_string()
                };
                (m.range(), with)
            })
        })
        .collect()
}

/// Replace every match in the file at `path` on disk, keeping its encoding and line
/// endings. Returns the number of replacements (0 leaves the file untouched).
pub fn replace_in_file(
    path: &Path,
    re: &Regex,
    replacement: &str,
    is_regex: bool,
) -> Result<usize, SearchError> {
    let loaded = nv_fs::load(path).map_err(|e| SearchError::Io(e.to_string()))?;
    let (text, count) = replace_in_text(&loaded.rope.to_string(), re, replacement, is_regex);
    if count > 0 {
        nv_fs::save(path, &nv_text::Rope::from_str(&text), &loaded.meta)
            .map_err(|e| SearchError::Io(e.to_string()))?;
    }
    Ok(count)
}
