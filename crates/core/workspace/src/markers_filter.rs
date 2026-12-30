//! The Problems view's filter: VS Code's `MarkersFilterOptions` (git-less workbench bundle
//! class `OR`, `workbench.desktop.main.js` offset ~16506211) and the tree's `Filter`
//! (`OTi`, offset ~16530642: `filterResourceMarkers`, `filterMarker`).
//!
//! The text box holds `@source:` terms, a text (a leading `!` negates it), and globs: the text
//! split on `,` is also a list of globs (`!glob` excludes). A marker shows by its severity
//! toggle, its source, and the text matching its message lines, source, code or its file's
//! name; a file shows by an include glob, its name matching, or a marker of it showing.
//!
//! One compiled matcher per filter text: [`MarkersFilter::parse`] builds the regexp and the
//! glob sets once, and evaluating a marker allocates nothing but the match ranges it returns.
use crate::{ExcludeSet, filters::matches_fuzzy2, quick_pick::matches_camel_case};
use nv_settings::ExcludeValue;
use regex::{Regex, RegexBuilder};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

/// The severities the view lists (hints never show).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sev {
    Error,
    Warning,
    Info,
}

/// `TreeVisibility`: a node is shown, hidden, or shown only when a child is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden,
    Visible,
    Recurse,
}

/// What the filter knows of one marker.
pub struct MarkerRef<'a> {
    pub severity: Sev,
    pub message: &'a str,
    pub source: Option<&'a str>,
    pub code: Option<&'a str>,
}

/// `filterResourceMarkers`: how a file shows, and the match in its name when the text found one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceVerdict {
    pub visibility: Visibility,
    pub name_matches: Vec<Range<usize>>,
}

/// `filterMarker`: whether a marker shows, and the matches the row highlights (byte ranges
/// into the source, the code and each line of the message).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerVerdict {
    pub visibility: Visibility,
    pub source_matches: Vec<Range<usize>>,
    pub code_matches: Vec<Range<usize>>,
    pub line_matches: Vec<Vec<Range<usize>>>,
}

impl MarkerVerdict {
    fn plain(visibility: Visibility) -> Self {
        MarkerVerdict {
            visibility,
            source_matches: Vec::new(),
            code_matches: Vec::new(),
            line_matches: Vec::new(),
        }
    }

    /// A marker is a leaf: only `Visible` shows it.
    pub fn shown(&self) -> bool {
        self.visibility == Visibility::Visible
    }
}

pub struct MarkersFilter {
    show_errors: bool,
    show_warnings: bool,
    show_infos: bool,
    include_sources: Vec<String>,
    exclude_sources: Vec<String>,
    text: String,
    negate: bool,
    include_globs: Vec<String>,
    exclude_globs: Vec<String>,
    /// `files.exclude` (with `/**` added), matched against a path relative to the root.
    excludes_in_root: ExcludeSet,
    /// The `!` globs, matched against the whole path.
    excludes_anywhere: ExcludeSet,
    includes: ExcludeSet,
    root: Option<PathBuf>,
    /// The text as a case-insensitive regexp (`*` is `.*`, the rest literal).
    pattern: Option<Regex>,
}

/// `/(!)?@source:("[^"]*"|[^\s,]+)(\s*)/i`, by hand: the match's start and end, whether a `!`
/// leads it, and the value.
fn next_source_term(text: &str) -> Option<(usize, usize, bool, String)> {
    const KEY: &str = "@source:";
    let lower = text.to_lowercase();
    // `to_lowercase` can change byte lengths; work on the original when it does not.
    let haystack: &str = if lower.len() == text.len() {
        &lower
    } else {
        text
    };
    let mut from = 0;
    while let Some(at) = haystack[from..].find(KEY) {
        let key = from + at;
        let value_start = key + KEY.len();
        let rest = &text[value_start..];
        // `"[^"]*"` first, else `[^\s,]+` (an unclosed quote is then part of the value).
        let quoted = rest
            .strip_prefix('"')
            .and_then(|q| q.find('"').map(|close| close + 2));
        let value_len = quoted.or_else(|| {
            let n = rest
                .find(|c: char| c.is_whitespace() || c == ',')
                .unwrap_or(rest.len());
            (n > 0).then_some(n)
        });
        if let Some(len) = value_len {
            let value = rest[..len].to_string();
            let after = &rest[len..];
            let spaces = after.len() - after.trim_start().len();
            let (start, negated) = match text[..key].strip_suffix('!') {
                Some(_) => (key - 1, true),
                None => (key, false),
            };
            return Some((start, value_start + len + spaces, negated, value));
        }
        from = key + 1;
    }
    None
}

/// `setPattern`: a leading `.` is a file extension; the glob matches at any depth, as a file
/// or as a folder.
fn globs_for(pattern: &str) -> [String; 2] {
    let pattern = if pattern.starts_with('.') {
        format!("*{pattern}")
    } else {
        pattern.to_string()
    };
    [format!("**/{pattern}/**"), format!("**/{pattern}")]
}

fn active(patterns: &[String]) -> Vec<(String, ExcludeValue)> {
    patterns
        .iter()
        .map(|p| (p.clone(), ExcludeValue::Enabled(true)))
        .collect()
}

/// `fuzzy` matches (`uX`: `fuzzyScore` as trees use it) as byte ranges of `word`.
fn fuzzy_ranges(pattern: &str, word: &str) -> Option<Vec<Range<usize>>> {
    let chars = matches_fuzzy2(pattern, word)?;
    let starts: Vec<usize> = word
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(word.len()))
        .collect();
    Some(
        chars
            .into_iter()
            .filter_map(|r| Some(*starts.get(r.start)?..*starts.get(r.end)?))
            .collect(),
    )
}

impl MarkersFilter {
    /// `new MarkersFilterOptions(filter, filesExclude, showWarnings, showErrors, showInfos)`.
    /// `files_exclude` is empty while excluded files show; `root` is the workspace folder its
    /// patterns are relative to.
    pub fn parse(
        input: &str,
        files_exclude: &[(String, ExcludeValue)],
        root: Option<&Path>,
        show_warnings: bool,
        show_errors: bool,
        show_infos: bool,
    ) -> MarkersFilter {
        let mut rest = input.trim().to_string();
        let (mut include_sources, mut exclude_sources) = (Vec::new(), Vec::new());
        while let Some((start, end, negated, value)) = next_source_term(&rest) {
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(&value)
                .to_lowercase();
            if negated {
                exclude_sources.push(value);
            } else {
                include_sources.push(value);
            }
            let joined = format!("{}{}", &rest[..start], &rest[end..]);
            rest = joined.trim().to_string();
        }
        let negate = rest.starts_with('!');
        let text = if negate {
            rest.trim_start_matches('!')
        } else {
            rest.as_str()
        }
        .trim()
        .to_string();
        let (mut include_globs, mut exclude_globs) = (Vec::new(), Vec::new());
        if !rest.is_empty() {
            for part in rest.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                if part.starts_with('!') {
                    let glob = part.trim_start_matches('!');
                    if !glob.is_empty() {
                        exclude_globs.extend(globs_for(glob));
                    }
                } else {
                    include_globs.extend(globs_for(part));
                }
            }
        }
        // The folder's own patterns also exclude what is inside a matching folder.
        let mut in_root: Vec<(String, ExcludeValue)> = files_exclude.to_vec();
        for (pattern, value) in files_exclude {
            if !pattern.ends_with("/**") && !crate::is_exception_key(pattern) {
                in_root.push((
                    format!("{}/**", pattern.trim_end_matches('/')),
                    value.clone(),
                ));
            }
        }
        let pattern = (!text.is_empty()).then(|| {
            let source = text
                .split('*')
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join(".*");
            RegexBuilder::new(&source)
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .ok()
        });
        MarkersFilter {
            show_errors,
            show_warnings,
            show_infos,
            include_sources,
            exclude_sources,
            text,
            negate,
            excludes_in_root: match root {
                Some(r) => ExcludeSet::for_root(&in_root, r),
                None => ExcludeSet::new(&in_root),
            },
            excludes_anywhere: ExcludeSet::positive_only(&active(&exclude_globs)),
            includes: ExcludeSet::positive_only(&active(&include_globs)),
            include_globs,
            exclude_globs,
            root: root.map(Path::to_path_buf),
            pattern: pattern.flatten(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn negate(&self) -> bool {
        self.negate
    }

    pub fn include_sources(&self) -> &[String] {
        &self.include_sources
    }

    pub fn exclude_sources(&self) -> &[String] {
        &self.exclude_sources
    }

    pub fn include_globs(&self) -> &[String] {
        &self.include_globs
    }

    pub fn exclude_globs(&self) -> &[String] {
        &self.exclude_globs
    }

    /// `matchesSourceFilters`.
    pub fn matches_source(&self, source: Option<&str>) -> bool {
        if self.include_sources.is_empty() && self.exclude_sources.is_empty() {
            return true;
        }
        let source = source.map(str::to_lowercase);
        if source
            .as_ref()
            .is_some_and(|s| self.exclude_sources.contains(s))
        {
            return false;
        }
        if self.include_sources.is_empty() {
            return true;
        }
        source.is_some_and(|s| self.include_sources.contains(&s))
    }

    fn shows(&self, severity: Sev) -> bool {
        match severity {
            Sev::Error => self.show_errors,
            Sev::Warning => self.show_warnings,
            Sev::Info => self.show_infos,
        }
    }

    fn excluded(&self, path: &Path) -> bool {
        if let Some(rel) = self.root.as_deref().and_then(|r| path.strip_prefix(r).ok()) {
            let rel = rel.to_string_lossy();
            if self.excludes_in_root.is_excluded(&rel, &|_| false) {
                return true;
            }
        }
        !self.excludes_anywhere.is_empty()
            && self
                .excludes_anywhere
                .is_excluded(&path.to_string_lossy(), &|_| false)
    }

    /// `messageFilter` (`matchesFuzzy(pattern, word, false)`): the pattern as a regexp
    /// (`*` is a wildcard), else a camel case match.
    fn message_filter(&self, word: &str) -> Option<Vec<Range<usize>>> {
        if self.text.is_empty() {
            return None;
        }
        if let Some(re) = &self.pattern
            && let Some(m) = re.find(word)
        {
            return Some(vec![m.range()]);
        }
        matches_camel_case(&self.text, word)
    }

    /// `filterResourceMarkers`.
    pub fn filter_resource(&self, path: &Path, name: &str) -> ResourceVerdict {
        let plain = |visibility| ResourceVerdict {
            visibility,
            name_matches: Vec::new(),
        };
        if self.excluded(path) {
            return plain(Visibility::Hidden);
        }
        if !self.includes.is_empty()
            && self
                .includes
                .is_excluded(&path.to_string_lossy(), &|_| false)
        {
            return plain(Visibility::Visible);
        }
        if !self.text.is_empty()
            && !self.negate
            && let Some(name_matches) = fuzzy_ranges(&self.text, name)
        {
            return ResourceVerdict {
                visibility: Visibility::Visible,
                name_matches,
            };
        }
        plain(Visibility::Recurse)
    }

    /// `filterMarker`, given what the file decided (`Visible` or `Recurse`).
    pub fn filter_marker(&self, m: &MarkerRef, parent: Visibility) -> MarkerVerdict {
        if !self.shows(m.severity) || !self.matches_source(m.source) {
            return MarkerVerdict::plain(Visibility::Hidden);
        }
        if self.text.is_empty() {
            return MarkerVerdict::plain(Visibility::Visible);
        }
        let line_matches: Vec<Vec<Range<usize>>> = m
            .message
            .split(['\n', '\r'])
            .map(|line| self.message_filter(line).unwrap_or_default())
            .collect();
        let source_matches = m.source.and_then(|s| fuzzy_ranges(&self.text, s));
        let code_matches = m.code.and_then(|c| fuzzy_ranges(&self.text, c));
        let any = source_matches.is_some()
            || code_matches.is_some()
            || line_matches.iter().any(|l| !l.is_empty());
        if any && !self.negate {
            return MarkerVerdict {
                visibility: Visibility::Visible,
                source_matches: source_matches.unwrap_or_default(),
                code_matches: code_matches.unwrap_or_default(),
                line_matches,
            };
        }
        if parent == Visibility::Recurse && self.negate {
            return MarkerVerdict::plain(if any {
                Visibility::Hidden
            } else {
                Visibility::Visible
            });
        }
        MarkerVerdict::plain(parent)
    }
}
