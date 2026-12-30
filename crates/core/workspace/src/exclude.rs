//! `files.exclude` / `search.exclude` with VS Code's glob semantics (`vs/base/common/glob`):
//! patterns match '/'-separated paths relative to the workspace root, `*` and `?` stay
//! inside one segment, `**` spans any number, `{a,b}` and `[...]` work, and a pattern can
//! carry a sibling clause (`{"when": "$(basename).ts"}`). VS Code 1.151.1 `!` exception
//! rules come from `dq` (workbench JS byte 3839928) and `Pat` (byte 3841037).
use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use nv_settings::ExcludeValue;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const VCS_DIRS: [&str; 4] = [".git", ".svn", ".hg", ".jj"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcludeDecision {
    pub is_excluded: bool,
    pub is_visited: bool,
}

#[derive(Clone, Debug)]
enum SegMatcher {
    Any,
    Glob(GlobMatcher),
    Never,
}

#[derive(Clone, Debug, Default)]
pub struct ExcludeSet {
    set: GlobSet,
    /// Per glob in `set`: its sibling clause.
    when: Vec<Option<String>>,
    skipped: usize,
    exception_patterns: Vec<String>,
    exception_globs: GlobSet,
    fallback_prefix: Vec<GlobMatcher>,
    exception_segments: Vec<Vec<SegMatcher>>,
    protected_vcs: HashSet<String>,
    ignore_case: bool,
}

/// Merge pattern lists by key in order (later lists override the value of an existing
/// key, keeping its position): VS Code's `VX` (`cv` merge, JS byte 4436130).
pub fn merge_excludes(lists: &[&[(String, ExcludeValue)]]) -> Vec<(String, ExcludeValue)> {
    let mut out: Vec<(String, ExcludeValue)> = Vec::new();
    let mut positions: HashMap<&str, usize> = HashMap::new();
    for list in lists {
        for (key, value) in *list {
            if let Some(&i) = positions.get(key.as_str()) {
                out[i].1 = value.clone();
            } else {
                positions.insert(key.as_str(), out.len());
                out.push((key.clone(), value.clone()));
            }
        }
    }
    out
}

pub(crate) fn is_exception_key(pattern: &str) -> bool {
    pattern.trim_start().starts_with('!')
}

/// VS Code `wEe` (`trimStart` then `!`, JS byte 3839144); `P7o` pattern cleanup and
/// `!cd` relative-only rule (byte 3839292).
fn extract_exception_patterns(patterns: &[(String, ExcludeValue)]) -> Vec<String> {
    let mut out = Vec::new();
    for (key, value) in patterns {
        if *value != ExcludeValue::Enabled(true) || !is_exception_key(key) {
            continue;
        }
        let after = key
            .trim_start()
            .strip_prefix('!')
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        if after.is_empty() || after.starts_with('/') || out.iter().any(|s| s == after) {
            continue;
        }
        out.push(after.to_string());
    }
    out
}

/// The one glob builder: VS Code's syntax, `*` and `?` inside a segment. The language
/// servers' watchers and document selectors compile with it too.
pub fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    glob_case(pattern, false)
}

fn glob_case(pattern: &str, ignore_case: bool) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .backslash_escape(true)
        .case_insensitive(ignore_case)
        .build()
}

/// `vP` (JS byte 3832730): split on `sep` outside `{...}` and `[...]`; empty interior
/// parts are kept, an empty tail is dropped.
fn split_glob(s: &str, sep: char) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (mut brace, mut bracket) = (false, false);
    let mut cur = String::new();
    for ch in s.chars() {
        if ch == sep && !brace && !bracket {
            out.push(std::mem::take(&mut cur));
            continue;
        }
        match ch {
            '{' => brace = true,
            '}' => brace = false,
            '[' => bracket = true,
            ']' => bracket = false,
            _ => {}
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `Fvr` (inside `dq`, byte 3839600): expand `{a,b}` alternatives recursively from the
/// first `{...}` group.
fn brace_expand(s: &str) -> Vec<String> {
    let Some(open) = s.find('{') else {
        return vec![s.to_string()];
    };
    let Some(close_rel) = s[open + 1..].find('}') else {
        return vec![s.to_string()];
    };
    let close = open + 1 + close_rel;
    let prefix = &s[..open];
    let alts = split_glob(&s[open + 1..close], ',');
    let suffixes = brace_expand(&s[close + 1..]);
    let alts = if alts.is_empty() {
        vec![String::new()]
    } else {
        alts
    };
    let mut out = Vec::new();
    for alt in &alts {
        for suffix in &suffixes {
            out.push(format!("{prefix}{alt}{suffix}"));
        }
    }
    out
}

/// `Uaa` (byte 3841489): a `{...}` group in the segment lists `**` as an alternative.
fn segment_has_double_star_alternative(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let Some(end_rel) = segment[start..].find('}') else {
            break;
        };
        let end = start + end_rel;
        if split_glob(&segment[start..end], ',')
            .iter()
            .any(|alt| alt == "**")
        {
            return true;
        }
        i = end + 1;
    }
    false
}

/// `Waa` (byte 3841273): per-segment matchers of an exception pattern for `Baa`.
fn segment_matchers(pattern: &str, ignore_case: bool) -> Vec<SegMatcher> {
    split_glob(pattern, '/')
        .into_iter()
        .map(|seg| {
            if seg == "**" || seg.contains('/') || segment_has_double_star_alternative(&seg) {
                return SegMatcher::Any;
            }
            match glob_case(&seg, ignore_case) {
                Ok(g) => SegMatcher::Glob(g.compile_matcher()),
                Err(_) => SegMatcher::Never,
            }
        })
        .collect()
}

/// `Baa` (byte 3841629): memoized segment-sequence prefix match with `**`.
fn could_beneath_segments(pattern: &[SegMatcher], path: &[&str]) -> bool {
    fn rec(
        p: &[SegMatcher],
        s: &[&str],
        i: usize,
        n: usize,
        seen: &mut HashSet<(usize, usize)>,
    ) -> bool {
        if n == s.len() {
            return true;
        }
        if i == p.len() {
            return false;
        }
        if !seen.insert((i, n)) {
            return false;
        }
        match &p[i] {
            SegMatcher::Any => rec(p, s, i + 1, n, seen) || rec(p, s, i, n + 1, seen),
            SegMatcher::Glob(m) => m.is_match(s[n]) && rec(p, s, i + 1, n + 1, seen),
            SegMatcher::Never => false,
        }
    }
    rec(pattern, path, 0, 0, &mut HashSet::new())
}

fn path_segments(rel: &str) -> Vec<&str> {
    let s = rel.trim_end_matches('/').trim_end_matches('\\');
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(['/', '\\']).collect()
    }
}

/// `Faa` (byte 3839478): VCS folder names not named in a segment of any exception
/// pattern (brace-expanded, lowercased first when `ignoreCase`).
fn protected_vcs_names(exception_patterns: &[String], ignore_case: bool) -> HashSet<String> {
    let mut mentioned = HashSet::new();
    for p in exception_patterns {
        let text = if ignore_case {
            p.to_lowercase()
        } else {
            p.clone()
        };
        for branch in brace_expand(&text) {
            for seg in split_glob(&branch, '/') {
                mentioned.insert(seg);
            }
        }
    }
    VCS_DIRS
        .iter()
        .filter(|name| !mentioned.contains(**name))
        .map(|name| (*name).to_string())
        .collect()
}

impl ExcludeSet {
    /// Build from `files.exclude` (or `search.exclude`) rules with case-sensitive
    /// matching. See [`Self::new_with_case`] for the workspace folder's case setting.
    pub fn new(patterns: &[(String, ExcludeValue)]) -> Self {
        Self::new_with_case(patterns, false)
    }

    /// `dq` (byte 3839928): positive patterns exclude all `!` keys; only boolean `true`
    /// relative non-empty `!` patterns become exceptions. `ignoreCase` is the workspace
    /// folder's file-system case setting (`!hasCapability(root, 1024)`), and is also the
    /// explicit seam tests set per folder.
    pub fn new_with_case(patterns: &[(String, ExcludeValue)], ignore_case: bool) -> Self {
        Self::build(patterns, ignore_case, true)
    }

    /// Positive-only matcher for settings that are not `files.exclude`/`search.exclude`
    /// (`files.watcherExclude`, filter text globs): every active key compiles as a glob.
    pub fn positive_only(patterns: &[(String, ExcludeValue)]) -> Self {
        Self::build(patterns, false, false)
    }

    fn build(
        patterns: &[(String, ExcludeValue)],
        ignore_case: bool,
        exceptions_enabled: bool,
    ) -> Self {
        let mut builder = GlobSetBuilder::new();
        let mut when = Vec::new();
        let mut skipped = 0;
        for (pattern, value) in patterns {
            if !value.is_active() || (exceptions_enabled && is_exception_key(pattern)) {
                continue;
            }
            match glob_case(pattern.trim(), ignore_case) {
                Ok(g) => {
                    builder.add(g);
                    when.push(value.when().map(str::to_string));
                }
                Err(err) => {
                    tracing::warn!(pattern, %err, "invalid exclude glob; skipped");
                    skipped += 1;
                }
            }
        }
        let set = builder.build().unwrap_or_else(|err| {
            tracing::warn!(%err, "exclude globs failed to compile; excluding nothing");
            GlobSet::empty()
        });

        let mut ex_builder = GlobSetBuilder::new();
        let mut exception_patterns = Vec::new();
        let mut fallback_prefix = Vec::new();
        let mut exception_segments = Vec::new();
        if exceptions_enabled {
            for pat in extract_exception_patterns(patterns) {
                // `Nvr` rejects patterns over `LQt` (8192) before compiling (`LQt` JS byte 3832585).
                if pat.len() > 8192 {
                    skipped += 1;
                    continue;
                }
                let Ok(exact) = glob_case(&pat, ignore_case) else {
                    skipped += 1;
                    continue;
                };
                ex_builder.add(exact);
                match glob_case(&format!("{pat}/**"), ignore_case) {
                    Ok(sub) => {
                        ex_builder.add(sub);
                    }
                    Err(_) => {
                        if let Ok(g) = glob_case(&pat, ignore_case) {
                            fallback_prefix.push(g.compile_matcher());
                        }
                    }
                }
                exception_segments.push(segment_matchers(&pat, ignore_case));
                exception_patterns.push(pat);
            }
        }
        let exception_globs = ex_builder.build().unwrap_or_else(|_| GlobSet::empty());
        let protected_vcs = protected_vcs_names(&exception_patterns, ignore_case);
        Self {
            set,
            when,
            skipped,
            exception_patterns,
            exception_globs,
            fallback_prefix,
            exception_segments,
            protected_vcs,
            ignore_case,
        }
    }

    /// Several settings' patterns merged by key (`files.exclude` then `search.exclude`).
    pub fn union(lists: &[&[(String, ExcludeValue)]]) -> Self {
        Self::new(&merge_excludes(lists))
    }

    pub fn union_with_case(lists: &[&[(String, ExcludeValue)]], ignore_case: bool) -> Self {
        Self::new_with_case(&merge_excludes(lists), ignore_case)
    }

    /// `ignoreCase` from the workspace folder's file system (`for_root` seam).
    pub fn for_root(patterns: &[(String, ExcludeValue)], root: &Path) -> Self {
        Self::new_with_case(patterns, fs_ignore_case(root))
    }

    pub fn union_for_root(lists: &[&[(String, ExcludeValue)]], root: &Path) -> Self {
        Self::union_with_case(lists, fs_ignore_case(root))
    }

    pub fn len(&self) -> usize {
        self.when.len()
    }

    pub fn is_empty(&self) -> bool {
        self.when.is_empty()
    }

    /// Patterns that did not compile.
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn ignore_case(&self) -> bool {
        self.ignore_case
    }

    /// Valid exception patterns without the leading `!` (`dq.exceptions`).
    pub fn exceptions(&self) -> &[String] {
        &self.exception_patterns
    }

    pub fn has_exceptions(&self) -> bool {
        !self.exception_patterns.is_empty()
    }

    /// Positive-only `matchesExclude` (the `i` matcher in `dq`, ignoring exceptions).
    pub fn matches_exclude(&self, rel: &str, has_sibling: &dyn Fn(&str) -> bool) -> bool {
        if self.is_empty() || rel.is_empty() {
            return false;
        }
        self.set
            .matches(rel)
            .into_iter()
            .any(|ix| match &self.when[ix] {
                None => true,
                Some(clause) => {
                    let name = rel.rsplit('/').next().unwrap_or(rel);
                    let base = match name.rfind('.') {
                        Some(dot) if dot > 0 => &name[..dot],
                        _ => name,
                    };
                    has_sibling(&clause.replace("$(basename)", base))
                }
            })
    }

    /// `isExcepted` (`v` in `dq`): matches an exception pattern or lies beneath an
    /// excepted folder, and does not pass through a protected VCS folder segment.
    pub fn is_excepted(&self, rel: &str) -> bool {
        if !self.has_exceptions() || rel.is_empty() {
            return false;
        }
        let segs = path_segments(rel);
        if self.has_protected_vcs(&segs) {
            return false;
        }
        if self.exception_globs.is_match(rel) {
            return true;
        }
        if !self.fallback_prefix.is_empty() {
            for (i, ch) in rel.char_indices() {
                if i > 0
                    && (ch == '/' || ch == '\\')
                    && self.fallback_prefix.iter().any(|m| m.is_match(&rel[..i]))
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn could_exception_match_beneath(&self, rel: &str) -> bool {
        if !self.has_exceptions() {
            return false;
        }
        let segs = path_segments(rel);
        if self.has_protected_vcs(&segs) {
            return false;
        }
        self.exception_segments
            .iter()
            .any(|u| could_beneath_segments(u, &segs))
    }

    fn has_protected_vcs(&self, segs: &[&str]) -> bool {
        segs.iter().any(|seg| {
            if self.ignore_case {
                self.protected_vcs.contains(&seg.to_lowercase())
            } else {
                self.protected_vcs.contains(*seg)
            }
        })
    }

    fn parent_folder_excluded(&self, rel: &str) -> bool {
        rel.match_indices('/')
            .map(|(i, _)| &rel[..i])
            .filter(|p| !p.is_empty())
            .any(|prefix| self.matches_exclude(prefix, &|_| false))
    }

    /// A path is excluded for files/search (`$ua` byte 4436433, `isParentFolderExcluded`):
    /// itself or a folder above it matches positive excludes, and it is not excepted.
    pub fn is_path_excluded(&self, rel: &str, has_sibling: &dyn Fn(&str) -> bool) -> bool {
        (self.parent_folder_excluded(rel) || self.matches_exclude(rel, has_sibling))
            && !self.is_excepted(rel)
    }

    /// Whether a walker enters `rel` as a directory (`Pat.isVisited` for dirs).
    pub fn is_dir_visited(&self, rel: &str, has_sibling: &dyn Fn(&str) -> bool) -> bool {
        !self.is_path_excluded(rel, has_sibling) || self.could_exception_match_beneath(rel)
    }

    /// `Pat` (byte 3841037): `(isParentExcluded || matchesExclude || isHidden) &&
    /// !isExcepted` for `is_excluded`, and `!is_excluded || (is_dir &&
    /// couldExceptionMatchBeneath)` for `is_visited`.
    pub fn pat(
        &self,
        rel: &str,
        is_dir: bool,
        is_parent_excluded: bool,
        is_hidden: bool,
        has_sibling: &dyn Fn(&str) -> bool,
    ) -> ExcludeDecision {
        let is_excluded =
            (is_parent_excluded || is_hidden || self.matches_exclude(rel, has_sibling))
                && !self.is_excepted(rel);
        let is_visited = !is_excluded || (is_dir && self.could_exception_match_beneath(rel));
        ExcludeDecision {
            is_excluded,
            is_visited,
        }
    }

    /// Whether `rel` itself matches positive excludes and is not excepted (`dq.matches`
    /// without ancestor prefixes, for callers that already handle ancestry).
    pub fn is_excluded(&self, rel: &str, has_sibling: &dyn Fn(&str) -> bool) -> bool {
        self.matches_exclude(rel, has_sibling) && !self.is_excepted(rel)
    }
}

/// File-system case-insensitivity for `root` (VS Code `!hasCapability(root, 1024)`):
/// probes an existing path component with its ASCII case toggled and compares
/// `(dev, ino)` — read-only, never creates files. Cached per root path.
pub fn fs_ignore_case(root: &Path) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock()
        && let Some(&v) = map.get(root)
    {
        return v;
    }
    let value = probe_fs_ignore_case(root);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 256 {
            map.clear();
        }
        map.insert(root.to_path_buf(), value);
    }
    value
}

#[cfg(unix)]
fn probe_fs_ignore_case(root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    for ancestor in root.ancestors() {
        let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.bytes().any(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let toggled: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else {
                    c
                }
            })
            .collect();
        let Some(parent) = ancestor.parent() else {
            continue;
        };
        let Ok(orig) = std::fs::metadata(ancestor) else {
            continue;
        };
        return match std::fs::metadata(parent.join(&toggled)) {
            Ok(m) => m.dev() == orig.dev() && m.ino() == orig.ino(),
            Err(_) => false,
        };
    }
    cfg!(not(target_os = "linux"))
}

#[cfg(not(unix))]
fn probe_fs_ignore_case(_root: &Path) -> bool {
    !cfg!(target_os = "linux")
}

/// Ripgrep pass-2 `-g` glob values for exceptions (`b2` in extensionHostProcess.js byte
/// 1611283, plus positive `S/**` globs and protected VCS `!**/<name>` excludes). Passed
/// as `-g <value>` in order by callers spawning `rg`.
pub fn exception_rg_globs(patterns: &[String], ignore_case: bool) -> Vec<String> {
    fn push_unique(out: &mut Vec<String>, seen: &mut HashSet<String>, v: String) {
        if seen.insert(v.clone()) {
            out.push(v);
        }
    }
    fn ed(s: &str) -> String {
        if s.starts_with("**") || s.starts_with('/') {
            s.to_string()
        } else {
            format!("/{s}")
        }
    }

    let expanded: Vec<String> = patterns.iter().flat_map(|p| brace_expand(p)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if !expanded.iter().any(|o| o.starts_with("**")) {
        push_unique(&mut out, &mut seen, "!*".to_string());
        for o in &expanded {
            let parts = split_glob(o, '/');
            for s in 1..parts.len() {
                let dir = ed(&parts[..s].join("/"));
                push_unique(&mut out, &mut seen, format!("{dir}/"));
            }
        }
    }
    for o in &expanded {
        push_unique(&mut out, &mut seen, ed(o));
        push_unique(&mut out, &mut seen, ed(&format!("{o}/**")));
    }
    let protected = protected_vcs_names(patterns, ignore_case);
    for name in VCS_DIRS {
        if protected.contains(name) {
            push_unique(&mut out, &mut seen, format!("!**/{name}"));
        }
    }
    out
}
