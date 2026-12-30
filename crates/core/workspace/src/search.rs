//! Workspace text search and replace (the Search view). Queries follow VS Code's
//! `createRegExp` and ripgrep arguments (`rg --hidden --no-require-git --crlf`, literal
//! unless regex, case-insensitive unless "Match Case", whole word as `\b` around word
//! characters, `--multiline` only for a multi-line pattern); files are walked with
//! ripgrep's walker; "files to include/exclude" expand like VS Code's query builder.
//! Regexes use `regex`, falling back to `fancy-regex` for look-around and backreferences
//! as VS Code falls back to PCRE2 (see `nv_regex`).
use crate::ExcludeSet;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use nv_regex::{Budget, Segment};
pub use nv_regex::{SearchRegex, long_lines_message};
use nv_settings::ExcludeValue;
use std::{
    collections::HashSet,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

/// VS Code `search.maxResults`.
pub const MAX_RESULTS: usize = 20_000;
/// VS Code's search preview `charsPerLine` (bytes here): the part of a line shown from each
/// match on; a fifth of it is kept before the match.
pub const PREVIEW_CHARS_PER_LINE: usize = 1000;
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
    /// The backtracking engine used up a file's [`Budget`]: its matches would be
    /// incomplete, so none are reported and nothing is replaced.
    #[error("{}", nv_regex::TOO_EXPENSIVE)]
    TooExpensive,
}

/// Time the backtracking engine may spend on one file (every line of it) before the file's
/// search gives up with [`SearchError::TooExpensive`].
const FILE_BUDGET: Duration = Duration::from_secs(1);

/// A compiled Search view query. Unless the pattern can match a line break (VS Code
/// `isMultilineRegexSource`, or a literal with a line break) it runs line by line, as
/// ripgrep does without `--multiline`, so `\s+$` stops at each line's end instead of
/// eating the blank lines after it. A multi-line pattern runs over the whole text with
/// `\r\n` read as `\n` (VS Code rewrites `\n` to `\r?\n` for ripgrep).
#[derive(Clone, Debug)]
pub struct TextPattern {
    re: SearchRegex,
    multiline: bool,
    /// A literal without line breaks never touches one, so the text is searched whole
    /// (the same matches as line by line, faster).
    single_line_literal: bool,
    /// Lines are searched only from where a search of the whole text finds a match (see
    /// [`whole_text_finds_every_line_match`]).
    skip_lines: bool,
}

/// Whether a match of `source` inside a line is also a match at the same place in the
/// whole text, so that lines before the whole text's next match hold none. True for a
/// `regex` pattern (no look-around) without absolute anchors: `^`, `$` and `\b` see the
/// same thing at a line's edge as at a line break (`\r` and `\n` are line ends and
/// non-word characters). `\A`, `\z` and a `(?-m)` flag make `^`/`$` absolute.
fn whole_text_finds_every_line_match(re: &SearchRegex, source: &str) -> bool {
    if re.is_fancy() || source.contains("\\A") || source.contains("\\z") {
        return false;
    }
    // A flag group that turns something off, like `(?-m)` or `(?i-m:`.
    let b = source.as_bytes();
    !(0..b.len()).any(|i| {
        b[i..].starts_with(b"(?")
            && b[i + 2..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic() || **c == b'-')
                .any(|c| *c == b'-')
    })
}

/// The content of the line starting at `start` and where the next one starts (past a
/// `\r\n`, `\n` or lone `\r`, as [`nv_regex::line_ranges`]).
fn line_at(text: &str, start: usize) -> (Range<usize>, usize) {
    let bytes = text.as_bytes();
    match bytes[start..]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
    {
        Some(i) => {
            let brk = start + i;
            let crlf = bytes[brk] == b'\r' && bytes.get(brk + 1) == Some(&b'\n');
            (start..brk, brk + if crlf { 2 } else { 1 })
        }
        None => (start..text.len(), text.len() + 1),
    }
}

/// One match with its capture groups (group 0 is the match; `None` for a group that did
/// not take part).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMatch {
    pub range: Range<usize>,
    pub groups: Vec<Option<String>>,
}

impl TextPattern {
    pub fn regex(&self) -> &SearchRegex {
        &self.re
    }

    /// Whether the pattern runs over the whole text instead of line by line.
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// Call `f` with each non-empty match in `text` (byte ranges into `text`, with its
    /// groups when `with_groups`), left to right, until it returns `false` or `cancel` is
    /// set (checked between lines). The whole text shares one budget;
    /// [`SearchError::TooExpensive`] when it runs out. Returns the lines too long for the
    /// backtracking engine, which were skipped ([`nv_regex::MAX_BACKTRACKING_LINE`]).
    fn visit(
        &self,
        text: &str,
        with_groups: bool,
        cancel: &AtomicBool,
        f: &mut dyn FnMut(Range<usize>, Vec<Option<String>>) -> bool,
    ) -> Result<usize, SearchError> {
        let mut budget = Budget::new(FILE_BUDGET);
        self.visit_within(text, with_groups, cancel, f, &mut budget);
        if budget.is_exhausted() {
            return Err(SearchError::TooExpensive);
        }
        Ok(budget.long_lines_skipped())
    }

    fn visit_within(
        &self,
        text: &str,
        with_groups: bool,
        cancel: &AtomicBool,
        f: &mut dyn FnMut(Range<usize>, Vec<Option<String>>) -> bool,
        budget: &mut Budget,
    ) {
        let cancelled = || cancel.load(Ordering::Relaxed);
        let mut run = |seg: Segment, budget: &mut Budget| {
            let hay = seg.text();
            let map = |r: Range<usize>| seg.original(r.start)..seg.original(r.end);
            let more = if with_groups {
                self.re
                    .captures_iter(hay, budget)
                    .filter(|caps| !caps.range().is_empty())
                    .all(|caps| f(map(caps.range()), caps.strings()))
            } else {
                self.re
                    .find_iter(hay, budget)
                    .filter(|r| !r.is_empty())
                    .all(|r| f(map(r), Vec::new()))
            };
            more && !budget.is_exhausted()
        };
        let whole = 0..text.len();
        if self.multiline {
            run(Segment::lf_normalized(text, whole), budget);
        } else if self.single_line_literal {
            run(Segment::borrowed(text, whole), budget);
        } else if self.skip_lines {
            let mut pos = 0;
            while pos < text.len() && !cancelled() {
                let Some(m) = self.re.find_at(text, pos, budget) else {
                    return;
                };
                // The line holding the match's start (a match starting at a line break
                // belongs to the line that break ends).
                let start = text[pos..m.start]
                    .rfind(['\n', '\r'])
                    .map_or(pos, |i| pos + i + 1);
                let start = if m.start > start
                    && m.start < text.len()
                    && text.as_bytes()[m.start] == b'\n'
                    && text.as_bytes()[m.start - 1] == b'\r'
                {
                    // Between the `\r` and `\n` of a CRLF: the line before it.
                    text[pos..m.start - 1]
                        .rfind(['\n', '\r'])
                        .map_or(pos, |i| pos + i + 1)
                } else {
                    start
                };
                let (line, next) = line_at(text, start);
                if !run(Segment::borrowed(text, line), budget) {
                    return;
                }
                pos = next;
            }
        } else {
            for line in nv_regex::line_ranges(text, whole) {
                if cancelled() || !run(Segment::borrowed(text, line), budget) {
                    return;
                }
            }
        }
    }

    /// Every match in `text`, left to right.
    pub fn find_iter(&self, text: &str) -> Result<Vec<Range<usize>>, SearchError> {
        let mut out = Vec::new();
        self.visit(text, false, &AtomicBool::new(false), &mut |r, _| {
            out.push(r);
            true
        })?;
        Ok(out)
    }

    /// Every match in `text` with its groups, left to right.
    pub fn captures(&self, text: &str) -> Result<Vec<TextMatch>, SearchError> {
        let mut out = Vec::new();
        self.visit(text, true, &AtomicBool::new(false), &mut |range, groups| {
            out.push(TextMatch { range, groups });
            true
        })?;
        Ok(out)
    }
}

/// VS Code `strings.createRegExp` for the search view.
pub fn compile(q: &TextQuery) -> Result<TextPattern, SearchError> {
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
    let multiline = if q.is_regex {
        nv_regex::is_multiline_regex_source(&q.pattern)
    } else {
        q.pattern.contains('\n')
    };
    let re = SearchRegex::new(&source, !q.match_case).map_err(SearchError::Regex)?;
    Ok(TextPattern {
        skip_lines: whole_text_finds_every_line_match(&re, &source),
        re,
        multiline,
        single_line_literal: !q.is_regex && !q.pattern.contains(['\n', '\r']),
    })
}

/// Split a "files to include/exclude" box on commas outside braces and expand each glob
/// like VS Code's `QueryBuilder.parseSearchPaths`: `./x` is the folder-relative path and
/// everything under it, anything else matches at any depth (`**/x` and `**/x/**`) with
/// trailing slashes trimmed and a leading `.` read as `*.` (`.ts` is `*.ts`); `../x`, outside
/// the folder, is kept as is and matches nothing.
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
        // `../x` is a search path outside the folder: nothing searched here matches it. It
        // stays in the list (no folder-relative path starts with `..`), so an include of
        // only such paths searches nothing instead of everything.
        if p == ".." || p.starts_with("../") {
            out.push(p);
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
    /// Files the caller searches itself (open editors, from their buffers): the walk
    /// leaves them out, so nothing about them is counted twice.
    pub open_files: HashSet<PathBuf>,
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
            settings_excludes: crate::merge_excludes(&[files_exclude, search_exclude]),
            use_ignore_files,
            max_results: MAX_RESULTS,
            max_file_size: MAX_SEARCH_FILE_BYTES,
            open_files: HashSet::new(),
        }
    }
}

/// One line with matches. `line` is 0-based; `ranges` are byte ranges in the line.
/// `text` is the line's preview, built like VS Code's `TextSearchMatch`: from each match,
/// [`PREVIEW_CHARS_PER_LINE`] of the line starting a fifth of that before it, with
/// windows far apart joined by `⟪ N characters skipped ⟫`. A line of normal length is its
/// own preview. `preview_ranges` are the matches in `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    pub line: u32,
    pub text: String,
    pub ranges: Vec<Range<usize>>,
    pub preview_ranges: Vec<Range<usize>>,
    /// For a multi-line pattern, each match's text past the part in `ranges` (its later
    /// lines; empty for a match that ends on its line), so Replace All can check them too.
    /// Empty for a pattern that stays on one line.
    pub tails: Vec<String>,
}

impl LineMatch {
    /// Match `i` as a byte range in `text` (clipped to it: a match longer than the
    /// window is cut).
    pub fn preview_range(&self, i: usize) -> Option<Range<usize>> {
        let r = self.preview_ranges.get(i)?;
        let start = r.start.min(self.text.len());
        let mut end = r.end.clamp(start, self.text.len());
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        Some(start..end.max(start))
    }
}

/// VS Code `TextSearchMatch`'s skip marker, and the gap below which windows are joined.
const SKIP_OPEN: &str = "\u{27ea} ";
const SKIP_CLOSE: &str = " characters skipped \u{27eb}";
const SKIP_MIN_GAP: usize = (2 + 21 + 5) * 2;

/// Where a line's preview has got to: `end` in the line, and `shift` from line offsets
/// (past the last skip) to preview offsets.
#[derive(Default)]
struct Preview {
    end: usize,
    shift: usize,
}

impl Preview {
    /// Extend `m.text` with the window of match `range` of `line` and record where the
    /// match sits in it.
    fn add(&mut self, m: &mut LineMatch, line: &str, range: &Range<usize>) {
        let lead = PREVIEW_CHARS_PER_LINE / 5;
        let from = floor_char_boundary(line, range.start.saturating_sub(lead));
        let to = floor_char_boundary(line, (range.start + PREVIEW_CHARS_PER_LINE).min(line.len()));
        if from > self.end + lead + SKIP_MIN_GAP {
            let skipped = line[self.end..from].chars().count();
            let marker = format!("{SKIP_OPEN}{skipped}{SKIP_CLOSE}");
            // The marker is shorter than the gap it stands for.
            self.shift += from - self.end - marker.len();
            m.text.push_str(&marker);
            m.text.push_str(&line[from..to]);
        } else if to > self.end {
            m.text.push_str(&line[self.end..to]);
        }
        self.end = self.end.max(to);
        m.preview_ranges
            .push(range.start - self.shift..range.end.saturating_sub(self.shift));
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
    /// Files whose search used up its regex budget ([`SearchError::TooExpensive`]); their
    /// matches are left out.
    pub too_expensive: usize,
    /// Lines too long for the backtracking engine, not searched
    /// ([`nv_regex::MAX_BACKTRACKING_LINE`]).
    pub long_lines_skipped: usize,
}

/// A text's matches, and the lines the backtracking engine skipped for their length.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextSearch {
    pub matches: Vec<LineMatch>,
    pub long_lines_skipped: usize,
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Called with a match's line, the line's text, the match in it, the match in the whole
/// text and its groups; returns whether to go on.
type LineMatchVisitor<'a> =
    dyn FnMut(u32, &str, Range<usize>, Range<usize>, Vec<Option<String>>) -> bool + 'a;

/// Call `f` with each non-empty match of `re` in `text`: the 0-based line it starts on,
/// that line's text, the match clipped to the line (a range in it), the match in `text`
/// and its groups (when `with_groups`), until `f` returns `false`. Lines end at `\n` (a
/// `\r` before it is not part of the line). One pass: each line's end is found once.
fn visit_line_matches(
    text: &str,
    re: &TextPattern,
    with_groups: bool,
    cancel: &AtomicBool,
    f: &mut LineMatchVisitor,
) -> Result<usize, SearchError> {
    let bytes = text.as_bytes();
    let mut line = 0u32;
    let mut line_start = 0usize;
    let mut line_end: Option<usize> = None;
    let mut scanned = 0usize;
    re.visit(text, with_groups, cancel, &mut |m, groups| {
        if m.is_empty() {
            return true;
        }
        // Advance the line counter to the match start.
        let skipped = &bytes[scanned..m.start];
        if let Some(last) = skipped.iter().rposition(|&b| b == b'\n') {
            line += skipped.iter().filter(|&&b| b == b'\n').count() as u32;
            line_start = scanned + last + 1;
            line_end = None;
        }
        scanned = m.start;
        let end = *line_end.get_or_insert_with(|| {
            let lf = bytes[m.start..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(text.len(), |i| m.start + i);
            if lf > line_start && bytes[lf - 1] == b'\r' {
                lf - 1
            } else {
                lf
            }
        });
        let range = (m.start - line_start)..(m.end.min(end).max(m.start) - line_start);
        let line_text = &text[line_start..end.max(m.start)];
        f(line, line_text, range, m, groups)
    })
}

/// Matches of `re` in `text`, grouped by the line each match starts on (a match that spans
/// lines is clipped to its first line), at most `limit` matches.
pub fn search_text(
    text: &str,
    re: &TextPattern,
    limit: usize,
) -> Result<Vec<LineMatch>, SearchError> {
    search_text_until(text, re, limit, &AtomicBool::new(false)).map(|s| s.matches)
}

/// [`search_text`], stopping when `cancel` is set (checked between lines; a cancelled
/// search's matches are partial), with the count of lines skipped for their length.
pub fn search_text_until(
    text: &str,
    re: &TextPattern,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<TextSearch, SearchError> {
    let mut out: Vec<LineMatch> = Vec::new();
    let mut count = 0;
    let mut preview = Preview::default();
    let skipped = visit_line_matches(
        text,
        re,
        false,
        cancel,
        &mut |line, line_text, range, m, _| {
            if count >= limit {
                return false;
            }
            if out.last().is_none_or(|last| last.line != line) {
                out.push(LineMatch {
                    line,
                    text: String::new(),
                    ranges: Vec::new(),
                    preview_ranges: Vec::new(),
                    tails: Vec::new(),
                });
                preview = Preview::default();
            }
            if let Some(last) = out.last_mut() {
                preview.add(last, line_text, &range);
                if re.is_multiline() {
                    last.tails
                        .push(text[m.start + range.len()..m.end].to_string());
                }
                last.ranges.push(range);
            }
            count += 1;
            true
        },
    )?;
    Ok(TextSearch {
        matches: out,
        long_lines_skipped: skipped,
    })
}

/// The matches of `re` in `text` (with their groups) that are among `confirmed`, the
/// lines of a [`search_text`] result the user saw: at the same line and range, reading
/// as shown on that line and the same on the lines after it that a match spans. Replace All edits exactly these, as VS Code replaces the matches of its
/// result model, so a match that is new, has moved or reads differently since the search
/// is left alone.
pub fn confirmed_captures(
    text: &str,
    re: &TextPattern,
    confirmed: &[LineMatch],
) -> Result<Vec<TextMatch>, SearchError> {
    let mut out = Vec::new();
    let mut next = 0;
    let never = AtomicBool::new(false);
    visit_line_matches(
        text,
        re,
        true,
        &never,
        &mut |line, line_text, range, m, groups| {
            while confirmed.get(next).is_some_and(|c| c.line < line) {
                next += 1;
            }
            let Some(shown) = confirmed.get(next).filter(|c| c.line == line) else {
                return next < confirmed.len();
            };
            let tail = &text[m.start + range.len()..m.end];
            let reads_as_shown = shown.ranges.iter().enumerate().any(|(i, r)| {
                *r == range
                    && shown
                        .preview_range(i)
                        .is_some_and(|p| line_text[range.clone()].starts_with(&shown.text[p]))
                    && shown.tails.get(i).map_or("", String::as_str) == tail
            });
            if reads_as_shown {
                out.push(TextMatch { range: m, groups });
            }
            true
        },
    )?;
    Ok(out)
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

/// The include and exclude rules of a search, for a path the walk does not visit: an open
/// editor's file, searched from its buffer. Like VS Code's `pathIncludedInQuery`, the file
/// must match "files to include" when there are any, and neither it nor a folder above it
/// may match "files to exclude" or, with "Use Exclude Settings and Ignore Files",
/// `files.exclude` / `search.exclude` (ignore files do not apply to open editors).
pub struct PathFilter {
    includes: GlobSet,
    has_includes: bool,
    excludes: GlobSet,
    settings_excludes: ExcludeSet,
}

impl PathFilter {
    pub fn new(options: &SearchOptions) -> Self {
        Self {
            includes: globset(&options.includes),
            has_includes: !options.includes.is_empty(),
            excludes: globset(&options.excludes),
            settings_excludes: if options.use_exclude_settings_and_ignore_files {
                ExcludeSet::new(&options.settings_excludes)
            } else {
                ExcludeSet::default()
            },
        }
    }

    /// Whether `path` is searched: relative to `root` when it is under it, else the whole
    /// path.
    pub fn includes(&self, root: Option<&Path>, path: &Path) -> bool {
        let rel = root
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() || (self.has_includes && !self.includes.is_match(rel)) {
            return false;
        }
        let dir = |prefix: &str| -> PathBuf {
            let parent = Path::new(prefix).parent().unwrap_or(Path::new(""));
            match root {
                Some(root) if path.starts_with(root) => root.join(parent),
                _ => Path::new("/").join(parent),
            }
        };
        if self
            .settings_excludes
            .is_path_excluded(rel, &|name| dir(rel).join(name).exists())
        {
            return false;
        }
        // Every folder on the way, then the file, as the walk prunes them.
        let ends = rel
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(rel.len()));
        !ends.into_iter().any(|end| {
            let prefix = &rel[..end];
            self.excludes.is_match(prefix)
        })
    }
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
    let too_expensive = AtomicUsize::new(0);
    let long_lines = AtomicUsize::new(0);
    let rel = |p: &Path| -> Option<String> {
        Some(
            p.strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/"),
        )
    };
    // Again without ignore files for what an exception names in an ignored folder; `seen` is
    // the excepted files the first walk reached.
    let again = ignore_files && settings_excludes.has_exceptions();
    let seen = Mutex::new(HashSet::new());
    for excepted_only in [false, true] {
        if excepted_only
            && (!again || cancel.load(Ordering::Relaxed) || limit_hit.load(Ordering::Relaxed))
        {
            break;
        }
        let ignore_files = ignore_files && !excepted_only;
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
                let user = e
                    .path()
                    .strip_prefix(&prune_root)
                    .is_ok_and(|r| prune_user.is_match(r));
                !user && prune_settings.walks(&prune_root, e, excepted_only)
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
                if (has_includes && !includes.is_match(&r)) || options.open_files.contains(path) {
                    return WalkState::Continue;
                }
                if again && settings_excludes.is_excepted(&r) {
                    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
                    if !seen.insert(r) {
                        return WalkState::Continue;
                    }
                }
                let Some(text) = read_text(path, options.max_file_size) else {
                    return WalkState::Continue;
                };
                let left = options
                    .max_results
                    .saturating_sub(matches.load(Ordering::Relaxed));
                // One past what is left, so a file holding more than that hits the limit.
                let found = match search_text_until(&text, &re, left.saturating_add(1), cancel) {
                    Ok(found) => {
                        long_lines.fetch_add(found.long_lines_skipped, Ordering::Relaxed);
                        found.matches
                    }
                    Err(_) => {
                        too_expensive.fetch_add(1, Ordering::Relaxed);
                        return WalkState::Continue;
                    }
                };
                if cancel.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                if found.is_empty() {
                    return WalkState::Continue;
                }
                if left == 0 {
                    // The limit is hit only by a match past it, not by any further file.
                    limit_hit.store(true, Ordering::Relaxed);
                    return WalkState::Quit;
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
    }
    Ok(SearchSummary {
        files: files.load(Ordering::Relaxed),
        matches: matches.load(Ordering::Relaxed),
        limit_hit: limit_hit.load(Ordering::Relaxed),
        too_expensive: too_expensive.load(Ordering::Relaxed),
        long_lines_skipped: long_lines.load(Ordering::Relaxed),
    })
}

fn truncate_matches(found: Vec<LineMatch>, mut keep: usize) -> Vec<LineMatch> {
    let mut out = Vec::new();
    for mut m in found {
        if keep == 0 {
            break;
        }
        m.ranges.truncate(keep);
        m.preview_ranges.truncate(keep);
        keep -= m.ranges.len();
        out.push(m);
    }
    out
}

/// VS Code's replace pattern in regex mode: `$0`/`$&` the match, `$1`–`$99` groups (kept
/// literally when the group does not exist), `\n`, `\t`, `\\`. `groups[0]` is the match.
pub fn expand_replacement(replacement: &str, groups: &[Option<String>]) -> String {
    let group = |i: usize| groups.get(i).and_then(|g| g.as_deref());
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
                out.push_str(group(0).unwrap_or(""));
                i += 2;
            }
            ('$', Some(d)) if d.is_ascii_digit() => {
                let two = b
                    .get(i + 2)
                    .filter(|c| c.is_ascii_digit())
                    .map(|c| format!("{d}{c}"));
                let (num, used) = match two {
                    Some(t) if t.parse::<usize>().is_ok_and(|n| n < groups.len()) => (t, 3),
                    _ => (d.to_string(), 2),
                };
                let n: usize = num.parse().unwrap_or(usize::MAX);
                match group(n) {
                    Some(m) => out.push_str(m),
                    None if n < groups.len() => {}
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
/// gets exactly the replacements the Search view previews. A search that gives up
/// ([`SearchError::TooExpensive`]) replaces nothing.
pub fn replace_in_text(
    text: &str,
    re: &TextPattern,
    replacement: &str,
    is_regex: bool,
) -> Result<(String, usize), SearchError> {
    let edits = replacement_edits(text, re, replacement, is_regex)?;
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, with) in &edits {
        out.push_str(&text[at..r.start]);
        out.push_str(with);
        at = r.end;
    }
    out.push_str(&text[at..]);
    Ok((out, edits.len()))
}

/// The replacements for `text` as byte-range edits (for a file open in an editor, whose
/// buffer is edited instead of the disk).
pub fn replacement_edits(
    text: &str,
    re: &TextPattern,
    replacement: &str,
    is_regex: bool,
) -> Result<Vec<(Range<usize>, String)>, SearchError> {
    Ok(re
        .captures(text)?
        .into_iter()
        .filter(|m| !m.range.is_empty())
        .map(|m| {
            let with = if is_regex {
                expand_replacement(replacement, &m.groups)
            } else {
                replacement.to_string()
            };
            (m.range, with)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Skipping to the whole text's next match finds exactly what searching every line
    /// finds.
    #[test]
    fn skipping_lines_finds_the_same_matches_as_every_line() {
        let texts = [
            "a  \n\n\t\nb \r\n\r\nc",
            "\r\n\r\nfoo\rbar \n baz\r\n\n",
            "x\ny\n\nfoo bar\nfoo\r\n  \r\nbar",
            "",
            "\n",
            "  ",
        ];
        let patterns = [
            r"\s+$", r"^\s*", r"\s+", r"^$", r"$", r"\bfoo\b", r"o\s*$", r"^.", r".$", r"\s*$",
            r"[^a]+", r"\B", r"(?i)B",
        ];
        for p in patterns {
            let q = TextQuery {
                pattern: p.into(),
                is_regex: true,
                match_case: true,
                whole_word: false,
            };
            let fast = compile(&q).unwrap();
            assert!(fast.skip_lines, "{p}");
            let slow = TextPattern {
                skip_lines: false,
                ..fast.clone()
            };
            for t in texts {
                assert_eq!(
                    fast.captures(t).unwrap(),
                    slow.captures(t).unwrap(),
                    "{p:?} on {t:?}"
                );
            }
        }
        for p in [r"\Afoo", r"foo\z", r"(?-m)^foo", r"(?i-m:^foo)", r"(?<=a)b"] {
            let q = TextQuery {
                pattern: p.into(),
                is_regex: true,
                match_case: true,
                whole_word: false,
            };
            assert!(!compile(&q).unwrap().skip_lines, "{p}");
        }
    }
}
