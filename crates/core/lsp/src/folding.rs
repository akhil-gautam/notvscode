//! Folding ranges (LSP `textDocument/foldingRange`): a reply turned into the ranges the
//! editor merges with its indentation ones (VS Code's `SyntaxRangeProvider`).
use serde_json::Value;

/// `editor.foldingMaximumRegions` default, and the `rangeLimit` the client advertises is
/// fixed at this too.
pub const MAX_FOLDING_REGIONS: usize = 5000;
/// The most ranges one reply may hand to the editor (`foldingMaximumRegions` upper bound).
pub const HARD_LIMIT: usize = 65_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Comment,
    Imports,
    Region,
}

/// Lines are 0-based, `end_line` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub start_line: u32,
    pub end_line: u32,
    pub kind: Option<Kind>,
}

fn kind_of(v: Option<&Value>) -> Option<Kind> {
    match v?.as_str()? {
        "comment" => Some(Kind::Comment),
        "imports" => Some(Kind::Imports),
        "region" => Some(Kind::Region),
        _ => None,
    }
}

/// The valid ranges of a reply of any shape: `start < end < line_count`, sorted by start,
/// and for one start only the first the server sent (`V2i`). Ranges that overlap without
/// nesting are left to the editor's merge, which drops them. One pass, one allocation.
pub fn ranges_from_response(v: &Value, line_count: usize) -> Vec<FoldRange> {
    let Value::Array(items) = v else {
        return Vec::new();
    };
    let mut out: Vec<FoldRange> = Vec::with_capacity(items.len().min(HARD_LIMIT));
    for item in items {
        let line = |k: &str| item.get(k).and_then(Value::as_u64);
        let (Some(start), Some(end)) = (line("startLine"), line("endLine")) else {
            continue;
        };
        if start >= end || end >= line_count as u64 || start > u32::MAX as u64 {
            continue;
        }
        out.push(FoldRange {
            start_line: start as u32,
            end_line: end as u32,
            kind: kind_of(item.get("kind")),
        });
    }
    // Stable: for one start the server's order decides, the first is kept.
    out.sort_by_key(|r| r.start_line);
    out.dedup_by_key(|r| r.start_line);
    out.truncate(HARD_LIMIT);
    out
}
