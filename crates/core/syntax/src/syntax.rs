use crate::budget::{Account, TREE_BYTES_PER_TEXT_BYTE, rebalance, set_hook};
use crate::injections::{
    self, CachedLayer, INJECTION_BUDGET, LayerCache, LayerKey, MAX_INJECTION_DEPTH, MAX_INJECTIONS,
};
use crate::{HighlightId, Language, background, input_edits};
use nv_text::{ChangeSet, Op, Rope};
use std::{
    collections::{BTreeSet, HashSet},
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
/// place (with [`PARSE_TIMEOUT`]). Measured (7E): reparsing a flat Rust file after one key costs
/// about 7.5 ms per MiB, so 256 KiB keeps it near 2 ms of the 8 ms a keystroke may take.
pub const SYNC_PARSE_MAX_BYTES: usize = 256 * 1024;
/// A background parse that runs longer than this is abandoned like a timed-out sync one.
pub const ASYNC_PARSE_TIMEOUT: Duration = Duration::from_secs(10);
/// A parse that runs longer than this is abandoned and highlighting is disabled until an
/// edit retries it: the next edit after the first timeout, then after 2, 4, … 64 edits while
/// parses keep timing out, so a file that is simply too slow does not stall every keystroke.
pub const PARSE_TIMEOUT: Duration = Duration::from_millis(500);
/// Maximum number of times one injection layer at one text version may exhaust a frame's
/// time slice before it is cached without a tree until its text changes (I-2).
pub const MAX_LAYER_TIMEOUT_ATTEMPTS: u32 = 3;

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
    /// Cached injected language trees (R1, R3).
    layers: LayerCache,
    /// Earliest byte touched by edits since layers were last pruned.
    edit_floor: usize,
    /// Total injection layers parsed since creation (tests).
    injection_parses: u64,
    /// True when the current paint deferred visible injection regions due to budget/count (R2).
    layers_pending: bool,
    /// Last `(slot, epoch)` stamped by [`SyntaxState::mark_painted`]; 0 if never painted.
    frame_stamp: u64,
    /// Layers parsed during the current frame (R2).
    frame_injection_parses: usize,
    /// Time spent parsing layers during the current frame (R2).
    frame_injection_spent: Duration,
    /// Per-frame injection time budget (defaults to [`INJECTION_BUDGET`]).
    injection_budget: Duration,
    /// Tests: virtual clock for injection parse deadlines (None = wall-clock `Instant::now`).
    injection_clock: Option<Arc<dyn Fn() -> Instant + Send + Sync>>,
    /// Tests: run on each layer parser progress tick with the region start byte.
    layer_tick_advance: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    /// True while an unpainted budget window is open (first `highlights` before `mark_painted`
    /// opened it; closed by `mark_painted` or `take_layers_pending`) (M-1).
    unpainted_budget_open: bool,
}

impl Drop for SyntaxState {
    fn drop(&mut self) {
        self.cancel_job();
        // R1: free cached layer trees (big ones >= 64 KiB on the drop thread) and clear budget.
        self.layers.clear();
        // A big tree is freed on the drop thread, not here on the UI thread.
        if let Some(tree) = self.tree.take() {
            background::discard_tree(tree, self.rope.len_bytes());
        }
        self.account.bytes.store(0, Ordering::SeqCst);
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
            layers: LayerCache::default(),
            edit_floor: usize::MAX,
            injection_parses: 0,
            layers_pending: false,
            frame_stamp: 0,
            frame_injection_parses: 0,
            frame_injection_spent: Duration::ZERO,
            injection_budget: INJECTION_BUDGET,
            injection_clock: None,
            layer_tick_advance: None,
            unpainted_budget_open: false,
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
        } else {
            let first_changed = if changes.is_identity() {
                usize::MAX
            } else {
                match changes.ops().first() {
                    Some(Op::Retain(n)) => *n,
                    Some(_) => 0,
                    None => changes.len_before(),
                }
            };
            if first_changed < usize::MAX {
                self.edit_floor = self.edit_floor.min(first_changed);
                self.layers.invalidate_from(self.edit_floor);
            }
            if self.tree.is_some() || self.job.is_some() {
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
        }
        self.rope = text_after.clone();
        self.update_account_bytes();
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

    /// Starts building the outline of a text that parses in the background, from the tree it has
    /// now: the job, and the generation of that tree. `None` for a smaller text, without a tree
    /// and without a thread: [`crate::document_symbols`] is for those.
    pub fn outline_in_background(&mut self) -> Option<(u64, background::OutlineJob)> {
        if !self.parses_in_background() {
            return None;
        }
        let tree = self.tree()?.clone();
        let job = background::spawn_outline(self.language.config.id, self.rope.clone(), tree)?;
        Some((self.generation, job))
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

    /// Syncs `account.bytes` with the sum of the host tree and all cached injection layer trees (R1).
    fn update_account_bytes(&self) {
        let host = if self.tree.is_some() {
            self.rope.len_bytes() * TREE_BYTES_PER_TEXT_BYTE
        } else {
            0
        };
        self.account.bytes.store(
            host.saturating_add(self.layers.total_tree_bytes()),
            Ordering::SeqCst,
        );
    }

    /// Installs `tree`; the old one is freed on the drop thread when it is big.
    /// Installing `None` drops all cached injection layers too (R1).
    fn set_tree(&mut self, tree: Option<Tree>) {
        if tree.is_none() {
            self.layers.clear();
            self.edit_floor = usize::MAX;
            self.layers_pending = false;
        }
        if let Some(old) = std::mem::replace(&mut self.tree, tree) {
            background::discard_tree(old, self.rope.len_bytes());
        }
        self.update_account_bytes();
        if self.account.bytes.load(Ordering::SeqCst) > 0 {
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
        let stamp = crate::budget::paint_stamp(slot);
        if stamp != self.frame_stamp {
            self.frame_stamp = stamp;
            self.frame_injection_parses = 0;
            self.frame_injection_spent = Duration::ZERO;
            self.layers_pending = false;
            self.unpainted_budget_open = false;
        }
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

    /// The language of the innermost layer whose included ranges contain `offset` (end
    /// exclusive), else the document's. Never parses any injection layer (T23-21).
    pub fn language_at(&mut self, offset: usize) -> Arc<Language> {
        if self.language.config.injections.is_none() || self.evicted {
            return self.language.clone();
        }
        if self.dirty && !self.parses_in_background() && self.job.is_none() {
            self.reparse();
        }
        if self.edit_floor < usize::MAX {
            self.layers.invalidate_from(self.edit_floor);
            self.edit_floor = usize::MAX;
            self.update_account_bytes();
        }
        let len = self.rope.len_bytes();
        if offset >= len {
            return self.language.clone();
        }
        let Some(mut cur_tree) = self.tree.clone() else {
            return self.language.clone();
        };
        let mut cur_lang = self.language.clone();
        let mut best = self.language.clone();
        let probe = offset..(offset + 1);
        for depth in 1..=MAX_INJECTION_DEPTH {
            let regions =
                injections::extract_regions(&self.rope, &cur_tree, &cur_lang, depth, probe.clone());
            // T23-13: test included ranges (not content node's outer range).
            let Some(hit) = regions.into_iter().find(|r| {
                r.included
                    .iter()
                    .any(|ir| ir.start_byte <= offset && offset < ir.end_byte)
            }) else {
                break;
            };
            best = hit.language.clone();
            if depth < MAX_INJECTION_DEPTH
                && best.config.injections.is_some()
                && let Some(layer_tree) = self.layers.get(&hit.key).and_then(|l| l.tree.clone())
            {
                cur_tree = layer_tree;
                cur_lang = best.clone();
                continue;
            }
            break;
        }
        best
    }

    /// Layers parsed since creation (a test seam).
    pub fn injection_parses(&self) -> u64 {
        self.injection_parses
    }

    /// Whether the last paint left visible injection regions unparsed due to per-frame
    /// budget or count limits (R2).
    pub fn layers_pending(&self) -> bool {
        self.layers_pending
    }

    /// Consumes the `layers_pending` flag once (used by editor polling). Also closes any
    /// unpainted budget window so the next unpainted `highlights` opens a fresh one (M-1).
    pub fn take_layers_pending(&mut self) -> bool {
        self.unpainted_budget_open = false;
        std::mem::replace(&mut self.layers_pending, false)
    }

    /// Number of cached injection layers currently held (tests / R1 / R3).
    #[doc(hidden)]
    pub fn cached_layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Total included text bytes across cached injection layers (tests / R3).
    #[doc(hidden)]
    pub fn cached_injection_bytes(&self) -> usize {
        self.layers.total_included_bytes()
    }

    /// Override per-frame injection time budget (tests).
    #[doc(hidden)]
    pub fn set_injection_budget(&mut self, budget: Duration) {
        self.injection_budget = budget;
    }

    /// Tests: virtual clock for injection parse deadlines plus a callback run on each layer
    /// parser progress tick with the region's start byte, so timeout tests advance simulated
    /// time for specific layers without sleeping.
    #[doc(hidden)]
    pub fn set_injection_test_clock(
        &mut self,
        clock: Arc<dyn Fn() -> Instant + Send + Sync>,
        tick_advance: Arc<dyn Fn(usize) + Send + Sync>,
    ) {
        self.injection_clock = Some(clock);
        self.layer_tick_advance = Some(tick_advance);
    }

    fn injection_now(&self) -> Instant {
        self.injection_clock
            .as_ref()
            .map_or_else(Instant::now, |f| f())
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
    /// (tree-sitter-highlight's rule). For languages with injections, overlays injected
    /// layers lazily within the per-frame budget (R2).
    pub fn highlights(&mut self, byte_range: Range<usize>) -> Vec<(Range<usize>, HighlightId)> {
        if self.frame_stamp == 0 && !self.unpainted_budget_open {
            // M-1: an unpainted caller shares one budget window until `mark_painted` or a
            // `take_layers_pending` poll; `layers_pending` is left untouched here so an
            // earlier call's deferred work is not hidden from the poller.
            self.unpainted_budget_open = true;
            self.frame_injection_parses = 0;
            self.frame_injection_spent = Duration::ZERO;
        }
        let len = self.rope.len_bytes();
        let start = byte_range.start.min(len);
        let end = byte_range
            .end
            .min(len)
            .min(start.saturating_add(MAX_HIGHLIGHT_RANGE));
        if start >= end || self.tree().is_none() {
            return Vec::new();
        }
        if self.edit_floor < usize::MAX {
            self.layers.invalidate_from(self.edit_floor);
            self.edit_floor = usize::MAX;
            self.update_account_bytes();
        }
        let Some(tree) = self.tree.clone() else {
            return Vec::new();
        };
        let host_spans = highlight_tree(&self.rope, &tree, &self.language, start..end);
        if self.language.config.injections.is_none() {
            return host_spans;
        }
        let host_lang = self.language.clone();
        self.overlay_injections(tree, host_lang, 1, start..end, host_spans)
    }

    fn overlay_injections(
        &mut self,
        host_tree: Tree,
        host_lang: Arc<Language>,
        depth: usize,
        range: Range<usize>,
        host_spans: Vec<(Range<usize>, HighlightId)>,
    ) -> Vec<(Range<usize>, HighlightId)> {
        let regions =
            injections::extract_regions(&self.rope, &host_tree, &host_lang, depth, range.clone());
        let live_keys: HashSet<LayerKey> = regions.iter().map(|r| r.key.clone()).collect();
        let prev_bytes = self.layers.total_tree_bytes();
        self.layers.prune_stale(depth, range.clone(), &live_keys);
        if self.layers.total_tree_bytes() != prev_bytes {
            self.update_account_bytes();
        }
        if regions.is_empty() {
            return host_spans;
        }

        let mut cutouts: Vec<Range<usize>> = Vec::new();
        let mut injected_spans: Vec<(Range<usize>, HighlightId)> = Vec::new();
        let mut built_any = false;
        let hard_cap = self.parse_timeout / 4;

        for region in regions {
            let (layer_tree, layer_lang, included) =
                if let Some(cached) = self.layers.get_mut(&region.key) {
                    (
                        cached.tree.clone(),
                        cached.language.clone(),
                        cached.included.clone(),
                    )
                } else {
                    if self.layers.timeout_attempts(&region.key) >= MAX_LAYER_TIMEOUT_ATTEMPTS {
                        // Already at the timeout cap for this text version (e.g. after an
                        // LRU eviction): re-cache without a tree without spending budget.
                        self.layers.insert(
                            region.key.clone(),
                            CachedLayer {
                                language: region.language,
                                included: region.included,
                                included_bytes: region.included_bytes,
                                tree: None,
                                last_used: 0,
                            },
                        );
                        continue;
                    }
                    if self.frame_injection_parses >= MAX_INJECTIONS
                        || self.frame_injection_spent >= self.injection_budget
                    {
                        self.layers_pending = true;
                        continue;
                    }
                    let remaining = self
                        .injection_budget
                        .saturating_sub(self.frame_injection_spent);
                    let limit = if hard_cap.is_zero() {
                        remaining
                    } else {
                        remaining.min(hard_cap)
                    };
                    let limited_by_frame = limit < hard_cap || hard_cap.is_zero();

                    let t0 = self.injection_now();
                    let mut parser = Parser::new();
                    let setup_ok = parser.set_language(&region.language.ts_language()).is_ok()
                        && parser.set_included_ranges(&region.included).is_ok();
                    let mut timed_out = false;
                    let parsed = if setup_ok {
                        let deadline = t0.checked_add(limit);
                        let clock = self.injection_clock.clone();
                        let tick_advance = self.layer_tick_advance.clone();
                        let region_start = region.key.start;
                        let mut on_progress = |_: &ParseState| {
                            if let Some(advance) = &tick_advance {
                                advance(region_start);
                            }
                            let now = clock.as_ref().map_or_else(Instant::now, |f| f());
                            if deadline.is_some_and(|d| now > d) {
                                timed_out = true;
                                ControlFlow::Break(())
                            } else {
                                ControlFlow::Continue(())
                            }
                        };
                        let rope = &self.rope;
                        let mut input = |byte: usize, _: tree_sitter::Point| rope.bytes_from(byte);
                        parser.parse_with_options(
                            &mut input,
                            None,
                            Some(ParseOptions::new().progress_callback(&mut on_progress)),
                        )
                    } else {
                        None
                    };
                    let elapsed = self.injection_now().saturating_duration_since(t0);
                    self.frame_injection_spent += elapsed;
                    self.frame_injection_parses += 1;
                    self.injection_parses += 1;

                    if parsed.is_none() && timed_out && limited_by_frame {
                        let attempts = self.layers.record_timeout_attempt(&region.key);
                        if attempts < MAX_LAYER_TIMEOUT_ATTEMPTS {
                            // R2: ran out of this frame's slice — retry on the next paint up
                            // to the attempt cap rather than caching as failed right away.
                            self.layers_pending = true;
                            continue;
                        }
                        // Cap reached: fall through and cache `tree: None` so later layers
                        // proceed and this region no longer keeps `layers_pending` set.
                    }

                    let layer_lang = region.language.clone();
                    let included = region.included.clone();
                    let layer_tree = parsed.clone();
                    self.layers.insert(
                        region.key.clone(),
                        CachedLayer {
                            language: region.language,
                            included: region.included,
                            included_bytes: region.included_bytes,
                            tree: parsed,
                            last_used: 0,
                        },
                    );
                    if layer_tree.is_some() {
                        built_any = true;
                    }
                    (layer_tree, layer_lang, included)
                };

            let Some(layer_tree) = layer_tree else {
                continue;
            };

            let mut sub_cuts: Vec<Range<usize>> = Vec::new();
            for r in &included {
                let cs = r.start_byte.max(range.start);
                let ce = r.end_byte.min(range.end);
                if cs < ce {
                    sub_cuts.push(cs..ce);
                    cutouts.push(cs..ce);
                }
            }
            if sub_cuts.is_empty() {
                continue;
            }
            let sub_start = sub_cuts[0].start;
            let sub_end = sub_cuts[sub_cuts.len() - 1].end;
            let mut layer_spans =
                highlight_tree(&self.rope, &layer_tree, &layer_lang, sub_start..sub_end);
            if depth < MAX_INJECTION_DEPTH && layer_lang.config.injections.is_some() {
                layer_spans = self.overlay_injections(
                    layer_tree,
                    layer_lang,
                    depth + 1,
                    sub_start..sub_end,
                    layer_spans,
                );
            }
            // Clip layer spans to the included ranges (e.g. skip `block_continuation` `> `).
            let mut si = 0usize;
            for (sp, id) in layer_spans {
                while si < sub_cuts.len() && sub_cuts[si].end <= sp.start {
                    si += 1;
                }
                let mut j = si;
                while j < sub_cuts.len() && sub_cuts[j].start < sp.end {
                    let cs = sp.start.max(sub_cuts[j].start);
                    let ce = sp.end.min(sub_cuts[j].end);
                    if cs < ce {
                        injected_spans.push((cs..ce, id));
                    }
                    j += 1;
                }
            }
        }

        if built_any {
            self.update_account_bytes();
            self.account.evict.store(false, Ordering::SeqCst);
            rebalance(&self.account);
        }

        injections::overlay_spans(host_spans, cutouts, injected_spans)
    }
}

fn highlight_tree(
    rope: &Rope,
    tree: &Tree,
    language: &Language,
    range: Range<usize>,
) -> Vec<(Range<usize>, HighlightId)> {
    if range.is_empty() {
        return Vec::new();
    }
    let Ok(hq) = language.highlight_query() else {
        return Vec::new();
    };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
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
        let (s, e) = (r.start.max(range.start), r.end.min(range.end));
        if s < e {
            found.push((s, e, m.pattern_index, *id));
        }
    }
    extra_node_spans(
        rope,
        tree.root_node(),
        language.config.id,
        &range,
        &mut found,
    );
    paint(found)
}

/// Sub-token captures a tree-sitter query cannot express: `#undef`'s name sits in an opaque
/// `preproc_arg` and a JS/TS regex's `\}` escape sits in one `regex_pattern` leaf. Both are
/// narrower than the surrounding capture, so `paint` lets them overwrite it.
fn extra_node_spans(
    rope: &Rope,
    root: tree_sitter::Node<'_>,
    lang_id: &str,
    range: &Range<usize>,
    found: &mut Vec<(usize, usize, usize, HighlightId)>,
) -> usize {
    let is_c = matches!(lang_id, "c" | "cpp");
    let is_js = matches!(
        lang_id,
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact"
    );
    if !is_c && !is_js {
        return 0;
    }
    let pp_id = crate::highlight_id_for_capture("function.preprocessor");
    let esc_id = crate::highlight_id_for_capture("string.regexp.escape");
    let mut visited = 0;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        visited += 1;
        if is_c && node.kind() == "preproc_call" {
            if let Some(pp_id) = pp_id
                && let (Some(dir), Some(arg)) = (
                    node.child_by_field_name("directive"),
                    node.child_by_field_name("argument"),
                )
                && rope.slice(dir.byte_range()).trim() == "#undef"
            {
                let ar = arg.byte_range();
                let text = rope.slice(ar.clone());
                let trimmed = text.trim_start();
                let lead = text.len() - trimmed.len();
                let tok_len = trimmed
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(trimmed.len());
                if tok_len > 0 {
                    let s = (ar.start + lead).max(range.start);
                    let e = (ar.start + lead + tok_len).min(range.end);
                    if s < e {
                        found.push((s, e, 0, pp_id));
                    }
                }
            }
        } else if is_js
            && node.kind() == "regex"
            && let Some(esc_id) = esc_id
            && let Some(pat) = node.child_by_field_name("pattern")
        {
            let pr = pat.byte_range();
            let text = rope.slice(pr.clone());
            let bytes = text.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() {
                if bytes[i] == b'\\' {
                    if bytes[i + 1] == b'}' {
                        let s = (pr.start + i).max(range.start);
                        let e = (pr.start + i + 2).min(range.end);
                        if s < e {
                            found.push((s, e, 0, esc_id));
                        }
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }
        // Straight to the first child in the range: a file's root can have 100,000.
        let mut cursor = node.walk();
        let mut more = cursor.goto_first_child_for_byte(range.start).is_some();
        while more && cursor.node().start_byte() < range.end {
            if cursor.node().is_named() {
                stack.push(cursor.node());
            }
            more = cursor.goto_next_sibling();
        }
    }
    visited
}

#[cfg(test)]
mod extra_node_tests {
    use super::*;

    #[test]
    fn only_the_nodes_in_the_range_are_visited() {
        let line = "#undef NAME//c\n";
        let text = line.repeat(20_000);
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_c::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(&text, None).unwrap();
        let at = 10_000 * line.len();
        let mut found = Vec::new();
        let visited = extra_node_spans(
            &Rope::from_str(&text),
            tree.root_node(),
            "c",
            &(at..at + 2 * line.len()),
            &mut found,
        );
        assert!(visited < 20, "{visited} nodes visited for two lines");
        let mut names: Vec<&str> = found.iter().map(|f| &text[f.0..f.1]).collect();
        names.dedup();
        assert_eq!((found.len(), names), (2, vec!["NAME"]));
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
