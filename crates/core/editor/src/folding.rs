//! Code folding regions: nested row ranges with a collapsed flag, merged from a provider's
//! ranges on every update and moved through edits. Ports VS Code's `FoldingRegions` (`uk`),
//! `FoldingModel` (`Njt`) and `HiddenRangeModel` (`Wjt`). Rows are 0-based buffer rows and
//! `end` is inclusive.
use crate::{Editor, InjectOwner};
use nv_display::{InjectSide, InjectStyle, Injection};
pub use nv_settings::FoldingStrategy;
use nv_text::{Assoc, ChangeSet, Rope, SelRange, Selections};
use std::ops::Range;

/// VS Code `MAX_FOLDING_REGIONS` (`zKo`).
pub const MAX_FOLD_REGIONS: usize = 65_535;
/// VS Code `MAX_LINE_NUMBER` (`sW`), a 1-based line number.
pub const MAX_FOLD_LINE: u32 = 16_777_215;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldKind {
    Comment,
    Imports,
    Region,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub start: u32,
    pub end: u32,
    pub kind: Option<FoldKind>,
}

/// Who made a region: the provider, the user (`editor.createFoldingRangeFromSelection`) or
/// a collapsed provider region the provider no longer reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldSource {
    Provider,
    Manual,
    Recovered,
}

#[derive(Clone, Debug)]
pub struct FoldRegion {
    pub start: u32,
    pub end: u32,
    pub collapsed: bool,
    pub source: FoldSource,
    pub kind: Option<FoldKind>,
    pub parent: Option<usize>,
    /// Byte offsets of the start of the start and end rows; they follow edits and the rows
    /// are derived from them again.
    start_anchor: usize,
    end_anchor: usize,
}

impl FoldRegion {
    pub fn contains_line(&self, row: u32) -> bool {
        self.start <= row && row <= self.end
    }

    pub fn hides_line(&self, row: u32) -> bool {
        self.start < row && row <= self.end
    }

    pub fn contained_by(&self, other: &FoldRegion) -> bool {
        other.start <= self.start && other.end >= self.end
    }
}

#[derive(Clone, Debug, Default)]
pub struct FoldingModel {
    /// Sorted by `start`, nested.
    regions: Vec<FoldRegion>,
}

/// A region before the nesting filter.
#[derive(Clone)]
struct Candidate {
    start: u32,
    end: u32,
    collapsed: bool,
    source: FoldSource,
    kind: Option<FoldKind>,
}

impl FoldingModel {
    pub fn regions(&self) -> &[FoldRegion] {
        &self.regions
    }

    /// The innermost region containing `row`.
    pub fn region_at_line(&self, row: u32) -> Option<usize> {
        // Regions are sorted by start, so the last one starting at or before `row` that
        // still contains it is the innermost.
        let upto = self.regions.partition_point(|r| r.start <= row);
        let mut i = upto.checked_sub(1)?;
        loop {
            let r = &self.regions[i];
            if r.end >= row {
                return Some(i);
            }
            i = r.parent?;
        }
    }

    /// Regions containing `row`, innermost first; `filter(region, level)` with level 1 =
    /// innermost.
    pub fn all_regions_at_line(
        &self,
        row: u32,
        filter: &dyn Fn(&FoldRegion, u32) -> bool,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        let mut level = 1;
        let mut at = self.region_at_line(row);
        while let Some(i) = at {
            let r = &self.regions[i];
            if filter(r, level) {
                out.push(i);
            }
            level += 1;
            at = r.parent;
        }
        out
    }

    /// Regions inside `parent` (the top level for `None`) in document order;
    /// `filter(region, level)` with level 1 = the direct children.
    pub fn regions_inside(
        &self,
        parent: Option<usize>,
        filter: &dyn Fn(&FoldRegion, u32) -> bool,
    ) -> Vec<usize> {
        let (first, limit) = match parent {
            Some(p) => match self.regions.get(p) {
                Some(r) => (p + 1, r.end),
                None => return Vec::new(),
            },
            None => (0, u32::MAX),
        };
        let mut out = Vec::new();
        // Ends of the open ancestors below `parent`: the level is their count plus one.
        let mut open: Vec<u32> = Vec::new();
        for i in first..self.regions.len() {
            let r = &self.regions[i];
            if parent.is_some() && r.start >= limit {
                break;
            }
            while open.last().is_some_and(|&end| end < r.start) {
                open.pop();
            }
            if filter(r, open.len() as u32 + 1) {
                out.push(i);
            }
            open.push(r.end);
        }
        out
    }

    /// Flip each region's collapsed state. Returns whether the hidden ranges changed.
    pub fn toggle(&mut self, regions: &[usize]) -> bool {
        let before = self.hidden_ranges();
        // `toggleCollapseState` flips a region once however often it is listed.
        let mut regions = regions.to_vec();
        regions.sort_unstable();
        regions.dedup();
        for i in regions {
            if let Some(r) = self.regions.get_mut(i) {
                r.collapsed = !r.collapsed;
            }
        }
        self.hidden_ranges() != before
    }

    /// Set each region's collapsed state. Returns whether the hidden ranges changed.
    pub fn set_collapsed(&mut self, regions: &[usize], collapsed: bool) -> bool {
        let before = self.hidden_ranges();
        for &i in regions {
            if let Some(r) = self.regions.get_mut(i) {
                r.collapsed = collapsed;
            }
        }
        self.hidden_ranges() != before
    }

    /// `Wjt.updateHiddenRanges`, as half-open buffer row ranges.
    pub fn hidden_ranges(&self) -> Vec<Range<u32>> {
        let mut out: Vec<Range<u32>> = Vec::new();
        for r in self.regions.iter().filter(|r| r.collapsed) {
            let range = r.start + 1..r.end + 1;
            if out
                .last()
                .is_some_and(|last| range.start >= last.start && range.end <= last.end)
            {
                continue;
            }
            out.push(range);
        }
        out
    }

    /// Whether `row` is inside a collapsed region (not its first row).
    pub fn is_hidden(&self, row: u32) -> bool {
        let mut at = self.region_at_line(row);
        while let Some(i) = at {
            let r = &self.regions[i];
            if r.collapsed && r.hides_line(row) {
                return true;
            }
            at = r.parent;
        }
        false
    }

    /// Install the provider's ranges (in the order the provider gave them: by start, then
    /// by end descending), merged per `sanitizeAndMerge` with the current regions.
    /// `selection_start_rows` are the rows the selections start on. Returns whether the
    /// hidden ranges changed.
    pub fn update(
        &mut self,
        rope: &Rope,
        provider: &[FoldRange],
        selection_start_rows: &[u32],
    ) -> bool {
        let before = self.hidden_ranges();
        let max_row = (rope.len_lines() as u32).saturating_sub(1);
        let starts_inside = |from: u32, to: u32| {
            selection_start_rows
                .iter()
                .any(|&row| from <= row && row <= to)
        };
        // `_currentFoldedOrManualRanges`: only collapsed and non-provider regions take part
        // in the merge, and a collapsed one a selection starts inside of is opened.
        let current: Vec<Candidate> = self
            .regions
            .iter()
            .filter(|r| r.collapsed || r.source != FoldSource::Provider)
            .map(|r| Candidate {
                collapsed: r.collapsed && !starts_inside(r.start + 1, r.end),
                ..Candidate::from_region(r)
            })
            .collect();
        let provider: Vec<Candidate> = provider
            .iter()
            .map(|p| Candidate {
                start: p.start,
                end: p.end,
                collapsed: false,
                source: FoldSource::Provider,
                kind: p.kind,
            })
            .collect();
        let merged = merge(&provider, &current, &starts_inside);
        self.install(rope, merged, max_row);
        self.hidden_ranges() != before
    }

    /// Move every region's anchors through `changes` (`Assoc::After` for both anchors),
    /// re-derive rows and parents, and drop regions whose text collapsed to fewer than two
    /// rows.
    pub fn map_through(&mut self, rope_after: &Rope, changes: &ChangeSet) -> bool {
        if self.regions.is_empty() {
            return false;
        }
        let before = self.hidden_ranges();
        let max_row = (rope_after.len_lines() as u32).saturating_sub(1);
        let mut moved = Vec::with_capacity(self.regions.len());
        for r in &self.regions {
            let start = changes.map(r.start_anchor, Assoc::After);
            let end = changes.map(r.end_anchor, Assoc::After);
            moved.push((
                rope_after.byte_to_line(start) as u32,
                rope_after.byte_to_line(end) as u32,
                r,
            ));
        }
        let merged = moved
            .into_iter()
            .map(|(start, end, r)| Candidate {
                start,
                end,
                collapsed: r.collapsed,
                source: r.source,
                kind: r.kind,
            })
            .collect();
        self.install(rope_after, merged, max_row);
        self.hidden_ranges() != before
    }

    /// Add a manual region over `start..=end`, replacing the region that starts on `start`.
    pub fn add_manual(&mut self, rope: &Rope, start: u32, end: u32, collapsed: bool) -> bool {
        self.add_manuals(rope, &[(start, end)], collapsed)
    }

    /// `editor.createFoldingRangeFromSelection`: the existing regions act as the provider's
    /// ranges and the new ones as current manual regions, so a manual region wins over a
    /// region with its start and drops one it sticks into.
    pub fn add_manuals(&mut self, rope: &Rope, ranges: &[(u32, u32)], collapsed: bool) -> bool {
        let before = self.hidden_ranges();
        let max_row = (rope.len_lines() as u32).saturating_sub(1);
        let mut manual: Vec<Candidate> = ranges
            .iter()
            .map(|&(start, end)| Candidate {
                start,
                end,
                collapsed,
                source: FoldSource::Manual,
                kind: None,
            })
            .collect();
        manual.sort_by_key(|c| c.start);
        let existing: Vec<Candidate> = self.regions.iter().map(Candidate::from_region).collect();
        let merged = merge(&existing, &manual, &|_, _| false);
        self.install(rope, merged, max_row);
        self.hidden_ranges() != before
    }

    /// Drop manual regions that intersect any of the (half-open, non-empty) row ranges.
    pub fn remove_manual(&mut self, rows: &[Range<u32>]) -> bool {
        let before = self.hidden_ranges();
        let len = self.regions.len();
        self.regions.retain(|r| {
            r.source != FoldSource::Manual
                || !rows
                    .iter()
                    .any(|x| x.start < x.end && x.start <= r.end && r.start < x.end)
        });
        if self.regions.len() == len {
            return false;
        }
        self.link_parents();
        self.hidden_ranges() != before
    }

    /// `removeManualRanges`: `selections` as (first row, last row, empty). A cursor removes
    /// the manual region around it, or every manual and recovered region when the regions
    /// around it all come from the provider; a selection removes the ones it touches.
    pub fn remove_manual_at(&mut self, selections: &[(u32, u32, bool)]) -> bool {
        let before = self.hidden_ranges();
        let mut around: Vec<usize> = Vec::new();
        let mut all = false;
        for &(first, _, empty) in selections {
            if !empty {
                continue;
            }
            let mut at = self.region_at_line(first);
            while let Some(i) = at.filter(|&i| self.regions[i].source == FoldSource::Provider) {
                at = self.regions[i].parent;
            }
            match at {
                Some(i) => around.push(i),
                None => all = true,
            }
        }
        let touches = |r: &FoldRegion| {
            selections
                .iter()
                .any(|&(first, last, empty)| !empty && first <= r.end && r.start <= last)
        };
        let mut index = 0;
        let len = self.regions.len();
        let keep: Vec<bool> = self
            .regions
            .iter()
            .map(|r| {
                let i = index;
                index += 1;
                r.source == FoldSource::Provider || (!all && !around.contains(&i) && !touches(r))
            })
            .collect();
        let mut keep = keep.into_iter();
        self.regions.retain(|_| keep.next().unwrap_or(true));
        if self.regions.len() == len {
            return false;
        }
        self.link_parents();
        self.hidden_ranges() != before
    }

    /// The nesting filter (`sanitizeAndMerge`'s tail), then anchors and parents.
    fn install(&mut self, rope: &Rope, merged: Vec<Candidate>, max_row: u32) {
        let mut kept: Vec<Candidate> = Vec::new();
        let mut stack: Vec<u32> = Vec::new(); // ends of the open ancestors
        let mut last_start: Option<u32> = None;
        for c in merged {
            while stack.last().is_some_and(|&end| end < c.start) {
                stack.pop();
            }
            if c.end > c.start
                && last_start.is_none_or(|s| c.start > s)
                && c.end <= max_row
                && c.end < MAX_FOLD_LINE
                && stack.last().is_none_or(|&end| end >= c.end)
            {
                last_start = Some(c.start);
                stack.push(c.end);
                kept.push(c);
                if kept.len() == MAX_FOLD_REGIONS {
                    break;
                }
            }
        }
        self.regions = kept
            .into_iter()
            .map(|c| FoldRegion {
                start: c.start,
                end: c.end,
                collapsed: c.collapsed,
                source: c.source,
                kind: c.kind,
                parent: None,
                start_anchor: rope.line_to_byte(c.start as usize),
                end_anchor: rope.line_to_byte(c.end as usize),
            })
            .collect();
        self.link_parents();
    }

    fn link_parents(&mut self) {
        let mut stack: Vec<usize> = Vec::new();
        for i in 0..self.regions.len() {
            let start = self.regions[i].start;
            while stack.last().is_some_and(|&p| self.regions[p].end < start) {
                stack.pop();
            }
            self.regions[i].parent = stack.last().copied();
            stack.push(i);
        }
    }
}

/// `sanitizeAndMerge` without the nesting filter: two cursors over `provider` and `current`,
/// both ordered by start row.
fn merge(
    provider: &[Candidate],
    current: &[Candidate],
    starts_inside: &dyn Fn(u32, u32) -> bool,
) -> Vec<Candidate> {
    let (mut pi, mut ci) = (0, 0);
    let mut merged = Vec::new();
    while pi < provider.len() || ci < current.len() {
        let p = provider.get(pi);
        let c = current.get(ci);
        let take_current = match (p, c) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(p), Some(c)) => p.start >= c.start,
        };
        let pick = match (p, c) {
            (_, Some(c)) if take_current => {
                if let Some(p) = p.filter(|p| p.start == c.start) {
                    pi += 1;
                    ci += 1;
                    if c.source == FoldSource::Manual {
                        Some(c.clone())
                    } else {
                        Some(Candidate {
                            collapsed: c.collapsed
                                && (c.end == p.end || !starts_inside(p.start + 1, p.end + 1)),
                            source: FoldSource::Provider,
                            ..p.clone()
                        })
                    }
                } else {
                    ci += 1;
                    let mut cand = c.clone();
                    if c.collapsed && c.source == FoldSource::Provider {
                        cand.source = FoldSource::Recovered;
                    }
                    Some(cand)
                }
            }
            (Some(p), _) => {
                pi += 1;
                // Dropped when a manual region starts inside it and ends after it.
                let clash = current[ci..]
                    .iter()
                    .take_while(|c| c.start <= p.end)
                    .any(|c| c.source == FoldSource::Manual && c.end > p.end);
                (!clash).then(|| p.clone())
            }
            _ => break,
        };
        merged.extend(pick);
    }
    merged
}

impl Candidate {
    fn from_region(r: &FoldRegion) -> Self {
        Candidate {
            start: r.start,
            end: r.end,
            collapsed: r.collapsed,
            source: r.source,
            kind: r.kind,
        }
    }
}

// ---- the indentation provider ------------------------------------------------------------

/// What a language's `language-configuration.json` says about folding (VS Code 1.140.0's
/// bundled extensions).
#[derive(Debug)]
pub struct FoldLanguage {
    pub id: &'static str,
    /// `folding.offSide`: blank lines end a block.
    pub off_side: bool,
    /// `folding.markers.start` and `.end`.
    pub markers: Option<(&'static str, &'static str)>,
    pub block_comment_start: Option<&'static str>,
}

const SLASH_MARKERS: Option<(&str, &str)> =
    Some((r"^\s*//\s*#?region\b", r"^\s*//\s*#?endregion\b"));

const fn slashes(id: &'static str) -> FoldLanguage {
    FoldLanguage {
        id,
        off_side: false,
        markers: SLASH_MARKERS,
        block_comment_start: Some("/*"),
    }
}

pub const FOLD_LANGUAGES: &[FoldLanguage] = &[
    slashes("rust"),
    slashes("typescript"),
    slashes("typescriptreact"),
    slashes("javascript"),
    slashes("javascriptreact"),
    slashes("json"),
    FoldLanguage {
        id: "python",
        off_side: true,
        markers: Some((r"^\s*#\s*region\b", r"^\s*#\s*endregion\b")),
        block_comment_start: Some("\"\"\""),
    },
    FoldLanguage {
        id: "markdown",
        off_side: true,
        markers: Some((
            r"^\s*<!--\s*#?region\b.*-->",
            r"^\s*<!--\s*#?endregion\b.*-->",
        )),
        block_comment_start: Some("<!--"),
    },
    // extensions/html/language-configuration.json
    FoldLanguage {
        id: "html",
        off_side: false,
        markers: Some((
            r"^\s*<!--\s*#region\b.*-->",
            r"^\s*<!--\s*#endregion\b.*-->",
        )),
        block_comment_start: Some("<!--"),
    },
    // extensions/css/language-configuration.json
    FoldLanguage {
        id: "css",
        off_side: false,
        markers: Some((
            r"^\s*\/\*\s*#region\b\s*(.*?)\s*\*\/",
            r"^\s*\/\*\s*#endregion\b.*\*\/",
        )),
        block_comment_start: Some("/*"),
    },
    // extensions/yaml/language-configuration.json, also the `dockercompose` language's.
    yaml("yaml"),
    yaml("dockercompose"),
    // extensions/shellscript/language-configuration.json
    FoldLanguage {
        id: "shellscript",
        off_side: false,
        markers: Some((r"^\s*#\s*#?region\b.*", r"^\s*#\s*#?endregion\b.*")),
        block_comment_start: None,
    },
    // extensions/xml/xml.language-configuration.json
    FoldLanguage {
        id: "xml",
        off_side: false,
        markers: Some((
            r"^\s*<!--\s*#region\b.*-->",
            r"^\s*<!--\s*#endregion\b.*-->",
        )),
        block_comment_start: Some("<!--"),
    },
    // extensions/go/language-configuration.json
    FoldLanguage {
        id: "go",
        off_side: false,
        markers: Some((r"^\s*//\s*#?region\b", r"^\s*//\s*#?endregion\b")),
        block_comment_start: Some("/*"),
    },
    // extensions/java/language-configuration.json
    FoldLanguage {
        id: "java",
        off_side: false,
        markers: Some((
            r"^\s*//\s*(?:(?:#?region\b)|(?:<editor-fold\b))",
            r"^\s*//\s*(?:(?:#?endregion\b)|(?:</editor-fold>))",
        )),
        block_comment_start: Some("/*"),
    },
    // extensions/cpp/language-configuration.json, shared by `c` and `cpp`.
    pragma_region("c"),
    pragma_region("cpp"),
    // extensions/ruby/language-configuration.json: no `folding` block.
    FoldLanguage {
        id: "ruby",
        off_side: false,
        markers: None,
        block_comment_start: Some("=begin"),
    },
];

const fn pragma_region(id: &'static str) -> FoldLanguage {
    FoldLanguage {
        id,
        off_side: false,
        markers: Some((
            r"^\s*#\s*pragma\s+region\b",
            r"^\s*#\s*pragma\s+endregion\b",
        )),
        block_comment_start: Some("/*"),
    }
}

const fn yaml(id: &'static str) -> FoldLanguage {
    FoldLanguage {
        id,
        off_side: true,
        markers: Some((r"^\s*#\s*region\b", r"^\s*#\s*endregion\b")),
        block_comment_start: None,
    }
}

/// TOML, plain text and anything unlisted.
pub const NO_FOLD_LANGUAGE: FoldLanguage = FoldLanguage {
    id: "",
    off_side: false,
    markers: None,
    block_comment_start: None,
};

pub fn fold_language(id: &str) -> &'static FoldLanguage {
    FOLD_LANGUAGES
        .iter()
        .find(|l| l.id == id)
        .unwrap_or(&NO_FOLD_LANGUAGE)
}

/// `(start|end)` as one expression: the first group matches a start marker.
fn marker_regex(lang: &FoldLanguage) -> Option<&'static regex::Regex> {
    static CACHE: std::sync::OnceLock<Vec<(&'static str, regex::Regex)>> =
        std::sync::OnceLock::new();
    let (_, _) = lang.markers?;
    CACHE
        .get_or_init(|| {
            FOLD_LANGUAGES
                .iter()
                .filter_map(|l| {
                    let (start, end) = l.markers?;
                    let re = regex::Regex::new(&format!("({start})|(?:{end})")).ok()?;
                    Some((l.id, re))
                })
                .collect()
        })
        .iter()
        .find(|(id, _)| *id == lang.id)
        .map(|(_, re)| re)
}

/// Leading width of `line` with tabs going to the next tab stop; `-1` for a blank line
/// (VS Code `computeIndentLevel`).
fn indent_level(line: &str, tab_size: u32) -> i64 {
    let mut width = 0u32;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width = width - width % tab_size + tab_size,
            _ => return i64::from(width),
        }
    }
    -1
}

struct IndentEntry {
    indent: i64,
    end_above: u32,
    line: u32,
}

/// `mYn`: the folding ranges of the text by indentation, with region markers. Rows are
/// 0-based; the algorithm itself runs on 1-based lines as in VS Code. `limit` is
/// `editor.foldingMaximumRegions`.
pub fn indentation_ranges(
    rope: &Rope,
    tab_size: u32,
    lang: &FoldLanguage,
    limit: usize,
) -> Vec<FoldRange> {
    let tab_size = tab_size.max(1);
    let lines = rope.len_lines() as u32;
    let markers = marker_regex(lang);
    let marker_lead = lang
        .markers
        .and_then(|(start, _)| start.trim_start_matches("^\\s*").chars().next());
    // Found regions as (start, end, indent) on 1-based lines, in descending start order.
    let mut found: Vec<(u32, u32, i64)> = Vec::new();
    let mut stack = vec![IndentEntry {
        indent: -1,
        end_above: lines + 1,
        line: lines + 1,
    }];
    for p in (1..=lines).rev() {
        let text = rope.line_text(p as usize - 1);
        let g = indent_level(&text, tab_size);
        if g == -1 {
            if let (true, Some(top)) = (lang.off_side, stack.last_mut()) {
                top.end_above = p;
            }
            continue;
        }
        let (mut is_start, mut is_end) = (false, false);
        let leads = text.trim_start().chars().next() == marker_lead;
        if let Some(caps) = markers.filter(|_| leads).and_then(|re| re.captures(&text)) {
            is_start = caps.get(1).is_some();
            is_end = !is_start;
        }
        if is_start {
            // The nearest open end marker above in the stack pairs with this start.
            if let Some(y) = (1..stack.len()).rev().find(|&y| stack[y].indent == -2) {
                stack.truncate(y + 1);
                let entry = &mut stack[y];
                found.push((p, entry.line, g));
                entry.line = p;
                entry.indent = g;
                entry.end_above = p;
                continue;
            }
        } else if is_end {
            stack.push(IndentEntry {
                indent: -2,
                end_above: p,
                line: p,
            });
            continue;
        }
        if stack.last().is_some_and(|top| top.indent > g) {
            while stack.last().is_some_and(|top| top.indent > g) {
                stack.pop();
            }
            if let Some(top) = stack.last() {
                let y = top.end_above - 1;
                if y.saturating_sub(p) >= 1 {
                    found.push((p, y, g));
                }
            }
        }
        match stack.last_mut() {
            Some(top) if top.indent == g => top.end_above = p,
            _ => stack.push(IndentEntry {
                indent: g,
                end_above: p,
                line: p,
            }),
        }
    }
    found.retain(|&(s, e, _)| s <= MAX_FOLD_LINE && e <= MAX_FOLD_LINE);
    let kept = limit_by_indent(&found, limit, 1000);
    kept.into_iter()
        .rev()
        .map(|(start, end, _)| FoldRange {
            start: start - 1,
            end: end - 1,
            kind: None,
        })
        .collect()
}

/// `toIndentRanges`: more regions than `limit` keep the ones with the smallest indent,
/// and of the first indent that does not fit entirely, the earliest in the document.
/// `found` and the result are in descending start order.
fn limit_by_indent(
    found: &[(u32, u32, i64)],
    limit: usize,
    counted_below: i64,
) -> Vec<(u32, u32, i64)> {
    if found.len() <= limit {
        return found.to_vec();
    }
    // `indentOccurrences` only counts indents below 1000.
    let mut occurrences: Vec<usize> = Vec::new();
    for &(_, _, indent) in found {
        if (0..counted_below).contains(&indent) {
            let i = indent as usize;
            if occurrences.len() <= i {
                occurrences.resize(i + 1, 0);
            }
            occurrences[i] += 1;
        }
    }
    let mut below = 0;
    let mut cut = occurrences.len() as i64;
    for (indent, &n) in occurrences.iter().enumerate() {
        if n > 0 {
            if n + below > limit {
                cut = indent as i64;
                break;
            }
            below += n;
        }
    }
    let mut taken_at_cut = below;
    let mut out = Vec::with_capacity(limit);
    // Document order is the reverse of `found`.
    for &(s, e, indent) in found.iter().rev() {
        let keep = indent < cut
            || (indent == cut && {
                taken_at_cut += 1;
                taken_at_cut - 1 < limit
            });
        if keep {
            out.push((s, e, indent));
        }
    }
    out.reverse();
    out
}

/// `uKi` and `dKi`: a provider's ranges (sorted by start) beyond `limit` keep the outermost
/// nesting levels, and of the first level that does not fit entirely, the earliest.
fn limit_provider_ranges(ranges: &[FoldRange], limit: usize) -> Vec<FoldRange> {
    if ranges.len() <= limit {
        return ranges.to_vec();
    }
    let mut stack: Vec<&FoldRange> = Vec::new();
    let mut top: Option<&FoldRange> = None;
    // (start, end, level) in document order; `limit_by_indent` takes them reversed.
    let mut found: Vec<(u32, u32, i64)> = Vec::new();
    for r in ranges {
        match top {
            None => top = Some(r),
            // The same start as the one before: the bundle skips it.
            Some(t) if r.start <= t.start => continue,
            Some(t) if r.end <= t.end => {
                stack.push(t);
                top = Some(r);
            }
            Some(t) if r.start > t.end => {
                let mut current = stack.pop();
                while current.is_some_and(|c| r.start > c.end) {
                    current = stack.pop();
                }
                if let Some(c) = current {
                    stack.push(c);
                }
                top = Some(r);
            }
            // Starts inside the last one and ends after it: added, nothing changes.
            Some(_) => {}
        }
        found.push((r.start, r.end, stack.len() as i64));
    }
    found.reverse();
    let kinds: std::collections::HashMap<(u32, u32), Option<FoldKind>> =
        ranges.iter().map(|r| ((r.start, r.end), r.kind)).collect();
    limit_by_indent(&found, limit, 30)
        .into_iter()
        .rev()
        .map(|(start, end, _)| FoldRange {
            start,
            end,
            kind: kinds.get(&(start, end)).copied().flatten(),
        })
        .collect()
}

// ---- the editor integration --------------------------------------------------------------

/// What the settings say about folding (`editor.folding*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldingOptions {
    pub enabled: bool,
    pub strategy: FoldingStrategy,
    pub maximum_regions: u32,
    pub imports_by_default: bool,
}

impl Default for FoldingOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            strategy: FoldingStrategy::Auto,
            maximum_regions: 5000,
            imports_by_default: false,
        }
    }
}

/// U+22EF, what `.inline-folded::after` renders.
pub(crate) const PLACEHOLDER: &str = "\u{22ef}";

impl Editor {
    pub fn set_folding_options(&mut self, options: FoldingOptions) {
        self.fold_options = options;
        if self.folding_enabled() {
            self.refresh_folding();
        } else {
            self.folding = FoldingModel::default();
            self.push_hidden();
        }
    }

    pub fn folding_options(&self) -> FoldingOptions {
        self.fold_options
    }

    /// `editor.folding` and not a file too large for tokenization (Task 20).
    pub fn folding_enabled(&self) -> bool {
        self.fold_options.enabled && !self.large_file
    }

    /// How many buffer rows the display keeps showing against their folds until the next
    /// refresh (`onModelLinesInserted`'s visible inserted lines). Always 0 with folding off.
    pub fn fold_exposed_rows(&self) -> u32 {
        self.fold_exposed.iter().map(|r| r.end - r.start).sum()
    }

    /// How many times the fold placeholders were rebuilt from the regions: an edit that moves
    /// no placeholder rebuilds none.
    pub fn fold_placeholder_builds(&self) -> u64 {
        self.placeholder_builds
    }

    /// Bumped whenever the rows on screen change without the text changing (folds); view
    /// caches key on it.
    pub fn display_generation(&self) -> u64 {
        self.display_map.generation()
    }

    /// `editor.renderControlCharacters`: control characters are drawn as pictures and
    /// `[U+XXXX]` (on by default). A change makes the rows build again.
    pub fn set_render_control_characters(&mut self, on: bool) {
        self.display_map.set_render_control_characters(on);
    }

    pub fn folding(&self) -> &FoldingModel {
        &self.folding
    }

    pub fn folding_refreshes(&self) -> u64 {
        self.folding_refreshes
    }

    /// Recompute the provider ranges (indentation, or the language server's unless the
    /// strategy is `Indentation`) and merge them with the current regions. Returns whether
    /// the display changed.
    pub fn refresh_folding(&mut self) -> bool {
        if !self.folding_enabled() {
            return false;
        }
        self.folding_refreshes += 1;
        let rope = self.rope();
        // The bundle asks the provider again after every change, so it never merges a list
        // computed for older text: one that is not for this version is dropped for good.
        if self
            .provider_ranges
            .as_ref()
            .is_some_and(|(version, _)| *version != self.version())
        {
            self.provider_ranges = None;
        }
        let provided = self
            .provider_ranges
            .as_ref()
            .map(|(_, r)| r.as_slice())
            .filter(|_| self.fold_options.strategy != FoldingStrategy::Indentation);
        let ranges = match provided {
            Some(ranges) => {
                limit_provider_ranges(ranges, self.fold_options.maximum_regions as usize)
            }
            None => indentation_ranges(
                &rope,
                self.options.tab_size,
                fold_language(self.language.id),
                self.fold_options.maximum_regions as usize,
            ),
        };
        let starts: Vec<u32> = self
            .selections
            .ranges()
            .iter()
            .map(|r| rope.byte_to_line(r.start()) as u32)
            .collect();
        let hidden_changed = self.folding.update(&rope, &ranges, &starts);
        let injected = self.push_hidden();
        if hidden_changed {
            self.adjust_selections(true);
        }
        hidden_changed || injected
    }

    /// 7D (AM4): the folding ranges of a language server, computed for buffer `version`.
    /// A list for any other version is dropped (never merged), and one kept here is dropped
    /// as soon as the text changes. Sorted by start, then by end descending, as the merge
    /// expects. Refreshes the regions.
    pub fn set_provider_fold_ranges(&mut self, version: u64, ranges: Vec<FoldRange>) {
        if version != self.version() {
            return;
        }
        let mut r = ranges;
        r.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
        self.provider_ranges = Some((version, r));
        self.invalidate_sticky_models();
        self.refresh_folding();
    }

    /// Back to the indentation provider.
    pub fn clear_provider_fold_ranges(&mut self) {
        self.provider_ranges = None;
        self.invalidate_sticky_models();
    }

    /// Toggle regions: hides or shows their rows, and moves selections out of hidden rows.
    pub fn fold_toggle(&mut self, regions: &[usize]) {
        if self.folding.toggle(regions) {
            self.push_hidden();
            self.adjust_selections(true);
        } else {
            self.push_hidden();
        }
    }

    /// Set the collapsed state of regions (the fold and unfold commands).
    pub fn fold_set_collapsed(&mut self, regions: &[usize], collapsed: bool) {
        if self.folding.set_collapsed(regions, collapsed) {
            self.push_hidden();
            self.adjust_selections(true);
        } else {
            self.push_hidden();
        }
    }

    /// `editor.createFoldingRangeFromSelection`: collapsed manual regions over these rows.
    pub(crate) fn fold_add_manuals(&mut self, ranges: &[(u32, u32)]) {
        let rope = self.rope();
        if self.folding.add_manuals(&rope, ranges, true) {
            self.adjust_selections(true);
        }
        self.push_hidden();
    }

    /// `editor.removeManualFoldingRanges`: see [`FoldingModel::remove_manual_at`].
    pub(crate) fn fold_remove_manual_at(&mut self, selections: &[(u32, u32, bool)]) {
        self.folding.remove_manual_at(selections);
        self.push_hidden();
    }

    /// `revealCursor`: expand the collapsed regions that hide a selection's anchor row, then
    /// reveal the primary cursor. Returns whether any expanded.
    pub fn reveal_cursor_folds(&mut self) -> bool {
        if !self.folding_enabled() {
            return false;
        }
        let rope = self.rope();
        let mut regions = Vec::new();
        for r in self.selections.ranges() {
            let anchor = rope.byte_to_line(r.anchor) as u32;
            if self.folding.is_hidden(anchor) {
                regions.extend(
                    self.folding
                        .all_regions_at_line(anchor, &|c, _| c.collapsed && anchor > c.start),
                );
            }
        }
        if regions.is_empty() {
            return false;
        }
        self.fold_toggle(&regions);
        let head = self.selections.primary().head;
        self.reveal_offset_center_if_outside(head);
        true
    }

    /// Collapsed regions as (start, end) rows, for saved view state.
    pub fn folded_ranges(&self) -> Vec<(u32, u32)> {
        self.folding
            .regions()
            .iter()
            .filter(|r| r.collapsed)
            .map(|r| (r.start, r.end))
            .collect()
    }

    /// Collapse the regions that have exactly these rows; others are ignored.
    pub fn apply_folded_ranges(&mut self, ranges: &[(u32, u32)]) {
        let wanted: std::collections::HashSet<(u32, u32)> = ranges.iter().copied().collect();
        let hit: Vec<usize> = self
            .folding
            .regions()
            .iter()
            .enumerate()
            .filter(|(_, r)| wanted.contains(&(r.start, r.end)))
            .map(|(i, _)| i)
            .collect();
        self.fold_set_collapsed(&hit, true);
    }

    /// After one edit: shift the display's hidden rows and move the regions through it.
    /// `rope_after` is the text right after this change; `known_rows` counts the rows before
    /// it. [`Editor::fold_settle`], the tail of `map_view_state`, publishes the result.
    pub(crate) fn fold_after_change(&mut self, changes: &ChangeSet, rope_after: &Rope) {
        let total = rope_after.len_lines() as u32;
        let old_total = std::mem::replace(&mut self.known_rows, total);
        let ranges = changes.changed_ranges();
        let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
            return;
        };
        let top = rope_after.byte_to_line(first.start) as u32;
        let tail = total.saturating_sub(1 + rope_after.byte_to_line(last.end) as u32);
        let (removed, added) = (
            old_total.saturating_sub(top + tail),
            total.saturating_sub(top + tail),
        );
        // The bundle's `onModelLinesInserted` gives inserted lines the visibility of the line
        // before them: collect them against the regions as they were, before they move.
        // With folding off nothing is hidden, so nothing is exposed (and nothing would clear it).
        let exposed = if self.folding_enabled() {
            self.rows_inserted_after_visible(changes, rope_after)
        } else {
            Vec::new()
        };
        self.fold_exposed = std::mem::take(&mut self.fold_exposed)
            .into_iter()
            .flat_map(|r| map_rows(&r, top, removed, added))
            .chain(exposed)
            .collect();
        self.display_map
            .lines_replaced(rope_after, top, removed, added);
        self.folding.map_through(rope_after, changes);
    }

    /// The rows (after the change) that newlines of `changes` inserted after a row the
    /// display shows (called before the display takes the change). Only changes that insert and retain are looked at, which is what
    /// typing and Enter make: with deletions the old row of a position is not known here.
    fn rows_inserted_after_visible(
        &self,
        changes: &ChangeSet,
        rope_after: &Rope,
    ) -> Vec<Range<u32>> {
        use nv_text::Op;
        if changes.ops().iter().any(|op| matches!(op, Op::Delete(_))) {
            return Vec::new();
        }
        let (mut at, mut inserted_rows) = (0usize, 0u32);
        let mut out = Vec::new();
        for op in changes.ops() {
            match op {
                Op::Retain(n) => at += n,
                Op::Insert(s) => {
                    let rows = s.bytes().filter(|&b| b == b'\n').count() as u32;
                    if rows > 0 {
                        let row = rope_after.byte_to_line(at) as u32;
                        if !self.display_map.is_hidden(row - inserted_rows) {
                            out.push(row + 1..row + 1 + rows);
                        }
                    }
                    inserted_rows += rows;
                    at += s.len();
                }
                Op::Grow(n) => {
                    let row = rope_after.byte_to_line(at) as u32;
                    let rows = rope_after.byte_to_line(at + n) as u32 - row;
                    if rows > 0 && !self.display_map.is_hidden(row - inserted_rows) {
                        out.push(row + 1..row + 1 + rows);
                    }
                    inserted_rows += rows;
                    at += n;
                }
                Op::Delete(_) => {}
            }
        }
        out
    }

    /// After a change: hidden rows and placeholders follow the model. The
    /// selections stay where the edit put them: the bundle moves them out of hidden rows
    /// only when the hidden ranges change through a fold operation or the refresh
    /// (`Wjt.adjustSelections` from `onHiddenRangesChanges`), so a cursor an edit left in
    /// a fold is what the delayed refresh and `revealCursor` unfold.
    pub(crate) fn fold_settle(&mut self, rope_after: &Rope) {
        self.push_hidden_in(rope_after);
    }

    /// Hand the model's hidden rows and the placeholder injections to the display. Returns
    /// whether either changed.
    pub(crate) fn push_hidden(&mut self) -> bool {
        self.fold_exposed.clear();
        let rope = self.rope();
        self.push_hidden_in(&rope)
    }

    fn push_hidden_in(&mut self, rope: &Rope) -> bool {
        let rope = rope.clone();
        let ranges = if self.folding_enabled() {
            subtract_rows(self.folding.hidden_ranges(), &self.fold_exposed)
        } else {
            Vec::new()
        };
        let hidden = self.display_map.set_hidden(&rope, ranges);
        let before = self.injection_generation;
        // The placeholders the regions want, as (offset, region start): most edits move none,
        // and then nothing is built (nor compared by text, which never differs).
        let enabled = self.folding_enabled();
        let current = self
            .injections
            .iter()
            .zip(&self.injection_owners)
            .filter(|(_, o)| **o == InjectOwner::FOLDING)
            .map(|(i, _)| (i.offset, i.id));
        if !wanted_placeholders(&self.folding, &rope, enabled).eq(current) {
            self.placeholder_builds += 1;
            let wants: Vec<(usize, u64)> =
                wanted_placeholders(&self.folding, &rope, enabled).collect();
            let injections: Vec<Injection> = wants
                .into_iter()
                .map(|(offset, id)| Injection {
                    offset,
                    text: self.fold_placeholder.clone(),
                    side: InjectSide::After,
                    style: InjectStyle::FoldPlaceholder,
                    id,
                })
                .collect();
            self.set_injections(InjectOwner::FOLDING, injections);
        }
        hidden || self.injection_generation != before
    }

    /// `Wjt.adjustSelections`: an end of a selection inside a hidden range goes to the end of
    /// the row above the range.
    fn adjust_selections(&mut self, record: bool) {
        let rope = self.rope();
        let hidden = self.display_map.hidden().to_vec();
        if hidden.is_empty() {
            return;
        }
        let fix = |offset: usize| {
            let row = rope.byte_to_line(offset) as u32;
            match hidden.iter().find(|r| r.start <= row && row < r.end) {
                Some(r) => rope.line_range(r.start as usize - 1).end,
                None => offset,
            }
        };
        let ranges: Vec<SelRange> = self
            .selections
            .ranges()
            .iter()
            .map(|r| {
                let (anchor, head) = (fix(r.anchor), fix(r.head));
                if (anchor, head) == (r.anchor, r.head) {
                    *r
                } else {
                    SelRange::new(anchor, head)
                }
            })
            .collect();
        let selections = Selections::from_ranges(ranges, self.selections.primary_index());
        if selections == self.selections {
            return;
        }
        if record {
            self.set_selections(selections);
        } else {
            self.selections = selections;
        }
    }
}

/// Rows `r` after a change that replaced `removed` rows from `top` with `added`: rows below the
/// replaced ones shift, rows inside them keep their place while the new text has a row for
/// them (typing in an exposed row leaves it exposed), the rest are gone.
/// The placeholders the regions want, as (offset, region start): one per collapsed region whose
/// header is shown.
fn wanted_placeholders<'a>(
    folding: &'a FoldingModel,
    rope: &'a Rope,
    enabled: bool,
) -> impl Iterator<Item = (usize, u64)> + 'a {
    folding
        .regions()
        .iter()
        .filter(move |r| enabled && r.collapsed && !folding.is_hidden(r.start))
        .map(|r| (rope.line_range(r.start as usize).end, u64::from(r.start)))
}

fn map_rows(r: &Range<u32>, top: u32, removed: u32, added: u32) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = Vec::new();
    for row in r.clone() {
        let mapped = if row < top {
            Some(row)
        } else if row < top + removed {
            (row < top + added).then_some(row)
        } else {
            Some(row + added - removed)
        };
        match (mapped, out.last_mut()) {
            (Some(m), Some(last)) if last.end == m => last.end = m + 1,
            (Some(m), _) => out.push(m..m + 1),
            (None, _) => {}
        }
    }
    out
}

/// `ranges` without the rows in `holes`.
fn subtract_rows(ranges: Vec<Range<u32>>, holes: &[Range<u32>]) -> Vec<Range<u32>> {
    let mut out = ranges;
    for h in holes {
        out = out
            .into_iter()
            .flat_map(|r| {
                let left = r.start..r.end.min(h.start);
                let right = r.start.max(h.end)..r.end;
                [left, right].into_iter().filter(|x| x.start < x.end)
            })
            .collect();
    }
    out
}
