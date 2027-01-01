//! Sticky scroll: the scope tree of a document, the lines of it that stick to the top of the
//! viewport and how far the last one is pushed up by the scope below it (VS Code's `IHe` model
//! chain, `wHe` candidates and `pk.findScrollWidgetState`). Rows are 0-based buffer rows; the
//! reference counts 1-based lines, and each conversion is spelled out where it happens.
use crate::Editor;
use crate::folding::{FoldRange, fold_language, indentation_ranges};
use nv_settings::StickyModel;
use nv_syntax::Symbol;
use nv_text::Rope;
use std::ops::Range;
use std::sync::Arc;

/// A scope. It is a candidate for sticking when `last > start`; `last` is the scope's last row
/// (the row before its closing one in an outline symbol, whose reference range ends on the
/// closing line; the region's own last row for fold and indentation ranges).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickyNode {
    pub start: u32,
    pub last: u32,
    pub children: Vec<StickyNode>,
}

/// `_comparator`: by start, then the longer one first.
fn by_range(a: &StickyNode, b: &StickyNode) -> std::cmp::Ordering {
    a.start.cmp(&b.start).then(b.last.cmp(&a.last))
}

/// Outline symbols to nodes (`Iht._stickyModelFromOutlineModel`): the top-level symbols sorted
/// by their ranges, each a node `(selection row, last = end row - 1)`; a symbol's children are
/// its child symbols that are not one-liners (selection row == end row), sorted; one that
/// starts on its parent's selection row is replaced by its own children.
pub fn nodes_from_symbols(rope: &Rope, symbols: &[Symbol]) -> Vec<StickyNode> {
    let row = |offset: usize| rope.byte_to_line(offset.min(rope.len_bytes())) as u32;
    let sel = |s: &Symbol| row(s.selection_range.start);
    let end = |s: &Symbol| row(s.range.end);
    fn element(
        s: &Symbol,
        t: u32,
        sel: &dyn Fn(&Symbol) -> u32,
        end: &dyn Fn(&Symbol) -> u32,
    ) -> StickyNode {
        let mut children = Vec::new();
        for c in &s.children {
            if sel(c) != end(c) {
                if sel(c) != t {
                    children.push(element(c, sel(c), sel, end));
                } else {
                    for g in &c.children {
                        children.push(element(g, sel(c), sel, end));
                    }
                }
            }
        }
        children.sort_by(by_range);
        StickyNode {
            start: sel(s),
            last: end(s).saturating_sub(1),
            children,
        }
    }
    let mut top: Vec<&Symbol> = symbols.iter().collect();
    top.sort_by(|a, b| {
        row(a.range.start)
            .cmp(&row(b.range.start))
            .then(end(b).cmp(&end(a)))
    });
    top.into_iter()
        .map(|s| element(s, sel(s), &sel, &end))
        .collect()
}

/// Folding or indentation ranges to nodes (`U4t._fromFoldingRegions`): a region nests under
/// the region that contains it, and its `last` is its end row.
pub fn nodes_from_ranges(ranges: &[FoldRange]) -> Vec<StickyNode> {
    let mut sorted: Vec<&FoldRange> = ranges.iter().filter(|r| r.end >= r.start).collect();
    sorted.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut roots = Vec::new();
    let mut stack: Vec<StickyNode> = Vec::new();
    fn attach(done: StickyNode, stack: &mut [StickyNode], roots: &mut Vec<StickyNode>) {
        match stack.last_mut() {
            Some(parent) => parent.children.push(done),
            None => roots.push(done),
        }
    }
    for r in sorted {
        while let Some(top) = stack.last() {
            if top.start <= r.start && r.end <= top.last {
                break;
            }
            let done = stack.pop().expect("a last element");
            attach(done, &mut stack, &mut roots);
        }
        stack.push(StickyNode {
            start: r.start,
            last: r.end,
            children: Vec::new(),
        });
    }
    while let Some(done) = stack.pop() {
        attach(done, &mut stack, &mut roots);
    }
    roots
}

/// A scope that may stick: `top` is the summed height of the candidate scopes around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StickyCandidate {
    pub start: u32,
    pub last: u32,
    pub top: f32,
    pub height: f32,
}

/// The candidates among `roots` for a viewport showing buffer rows `visible`
/// (`getCandidateStickyLinesIntersecting`): scopes more than two rows long that intersect the
/// viewport, nested ones after their parent, minus those inside a hidden range. `line_count`
/// is the number of buffer rows: the reference needs the scope's range `(start, closing row)`
/// to be a valid range of the text.
pub fn candidates(
    roots: &[StickyNode],
    visible: Range<u32>,
    line_count: u32,
    hidden: &[Range<u32>],
) -> Vec<StickyCandidate> {
    // The reference's 1-based lines.
    let (first, last) = (i64::from(visible.start) + 1, i64::from(visible.end));
    let mut out = Vec::new();
    walk(roots, (first, last), line_count, 0.0, -1, &mut out);
    // The hidden ranges are sorted and apart: the last one starting at or before the
    // candidate is the only one that can hold it.
    out.retain(|c| {
        let at = hidden.partition_point(|h| h.start <= c.start);
        !(at > 0 && c.last <= hidden[at - 1].end)
    });
    out
}

fn walk(
    children: &[StickyNode],
    visible: (i64, i64),
    line_count: u32,
    top: f32,
    previous: i64,
    out: &mut Vec<StickyCandidate>,
) {
    if children.is_empty() {
        return;
    }
    // `updateIndex(binarySearch(..))`: the child at the line, else the last one before it.
    let index = |line: i64| {
        let at = children.partition_point(|c| i64::from(c.start) + 1 < line);
        if children
            .get(at)
            .is_some_and(|c| i64::from(c.start) + 1 == line)
        {
            at
        } else {
            at.saturating_sub(1)
        }
    };
    let (from, to) = (index(visible.0), index(visible.1));
    let mut previous = previous;
    for child in children.iter().take(to + 1).skip(from) {
        // The reference's range of a scope is (v, b): `b` is the line after its last one.
        let (v, b) = (i64::from(child.start) + 1, i64::from(child.last) + 2);
        if b > v + 1
            && visible.0 <= b + 1
            && v - 1 <= visible.1
            && v != previous
            && b <= i64::from(line_count)
        {
            previous = v;
            out.push(StickyCandidate {
                start: child.start,
                last: child.last,
                top,
                height: 1.0,
            });
            walk(&child.children, visible, line_count, top + 1.0, v, out);
        }
    }
}

/// The lines that stick and the offset of the last one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StickyState {
    pub start_rows: Vec<u32>,
    /// `last + 1`: the closing row, for shift-click.
    pub end_rows: Vec<u32>,
    /// Rows, at most 0: how far the last line is pushed up by the scope after it.
    pub last_line_relative_position: f32,
}

/// `findScrollWidgetState` on layout rows: `line_top(row)` and `line_bottom(row)` are the
/// layout rows where a buffer row starts and ends, `scroll` is the viewport top.
pub fn stuck(
    candidates: &[StickyCandidate],
    limit: usize,
    scroll: f32,
    line_top: &dyn Fn(u32) -> f32,
    line_bottom: &dyn Fn(u32) -> f32,
) -> StickyState {
    let mut state = StickyState::default();
    for c in candidates {
        let bottom_of_candidate = c.top + c.height;
        let v = line_top(c.start) - scroll;
        let b = line_bottom(c.last) - scroll;
        if c.top > v && c.top <= b {
            state.start_rows.push(c.start);
            state.end_rows.push(c.last + 1);
            if bottom_of_candidate > b {
                state.last_line_relative_position = b - bottom_of_candidate;
            }
        }
        if state.start_rows.len() == limit {
            break;
        }
    }
    state
}

/// `min(round(viewport rows / 4), maxLineCount)`, rounding halves up like `Math.round`.
pub fn max_sticky_lines(viewport_rows: f32, max_line_count: u32) -> usize {
    let quarter = (viewport_rows * 0.25 + 0.5).floor().max(0.0) as usize;
    quarter.min(max_line_count as usize)
}

impl Editor {
    /// The scope tree for `kind`, with VS Code's fall-through (outline, then the folding
    /// provider's ranges, then indentation), cached per buffer version and per kind.
    pub fn sticky_model(&mut self, kind: StickyModel) -> Arc<Vec<StickyNode>> {
        let version = self.version();
        if let Some((_, _, nodes)) = self
            .sticky_models
            .iter()
            .find(|(k, v, _)| *k == kind && *v == version)
        {
            return nodes.clone();
        }
        // The outline of a big text is on its way: the last scopes stand until it is here.
        if kind == StickyModel::Outline && !self.refresh_document_symbols() {
            let last = self.sticky_models.iter().find(|(k, _, _)| *k == kind);
            return last.map_or_else(Default::default, |(_, _, nodes)| nodes.clone());
        }
        let nodes = Arc::new(self.build_sticky_model(kind));
        self.sticky_builds += 1;
        self.sticky_models.retain(|(k, _, _)| *k != kind);
        self.sticky_models.push((kind, version, nodes.clone()));
        nodes
    }

    fn build_sticky_model(&mut self, kind: StickyModel) -> Vec<StickyNode> {
        let rope = self.rope();
        if kind == StickyModel::Outline {
            let symbols = self.document_symbols();
            if !symbols.is_empty() {
                return nodes_from_symbols(&rope, symbols);
            }
        }
        if kind != StickyModel::Indentation {
            let version = self.version();
            if let Some((_, ranges)) = self.provider_ranges.as_ref().filter(|(v, _)| *v == version)
            {
                return nodes_from_ranges(ranges);
            }
        }
        let ranges = indentation_ranges(
            &rope,
            self.options.tab_size,
            fold_language(self.language.id),
            self.fold_options.maximum_regions as usize,
        );
        nodes_from_ranges(&ranges)
    }

    /// Drop the scope trees: the next ask builds them again.
    pub(crate) fn invalidate_sticky_models(&mut self) {
        self.sticky_models.clear();
        self.sticky_epoch += 1;
    }

    /// Puts back the scope trees of the syntax tree before this one, for
    /// [`Editor::sticky_state_stale`] only: no buffer has the version they get.
    pub(crate) fn keep_old_sticky_models(
        &mut self,
        models: Vec<(StickyModel, u64, Arc<Vec<StickyNode>>)>,
    ) {
        self.sticky_models = models
            .into_iter()
            .map(|(kind, _, nodes)| (kind, u64::MAX, nodes))
            .collect();
    }

    /// Changes whenever the scope trees were dropped, besides the text's version: with the
    /// scroll position and viewport, what the stuck lines depend on.
    pub fn sticky_epoch(&self) -> u64 {
        self.sticky_epoch
    }

    /// How many times [`Editor::sticky_model`] built a tree.
    pub fn sticky_model_builds(&self) -> u64 {
        self.sticky_builds
    }

    /// The stuck lines for the current scroll position and viewport.
    pub fn sticky_state(&mut self, kind: StickyModel, max_line_count: u32) -> StickyState {
        if self.large_file {
            return StickyState::default();
        }
        let model = self.sticky_model(kind);
        self.sticky_state_of(&model, max_line_count)
    }

    /// [`Editor::sticky_state`] over the last tree built for `kind`, however old (a view
    /// rebuilds 50 ms after a change, as VS Code does); one is built when there is none.
    pub fn sticky_state_stale(&mut self, kind: StickyModel, max_line_count: u32) -> StickyState {
        if self.large_file {
            return StickyState::default();
        }
        let last = self
            .sticky_models
            .iter()
            .find(|(k, _, _)| *k == kind)
            .map(|(_, _, nodes)| nodes.clone());
        let model = match last {
            Some(model) => model,
            None => self.sticky_model(kind),
        };
        self.sticky_state_of(&model, max_line_count)
    }

    fn sticky_state_of(&mut self, model: &[StickyNode], max_line_count: u32) -> StickyState {
        let extent = self.viewport_extent();
        let scroll = self.scroll_row();
        let rope = self.rope();
        let first = self.row_at_layout(scroll);
        let last = self.row_at_layout((scroll + extent - 0.001).max(scroll));
        let visible = self.display_map.buffer_row_of(&rope, first)
            ..self.display_map.buffer_row_of(&rope, last) + 1;
        let hidden = self.display_map.hidden().to_vec();
        let cands = candidates(model, visible, rope.len_lines() as u32, &hidden);
        let limit = max_sticky_lines(extent, max_line_count);
        stuck(&cands, limit, scroll, &|r| self.line_top(r), &|r| {
            self.line_bottom(r)
        })
    }

    /// A click on the fold icon of a sticky line (`_toggleFoldingRegionForLine`): flip the
    /// region that starts at `start`, then scroll so the header (collapsed: the last visible
    /// row of the region) sits at the line's own slot, `index` lines below the top, plus a
    /// pixel. False when no region starts there.
    pub fn sticky_fold_click(&mut self, start: u32, index: usize, line_height: f32) -> bool {
        let Some(i) = self.folding.regions().iter().position(|r| r.start == start) else {
            return false;
        };
        self.fold_toggle(&[i]);
        let region = &self.folding.regions()[i];
        let target = if region.collapsed {
            region.end
        } else {
            region.start
        };
        let rope = self.rope();
        // A hidden row maps to the visible row before it, as a view line does.
        let span = self.display_map.row_span_of(&rope, target);
        let display_row = if span.is_empty() {
            span.start.saturating_sub(1)
        } else {
            span.start
        };
        let top = self.layout_row(display_row) * line_height;
        self.set_scroll_row((top - line_height * index as f32 + 1.0) / line_height);
        true
    }

    /// The layout row where buffer row `buffer_row` starts (zones included).
    pub fn line_top(&self, buffer_row: u32) -> f32 {
        let span = self.display_map.row_span_of(&self.rope(), buffer_row);
        self.layout_row(span.start)
    }

    /// The layout row after buffer row `buffer_row`'s last display row; a hidden row has no
    /// height, so it is where it would start.
    pub fn line_bottom(&self, buffer_row: u32) -> f32 {
        let span = self.display_map.row_span_of(&self.rope(), buffer_row);
        if span.is_empty() {
            self.layout_row(span.start)
        } else {
            self.layout_row(span.end - 1) + 1.0
        }
    }
}
