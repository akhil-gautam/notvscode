use crate::budget::{Account, TREE_BYTES_PER_TEXT_BYTE, rebalance, set_hook};
use crate::{HighlightId, Language, background, input_edits};
use nv_text::{ChangeSet, Rope};
use std::{
    collections::BTreeSet,
    ops::{ControlFlow, Range},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use tree_sitter::{
    InputEdit, Node, ParseOptions, ParseState, Parser, QueryCursor, StreamingIterator, Tree,
};

/// Files above this size get no syntax tree.
pub const MAX_PARSE_BYTES: usize = 2 * 1024 * 1024;
/// Texts of at least this many bytes parse on a background thread; smaller ones parse in
/// place (with [`PARSE_TIMEOUT`]). A first guess that the perf harness (7E) tunes.
pub const SYNC_PARSE_MAX_BYTES: usize = 1024 * 1024;
/// A background parse that runs longer than this is abandoned like a timed-out sync one.
pub const ASYNC_PARSE_TIMEOUT: Duration = Duration::from_secs(10);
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
/// reparsed lazily on the next [`SyntaxState::tree`] or [`SyntaxState::highlights`]. A text
/// of [`SYNC_PARSE_MAX_BYTES`] or more is parsed by a background job: until it returns, the
/// last tree (edited to follow the text, so its nodes shift with it) keeps highlighting.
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
    sync_max_bytes: usize,
    async_timeout: Duration,
    /// The running parse job (at most one) and the edits that arrived since it started: they
    /// are replayed on its tree when it returns.
    job: Option<background::Job>,
    pending_edits: Vec<InputEdit>,
    parses_started: u64,
    job_delay: Duration,
    /// Bumped whenever a background parse's outcome is taken in, whoever calls `poll`: an
    /// owner compares it with the one it last saw ([`SyntaxState::generation`]).
    generation: u64,
    /// This document's tree as the shared budget sees it.
    account: Arc<Account>,
    /// The budget dropped the tree; it parses again when the document is shown.
    evicted: bool,
}

impl Drop for SyntaxState {
    fn drop(&mut self) {
        self.cancel_job();
        // A big tree is freed on the drop thread, not here on the UI thread.
        if let Some(tree) = self.tree.take() {
            background::discard_tree(tree, self.rope.len_bytes());
        }
    }
}

impl SyntaxState {
    pub fn new(language: Arc<Language>, rope: &Rope) -> Self {
        Self::with_parse_timeout(language, rope, PARSE_TIMEOUT)
    }

    /// Like [`SyntaxState::new`] with a parse time limit other than [`PARSE_TIMEOUT`].
    pub fn with_parse_timeout(language: Arc<Language>, rope: &Rope, timeout: Duration) -> Self {
        Self::build(
            language,
            rope,
            timeout,
            SYNC_PARSE_MAX_BYTES,
            Duration::ZERO,
        )
    }

    /// Like [`SyntaxState::new`], parsing texts of `sync_max_bytes` or more in the
    /// background from the first parse on (and `job_delay` for each job, in tests).
    pub fn with_sync_limit(
        language: Arc<Language>,
        rope: &Rope,
        sync_max_bytes: usize,
        job_delay: Duration,
    ) -> Self {
        Self::build(language, rope, PARSE_TIMEOUT, sync_max_bytes, job_delay)
    }

    fn build(
        language: Arc<Language>,
        rope: &Rope,
        timeout: Duration,
        sync_max_bytes: usize,
        job_delay: Duration,
    ) -> Self {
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
            sync_max_bytes,
            async_timeout: ASYNC_PARSE_TIMEOUT,
            job: None,
            pending_edits: Vec::new(),
            parses_started: 0,
            job_delay,
            generation: 0,
            account: Account::register(),
            evicted: false,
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

    /// Texts of at least this many bytes parse in the background.
    pub fn set_sync_parse_max_bytes(&mut self, bytes: usize) {
        self.sync_max_bytes = bytes;
    }

    pub fn set_async_parse_timeout(&mut self, timeout: Duration) {
        self.async_timeout = timeout;
    }

    /// Tests: each job sleeps this long (until it is cancelled) before it parses.
    #[doc(hidden)]
    pub fn set_job_delay(&mut self, delay: Duration) {
        self.job_delay = delay;
    }

    /// A parse job is running.
    pub fn is_parsing(&self) -> bool {
        self.job.is_some()
    }

    /// The tree lags the text: edits are waiting for a job, or a job is running.
    pub fn is_stale(&self) -> bool {
        self.dirty || self.job.is_some()
    }

    /// How many background parse outcomes (a new tree, or none after a failure) were taken in.
    /// [`SyntaxState::poll`] reports a change to whoever polls first; this lets every owner
    /// see it.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Gives the state a generation no state ever had: owners that followed another state
    /// see a change at once (a state that replaces one in a shared slot).
    pub fn renew_generation(&mut self) {
        self.generation = background::next_stamp();
    }

    /// Background jobs started so far (tests).
    pub fn parses_started(&self) -> u64 {
        self.parses_started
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
        // A job the worker has not started parses text that is already gone: replace it with
        // one for the newest text instead of parsing twice.
        if self.job.as_ref().is_some_and(|j| !j.started()) {
            self.cancel_job();
        }
        if changes.len_before() != self.rope.len_bytes() {
            tracing::warn!("syntax edit does not match the tracked text; reparsing from scratch");
            self.set_tree(None);
            // What a running job returns describes text that is gone: its result is dropped
            // (cancelled and forgotten), and the next parse starts from nothing.
            self.cancel_job();
        } else if self.tree.is_some() || self.job.is_some() {
            let edits = input_edits(&self.rope, changes, text_after);
            if let Some(tree) = &mut self.tree {
                for e in &edits {
                    tree.edit(e);
                }
            }
            if self.job.is_some() {
                self.pending_edits.extend(edits);
            }
        }
        self.rope = text_after.clone();
        if self.tree.is_some() {
            self.account.bytes.store(
                self.rope.len_bytes() * TREE_BYTES_PER_TEXT_BYTE,
                Ordering::SeqCst,
            );
        }
        // An evicted tree is parsed again when the document is shown, from the text then.
        self.dirty = !self.evicted;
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
        self.poll();
        // Asked for outright: parse it again.
        if self.evicted {
            self.evicted = false;
            self.dirty = true;
        }
        if self.dirty {
            self.reparse();
        }
        self.tree.as_ref()
    }

    /// Byte ranges of literal nodes (strings, comments, regexes, char literals, XML
    /// comments/attributes) overlapping `range`, in order. Uses `goto_first_child_for_byte`
    /// and prunes siblings past `range.end`, so cost is O(log N + k) rather than a whole-tree
    /// walk (R4).
    pub fn literal_ranges_in(&mut self, range: Range<usize>) -> Vec<Range<usize>> {
        if range.is_empty() {
            return Vec::new();
        }
        let Some(tree) = self.tree() else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        let mut cursor = tree.walk();
        let root = cursor.node();
        if root.end_byte() <= range.start || root.start_byte() >= range.end {
            return ranges;
        }
        loop {
            let node = cursor.node();
            if node.start_byte() < range.end && node.end_byte() > range.start {
                if crate::brackets::is_literal_kind(node.kind()) {
                    ranges.push(node.start_byte()..node.end_byte());
                } else if cursor.goto_first_child_for_byte(range.start).is_some() {
                    continue;
                }
            }
            loop {
                if cursor.goto_next_sibling() && cursor.node().start_byte() < range.end {
                    break;
                }
                if !cursor.goto_parent() {
                    return ranges;
                }
            }
        }
    }

    /// Installs a finished job's tree (with the edits that arrived meanwhile applied to it)
    /// and starts the one catch-up job those edits need. True when the tree changed.
    /// [`SyntaxState::tree`] and [`SyntaxState::highlights`] call it first. For a text that
    /// parses in the background it also starts the job a pending edit is waiting for, so the
    /// owner's polling is enough to get a stale tree replaced.
    pub fn poll(&mut self) -> bool {
        let mut changed = self.apply_pending_eviction();
        if let Some(job) = &self.job {
            let result = match job.rx.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            };
            self.finish_job(result);
            changed = true;
        }
        if self.job.is_none() && self.dirty && !self.evicted && self.parses_in_background() {
            self.reparse();
        }
        changed
    }

    /// Whether the current text is parsed by a job: at least [`SyntaxState::set_sync_parse_max_bytes`]
    /// bytes and no more than [`MAX_PARSE_BYTES`].
    pub fn parses_in_background(&self) -> bool {
        (self.sync_max_bytes..=MAX_PARSE_BYTES).contains(&self.rope.len_bytes())
    }

    /// Block up to `timeout` for the running job and every catch-up job; true when idle
    /// (tests, benches).
    pub fn wait_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        loop {
            self.poll();
            if self.job.is_none() && self.dirty {
                self.reparse();
            }
            let Some(job) = &self.job else {
                return !self.dirty;
            };
            let wait = deadline.map_or(Duration::MAX, |d| {
                d.saturating_duration_since(Instant::now())
            });
            match job.rx.recv_timeout(wait) {
                Ok(result) => self.finish_job(result),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => self.finish_job(None),
            }
        }
    }

    fn cancel_job(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
        self.pending_edits.clear();
    }

    fn finish_job(&mut self, result: Option<Tree>) {
        self.job = None;
        self.generation = background::next_stamp();
        match result {
            Some(mut tree) => {
                for e in self.pending_edits.drain(..) {
                    tree.edit(&e);
                }
                self.set_tree(Some(tree));
                self.timeouts = 0;
                // Edits that arrived during the job are in `dirty`: one catch-up job.
                if self.dirty {
                    self.reparse();
                }
            }
            None => {
                tracing::warn!(
                    lang = self.language.config.id,
                    "background parse failed; syntax off"
                );
                self.pending_edits.clear();
                self.set_tree(None);
                self.dirty = false;
                self.disabled = Some(DisabledReason::Timeout);
                self.timeouts = self.timeouts.saturating_add(1);
                self.edits_since_timeout = 0;
            }
        }
    }

    /// Installs `tree`; the old one is freed on the drop thread when it is big.
    fn set_tree(&mut self, tree: Option<Tree>) {
        let bytes = if tree.is_some() {
            self.rope.len_bytes() * TREE_BYTES_PER_TEXT_BYTE
        } else {
            0
        };
        if let Some(old) = std::mem::replace(&mut self.tree, tree) {
            background::discard_tree(old, self.rope.len_bytes());
        }
        self.account.bytes.store(bytes, Ordering::SeqCst);
        if bytes > 0 {
            // This state just asked for its tree (or finished parsing it): it keeps it.
            self.account.evict.store(false, Ordering::SeqCst);
            rebalance(&self.account);
        }
    }

    /// A view of the document paints now, in the window whose frame clock is `slot`: it counts
    /// as visible for this frame and the next of that window,
    /// its parse goes first and its tree is kept. Cheap (an atomic store), so every view calls
    /// it every frame. True when the tree was dropped and is wanted again: the view polls and
    /// repaints.
    pub fn mark_painted(&mut self, slot: u8) -> bool {
        self.account.mark_painted(slot);
        self.account.evict.store(false, Ordering::SeqCst);
        if self.evicted {
            self.evicted = false;
            self.dirty = true;
            return true;
        }
        false
    }

    /// Calls `hook` when the budget flags this document: the owner drops the tree then, with
    /// [`SyntaxState::apply_pending_eviction`], instead of waiting to be polled.
    pub fn set_evict_hook(&self, hook: std::rc::Rc<dyn Fn()>) {
        set_hook(&self.account, hook);
    }

    /// Tests: the budget drops this tree as if it were hidden and over budget.
    #[doc(hidden)]
    pub fn evict_now(&mut self) -> bool {
        self.account.evict.store(true, Ordering::SeqCst);
        self.apply_pending_eviction()
    }

    /// The budget dropped this document's tree (it parses again when shown).
    pub fn is_evicted(&self) -> bool {
        self.evicted
    }

    /// The estimated size of the tree held now.
    pub fn tree_bytes(&self) -> usize {
        self.account.bytes.load(Ordering::SeqCst)
    }

    /// Drops the tree if the budget asked for it. A visible document keeps it.
    pub fn apply_pending_eviction(&mut self) -> bool {
        if !self.account.evict.swap(false, Ordering::SeqCst)
            || self.account.visible()
            || self.tree.is_none()
        {
            return false;
        }
        self.cancel_job();
        self.set_tree(None);
        self.evicted = true;
        self.dirty = false;
        self.generation = background::next_stamp();
        true
    }

    /// Starts the background parse of the current text. With one running the state stays
    /// dirty and the catch-up job starts when it returns.
    fn start_job(&mut self) -> bool {
        // The old tree has every edit so far, so none is pending any more.
        self.pending_edits.clear();
        let Some(job) = background::spawn(
            &self.language,
            self.rope.clone(),
            self.tree.clone(),
            self.async_timeout,
            self.job_delay,
            self.account.clone(),
        ) else {
            return false;
        };
        self.job = Some(job);
        self.parses_started += 1;
        true
    }

    fn reparse(&mut self) {
        if self.job.is_some() || self.evicted {
            return;
        }
        self.dirty = false;
        if matches!(
            self.disabled,
            Some(DisabledReason::Grammar(_) | DisabledReason::Query(_) | DisabledReason::Timeout)
        ) {
            return;
        }
        if self.rope.len_bytes() > MAX_PARSE_BYTES {
            self.disabled = Some(DisabledReason::TooLarge);
            self.set_tree(None);
            return;
        }
        self.disabled = None;
        if self.rope.len_bytes() >= self.sync_max_bytes && self.start_job() {
            return;
        }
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
                self.set_tree(Some(t));
                self.timeouts = 0;
            }
            None => {
                tracing::warn!(
                    lang = self.language.config.id,
                    "parse timed out; syntax off"
                );
                self.parser.reset();
                self.set_tree(None);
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
