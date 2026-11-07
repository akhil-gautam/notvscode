//! The Outline view's model without any UI (VS Code's `documentSymbols` tree logic): the
//! view state, the kind filter, the sort orders, the fuzzy filter-on-type, collapsed paths
//! and the problem counts of each symbol. Rows are computed from the symbol tree on demand;
//! the caller keeps them until the tree, the state or the markers change.
use crate::Severity;
use crate::fuzzy::{FuzzyOptions, fuzzy_score};
use nv_syntax::{Symbol, SymbolKind};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Where the state is kept (`wb.js`: `YAi.persist`).
pub const STORAGE_KEY: &str = "outline/state";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Position = 0,
    Name = 1,
    Kind = 2,
}

/// The view's toggles (`followCursor` off, `filterOnType` on, `sortBy` position).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineState {
    pub follow_cursor: bool,
    pub filter_on_type: bool,
    pub sort_by: SortBy,
}

impl Default for OutlineState {
    fn default() -> Self {
        OutlineState {
            follow_cursor: false,
            filter_on_type: true,
            sort_by: SortBy::Position,
        }
    }
}

impl OutlineState {
    pub fn to_json(&self) -> String {
        json!({
            "followCursor": self.follow_cursor,
            "filterOnType": self.filter_on_type,
            "sortBy": self.sort_by as u8,
        })
        .to_string()
    }

    /// The stored state; anything missing or malformed is the default for that field.
    pub fn from_json(text: &str) -> OutlineState {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let d = OutlineState::default();
        OutlineState {
            follow_cursor: v["followCursor"].as_bool().unwrap_or(d.follow_cursor),
            filter_on_type: v["filterOnType"].as_bool().unwrap_or(d.filter_on_type),
            sort_by: match v["sortBy"].as_u64() {
                Some(1) => SortBy::Name,
                Some(2) => SortBy::Kind,
                _ => SortBy::Position,
            },
        }
    }
}

/// `outline.show<Kind>`: the kinds the tree shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindFilter(pub [bool; 26]);

impl Default for KindFilter {
    fn default() -> Self {
        KindFilter([true; 26])
    }
}

/// The setting key of each kind (`kindToConfigName`; the bundle spells Null's `showNull`).
pub const KIND_SETTINGS: [&str; 26] = [
    "outline.showFiles",
    "outline.showModules",
    "outline.showNamespaces",
    "outline.showPackages",
    "outline.showClasses",
    "outline.showMethods",
    "outline.showProperties",
    "outline.showFields",
    "outline.showConstructors",
    "outline.showEnums",
    "outline.showInterfaces",
    "outline.showFunctions",
    "outline.showVariables",
    "outline.showConstants",
    "outline.showStrings",
    "outline.showNumbers",
    "outline.showBooleans",
    "outline.showArrays",
    "outline.showObjects",
    "outline.showKeys",
    "outline.showNull",
    "outline.showEnumMembers",
    "outline.showStructs",
    "outline.showEvents",
    "outline.showOperators",
    "outline.showTypeParameters",
];

impl KindFilter {
    pub fn from_settings(get: &dyn Fn(&str) -> Option<bool>) -> KindFilter {
        let mut f = KindFilter::default();
        for (i, key) in KIND_SETTINGS.iter().enumerate() {
            f.0[i] = get(key).unwrap_or(true);
        }
        f
    }

    pub fn allows(&self, k: SymbolKind) -> bool {
        self.0[k as usize]
    }
}

/// The problems of a symbol (`OutlineElement.marker`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Problems {
    /// The markers (errors and warnings) that intersect the symbol and that none of its
    /// children claimed. A count of 0 draws the "contains elements with problems" dot.
    pub count: u32,
    /// The worst severity of everything under the symbol, children included.
    pub top: Severity,
}

pub struct Row<'a> {
    /// The symbol's child indices from the root, in the tree as it came (not as sorted).
    pub path: Vec<usize>,
    pub depth: usize,
    pub symbol: &'a Symbol,
    /// The filter's matched chars of the name (byte ranges); none for a deprecated symbol.
    pub name_matches: Vec<Range<usize>>,
    pub problems: Option<Problems>,
}

/// `(count < 10) ? count : "+9"` (`_renderMarkerInfo`).
pub fn problem_badge(count: u32) -> String {
    if count < 10 {
        count.to_string()
    } else {
        "+9".to_string()
    }
}

/// The comparator of the tree (`QAi`): position (start, then end of the range, then name),
/// name (then position) or kind (then name). Names compare with the numeric collator.
pub fn compare(a: &Symbol, b: &Symbol, sort: SortBy) -> Ordering {
    let name = |a: &Symbol, b: &Symbol| nv_workspace::compare_file_names_default(&a.name, &b.name);
    let position = |a: &Symbol, b: &Symbol| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(a.range.end.cmp(&b.range.end))
    };
    match sort {
        SortBy::Position => position(a, b).then_with(|| name(a, b)),
        SortBy::Name => name(a, b).then_with(|| position(a, b)),
        SortBy::Kind => (a.kind as u8).cmp(&(b.kind as u8)).then_with(|| name(a, b)),
    }
}

pub fn sort_children(symbols: &mut [&Symbol], sort: SortBy) {
    symbols.sort_by(|a, b| compare(a, b, sort));
}

/// The path of the symbol around `offset`, innermost last (follow cursor).
pub fn reveal_path(symbols: &[Symbol], offset: usize) -> Vec<usize> {
    nv_syntax::symbol_indices_at(symbols, offset)
}

/// How a filter treats the symbols that do not match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    /// Filter on type: only matches and the parents of matches show.
    Hide,
    /// Highlight only: every symbol shows, matches are marked.
    Highlight,
}

/// The visible rows, depth first. A kind the filter hides takes its children with it (the
/// tree filter returns `Hidden`); a non-empty `filter` shows the symbols whose name
/// matches it (fuzzy) and their parents, every path open.
pub fn rows<'a>(
    symbols: &'a [Symbol],
    sort: SortBy,
    filter: &str,
    collapsed: &HashSet<Vec<usize>>,
    kinds: &KindFilter,
    markers: &dyn Fn(&[usize]) -> Option<Problems>,
) -> Vec<Row<'a>> {
    rows_with(
        symbols,
        sort,
        filter,
        FilterMode::Hide,
        collapsed,
        kinds,
        markers,
    )
}

pub fn rows_with<'a>(
    symbols: &'a [Symbol],
    sort: SortBy,
    filter: &str,
    mode: FilterMode,
    collapsed: &HashSet<Vec<usize>>,
    kinds: &KindFilter,
    markers: &dyn Fn(&[usize]) -> Option<Problems>,
) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    let mut path = Vec::new();
    level(
        symbols, sort, filter, mode, collapsed, kinds, markers, &mut path, &mut out,
    );
    out
}

fn name_matches(filter: &str, name: &str) -> Option<Vec<Range<usize>>> {
    let score = fuzzy_score(
        filter,
        0,
        name,
        0,
        FuzzyOptions {
            first_match_can_be_weak: true,
            boost_full_match: true,
        },
    )?;
    // The scorer counts chars; rows highlight bytes.
    let starts: Vec<usize> = name.char_indices().map(|(i, _)| i).collect();
    Some(
        score
            .matches()
            .into_iter()
            .filter_map(|r| {
                let a = *starts.get(r.start)?;
                let b = starts.get(r.end).copied().unwrap_or(name.len());
                Some(a..b)
            })
            .collect(),
    )
}

/// Whether `s` or something below it matches the filter (and is not hidden by its kind).
fn matches_below(s: &Symbol, filter: &str, kinds: &KindFilter) -> bool {
    kinds.allows(s.kind)
        && (name_matches(filter, &s.name).is_some()
            || s.children.iter().any(|c| matches_below(c, filter, kinds)))
}

#[allow(clippy::too_many_arguments)]
fn level<'a>(
    symbols: &'a [Symbol],
    sort: SortBy,
    filter: &str,
    mode: FilterMode,
    collapsed: &HashSet<Vec<usize>>,
    kinds: &KindFilter,
    markers: &dyn Fn(&[usize]) -> Option<Problems>,
    path: &mut Vec<usize>,
    out: &mut Vec<Row<'a>>,
) {
    let mut order: Vec<usize> = (0..symbols.len()).collect();
    order.sort_by(|&a, &b| compare(&symbols[a], &symbols[b], sort));
    let filtering = !filter.is_empty();
    for i in order {
        let s = &symbols[i];
        if !kinds.allows(s.kind) {
            continue;
        }
        let own = filtering.then(|| name_matches(filter, &s.name)).flatten();
        if filtering
            && mode == FilterMode::Hide
            && own.is_none()
            && !matches_below(s, filter, kinds)
        {
            continue;
        }
        path.push(i);
        out.push(Row {
            path: path.clone(),
            depth: path.len() - 1,
            symbol: s,
            // A deprecated symbol shows no highlight.
            name_matches: if s.deprecated {
                Vec::new()
            } else {
                own.unwrap_or_default()
            },
            problems: markers(path.as_slice()),
        });
        if !s.children.is_empty() && (filtering || !collapsed.contains(path.as_slice())) {
            level(
                &s.children,
                sort,
                filter,
                mode,
                collapsed,
                kinds,
                markers,
                path,
                out,
            );
        }
        path.pop();
    }
}

fn intersects(range: &Range<usize>, r: &Range<usize>) -> bool {
    r.start < range.end && range.start < r.end
        || (r.start == r.end && r.start >= range.start && r.start <= range.end)
        || (range.start == range.end && range.start >= r.start && range.start <= r.end)
}

/// `OutlineModel.updateMarker`: each symbol, depth first, claims the errors and warnings that
/// intersect it and that no earlier symbol claimed; its children then claim theirs out of
/// those. A symbol's count is what is left, its severity covers all it collected. The result
/// is keyed by the symbol's path in the tree as it came.
pub fn problems_by_path(
    symbols: &[Symbol],
    markers: &[(Range<usize>, Severity)],
) -> HashMap<Vec<usize>, Problems> {
    let mut left: Vec<(Range<usize>, Severity)> = markers
        .iter()
        .filter(|(_, sev)| matches!(sev, Severity::Error | Severity::Warning))
        .cloned()
        .collect();
    left.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = HashMap::new();
    if left.is_empty() {
        return out;
    }
    let mut path = Vec::new();
    for (i, s) in symbols.iter().enumerate() {
        path.push(i);
        claim(s, &mut left, &mut path, &mut out);
        path.pop();
    }
    out
}

fn claim(
    s: &Symbol,
    left: &mut Vec<(Range<usize>, Severity)>,
    path: &mut Vec<usize>,
    out: &mut HashMap<Vec<usize>, Problems>,
) {
    // The first marker not before the symbol (by start, then end); on a miss, one back when
    // that one reaches into it. An exact hit starts there (WB 3050506 `_updateMarker`).
    let key = (s.range.start, s.range.end);
    let mut n = left.partition_point(|(r, _)| (r.start, r.end) < key);
    let hit = left.get(n).is_some_and(|(r, _)| (r.start, r.end) == key);
    if !hit && n > 0 && intersects(&s.range, &left[n - 1].0) {
        n -= 1;
    }
    let mut end = n;
    let mut top: Option<Severity> = None;
    while end < left.len() && intersects(&s.range, &left[end].0) {
        top = Some(top.map_or(left[end].1, |t| t.max(left[end].1)));
        end += 1;
    }
    let mut mine: Vec<_> = left.drain(n..end).collect();
    for (i, c) in s.children.iter().enumerate() {
        path.push(i);
        claim(c, &mut mine, path, out);
        path.pop();
    }
    if let Some(top) = top {
        out.insert(
            path.clone(),
            Problems {
                count: mine.len() as u32,
                top,
            },
        );
    }
}
