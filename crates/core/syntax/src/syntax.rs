use crate::{HighlightId, Language, input_edits};
use nv_text::{ChangeSet, Rope};
use std::{
    collections::BTreeSet,
    ops::{ControlFlow, Range},
    sync::Arc,
    time::{Duration, Instant},
};
use tree_sitter::{Node, ParseOptions, ParseState, Parser, QueryCursor, StreamingIterator, Tree};

/// Parsing is synchronous in v1 (a later plan moves it to a background executor), so files
/// above this size get no syntax tree.
pub const MAX_PARSE_BYTES: usize = 8 * 1024 * 1024;
/// A parse that runs longer than this is abandoned and highlighting is disabled until an
/// edit retries it: the next edit after the first timeout, then after 2, 4, … 64 edits while
/// parses keep timing out, so a file that is simply too slow does not stall every keystroke.
pub const PARSE_TIMEOUT: Duration = Duration::from_millis(500);

/// Cap on the exponent of the timeout retry back-off (64 edits).
const MAX_RETRY_SHIFT: u32 = 6;
/// `highlights` only looks at this many bytes of the requested range.
pub const MAX_HIGHLIGHT_RANGE: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisabledReason {
    TooLarge,
    Timeout,
    Query(String),
    Grammar(String),
}

/// One buffer's syntax tree. Edits are recorded with [`SyntaxState::edit`]; the tree is
/// reparsed lazily on the next [`SyntaxState::tree`] or [`SyntaxState::highlights`].
pub struct SyntaxState {
    language: Arc<Language>,
    parser: Parser,
    tree: Option<Tree>,
    rope: Rope,
    dirty: bool,
    disabled: Option<DisabledReason>,
    parse_timeout: Duration,
    /// Consecutive parses that timed out (reset by a parse that finishes).
    timeouts: u32,
    /// Edits since the last timeout.
    edits_since_timeout: u32,
}

impl SyntaxState {
    pub fn new(language: Arc<Language>, rope: &Rope) -> Self {
        Self::with_parse_timeout(language, rope, PARSE_TIMEOUT)
    }

    /// Like [`SyntaxState::new`] with a parse time limit other than [`PARSE_TIMEOUT`].
    pub fn with_parse_timeout(language: Arc<Language>, rope: &Rope, timeout: Duration) -> Self {
        let mut parser = Parser::new();
        let disabled = match parser.set_language(&language.ts_language()) {
            Ok(()) => None,
            Err(e) => Some(DisabledReason::Grammar(e.to_string())),
        };
        let mut s = Self {
            language,
            parser,
            tree: None,
            rope: rope.clone(),
            dirty: true,
            disabled,
            parse_timeout: timeout,
            timeouts: 0,
            edits_since_timeout: 0,
        };
        if s.disabled.is_none()
            && let Err(e) = s.language.highlight_query()
        {
            s.disabled = Some(DisabledReason::Query(e.to_string()));
        }
        s.reparse();
        s
    }

    /// Time limit for later parses.
    pub fn set_parse_timeout(&mut self, timeout: Duration) {
        self.parse_timeout = timeout;
    }

    pub fn language(&self) -> &Arc<Language> {
        &self.language
    }

    /// The text the tree describes (after the last recorded edit).
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn disabled(&self) -> Option<&DisabledReason> {
        self.disabled.as_ref()
    }

    /// Record a change. `text_after` is the text after `changes` was applied to the text this
    /// state last saw.
    pub fn edit(&mut self, changes: &ChangeSet, text_after: &Rope) {
        if changes.len_before() != self.rope.len_bytes() {
            tracing::warn!("syntax edit does not match the tracked text; reparsing from scratch");
            self.tree = None;
        } else if let Some(tree) = &mut self.tree {
            for e in input_edits(&self.rope, changes, text_after) {
                tree.edit(&e);
            }
        }
        self.rope = text_after.clone();
        self.dirty = true;
        if self.disabled == Some(DisabledReason::Timeout) {
            self.edits_since_timeout += 1;
            let wait = 1 << self.timeouts.saturating_sub(1).min(MAX_RETRY_SHIFT);
            if self.edits_since_timeout >= wait {
                self.disabled = None;
            }
        }
    }

    /// The current tree, reparsing first if edits are pending. `None` when disabled.
    pub fn tree(&mut self) -> Option<&Tree> {
        if self.dirty {
            self.reparse();
        }
        self.tree.as_ref()
    }

    fn reparse(&mut self) {
        self.dirty = false;
        if matches!(
            self.disabled,
            Some(DisabledReason::Grammar(_) | DisabledReason::Query(_) | DisabledReason::Timeout)
        ) {
            return;
        }
        if self.rope.len_bytes() > MAX_PARSE_BYTES {
            self.disabled = Some(DisabledReason::TooLarge);
            self.tree = None;
            return;
        }
        self.disabled = None;
        // A timeout past the clock's range means no deadline.
        let deadline = Instant::now().checked_add(self.parse_timeout);
        let mut on_progress = |_: &ParseState| {
            if deadline.is_some_and(|d| Instant::now() > d) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let rope = &self.rope;
        // Raw chunks, never clipped: tree-sitter may resume between `\r` and `\n`.
        let mut input = |byte: usize, _: tree_sitter::Point| rope.bytes_from(byte);
        let tree = self.parser.parse_with_options(
            &mut input,
            self.tree.as_ref(),
            Some(ParseOptions::new().progress_callback(&mut on_progress)),
        );
        match tree {
            Some(t) => {
                self.tree = Some(t);
                self.timeouts = 0;
            }
            None => {
                tracing::warn!(
                    lang = self.language.config.id,
                    "parse timed out; syntax off"
                );
                self.parser.reset();
                self.tree = None;
                self.disabled = Some(DisabledReason::Timeout);
                self.timeouts = self.timeouts.saturating_add(1);
                self.edits_since_timeout = 0;
            }
        }
    }

    /// Non-overlapping highlight spans inside `byte_range`, sorted by start. Nested captures
    /// win over enclosing ones; for identical ranges the earliest query pattern wins
    /// (tree-sitter-highlight's rule).
    pub fn highlights(&mut self, byte_range: Range<usize>) -> Vec<(Range<usize>, HighlightId)> {
        let len = self.rope.len_bytes();
        let start = byte_range.start.min(len);
        let end = byte_range
            .end
            .min(len)
            .min(start.saturating_add(MAX_HIGHLIGHT_RANGE));
        if start >= end || self.tree().is_none() {
            return Vec::new();
        }
        let (Some(tree), Ok(hq)) = (self.tree.as_ref(), self.language.highlight_query()) else {
            return Vec::new();
        };
        let rope = &self.rope;
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(start..end);
        let mut captures = cursor.captures(&hq.query, tree.root_node(), |node: Node| {
            rope.byte_chunks(node.byte_range())
        });
        let mut found: Vec<(usize, usize, usize, HighlightId)> = Vec::new();
        while let Some((m, ix)) = captures.next() {
            let cap = m.captures()[*ix];
            let Some(Some(id)) = hq.capture_ids.get(cap.index as usize) else {
                continue;
            };
            let r = cap.node.byte_range();
            let (s, e) = (r.start.max(start), r.end.min(end));
            if s < e {
                found.push((s, e, m.pattern_index, *id));
            }
        }
        paint(found)
    }
}

/// Resolve overlapping captures by painting: widest first, and for equal spans the highest
/// pattern index first, so narrower and earlier patterns overwrite. Swept over the span
/// boundaries (between two, the capture painted last wins), not byte by byte.
fn paint(mut found: Vec<(usize, usize, usize, HighlightId)>) -> Vec<(Range<usize>, HighlightId)> {
    found.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)).then(b.2.cmp(&a.2)));
    // (offset, starts, paint order)
    let mut bounds: Vec<(usize, bool, usize)> = Vec::with_capacity(found.len() * 2);
    for (order, &(s, e, _, _)) in found.iter().enumerate() {
        bounds.push((s, true, order));
        bounds.push((e, false, order));
    }
    bounds.sort_unstable_by_key(|&(at, _, _)| at);
    let mut active = BTreeSet::new();
    let mut out: Vec<(Range<usize>, HighlightId)> = Vec::new();
    let mut i = 0;
    while i < bounds.len() {
        let at = bounds[i].0;
        while let Some(&(_, starts, order)) = bounds.get(i).filter(|b| b.0 == at) {
            if starts {
                active.insert(order);
            } else {
                active.remove(&order);
            }
            i += 1;
        }
        let (Some(&(next, _, _)), Some(&top)) = (bounds.get(i), active.last()) else {
            continue;
        };
        let id = found[top].3;
        match out.last_mut() {
            Some((r, last)) if *last == id && r.end == at => r.end = next,
            _ => out.push((at..next, id)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The per-byte painter `paint` replaced: the oracle.
    fn paint_cells(
        range: Range<usize>,
        mut found: Vec<(usize, usize, usize, HighlightId)>,
    ) -> Vec<(Range<usize>, HighlightId)> {
        found.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)).then(b.2.cmp(&a.2)));
        let mut cells: Vec<Option<HighlightId>> = vec![None; range.len()];
        for (s, e, _, id) in found {
            cells[s - range.start..e - range.start].fill(Some(id));
        }
        let mut out: Vec<(Range<usize>, HighlightId)> = Vec::new();
        for (i, cell) in cells.into_iter().enumerate() {
            let at = range.start + i;
            match (cell, out.last_mut()) {
                (Some(id), Some((r, last))) if *last == id && r.end == at => r.end = at + 1,
                (Some(id), _) => out.push((at..at + 1, id)),
                (None, _) => {}
            }
        }
        out
    }

    proptest! {
        #[test]
        fn the_sweep_paints_like_the_cells(
            spans in prop::collection::vec((0usize..40, 1usize..20, 0usize..4, 0u16..3), 0..30)
        ) {
            let range = 10..70;
            let found: Vec<_> = spans
                .into_iter()
                .map(|(s, len, pattern, id)| {
                    let s = s + range.start;
                    (s, (s + len).min(range.end), pattern, HighlightId(id))
                })
                .collect();
            prop_assert_eq!(paint(found.clone()), paint_cells(range, found));
        }
    }
}
