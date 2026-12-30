//! Bracket pair colourization (`editor.bracketPairColorization`), from VS Code's
//! `BracketPairsTree`.
//!
//! VS Code parses the whole text into a tree of bracket pairs and reads the colour of each
//! bracket off it (`getBracketsInRange(range, onlyColorizedBrackets)`). Its parser
//! (`parseList` / `parseChild`) reads, with `expected` the closers of the pairs open around it:
//!
//! ```text
//! parseList(o,e){let t=[];for(;;){...let r=this.tokenizer.peek();
//!   if(!r||r.kind===2&&r.bracketIds.intersects(o))break;n=this.parseChild(o,e+1)} ...}
//! parseChild(o,e){...switch(t.kind){case 2:return new nGt(t.bracketIds,t.length);case 0:return t.astNode;
//!   case 1:{if(e>300)return new nG(t.length);let i=o.merge(t.bracketIds),n=this.parseList(i,e+1),r=this.tokenizer.peek();
//!   return r&&r.kind===2&&(r.bracketId===t.bracketId||r.bracketIds.intersects(t.bracketIds))
//!     ?(this.tokenizer.read(),jlt.create(t.astNode,n,r.astNode)):jlt.create(t.astNode,n,null)}}}
//! ```
//!
//! A closer that closes any open pair ends the lists inside it (those pairs stay unclosed)
//! and closes the innermost pair it can; one that closes none is an unexpected bracket.
//! That is a stack machine, which is what [`Machine`] runs, text order, one bracket at a
//! time. Nesting is two parser levels per pair, so an opener 150 pairs deep is plain text.
//!
//! The colours are read off the tree by `getBracketsInRange`:
//!
//! ```text
//! case 2:{let p=!l||!s.closingBracket||s.closingBracket.bracketInfo.closesColorized(s.openingBracket.bracketInfo),m=0;
//!   if(c){let f=c.get(s.openingBracket.text);f===void 0&&(f=0),m=f,p&&(f++,c.set(s.openingBracket.text,f))}
//!   ... (p||v.kind!==1||!s.closingBracket)&&!DHi(v,o,e,t,i,n,p?r+1:r,p?m+1:m,c,l,!s.closingBracket) ...}
//! case 3:{let p=$re(o,e);return n(new qlt(p,r-1,0,!0))}
//! case 1:{let p=$re(o,e);return n(new qlt(p,r-1,a-1,u))}
//! ```
//!
//! so a bracket's class is its depth (counting only pairs whose closer `closesColorized` the
//! opener, or that have none), or its depth among pairs opened by the same text with
//! `independentColorPoolPerBracketType`; the brackets of a closed pair that is not colorized
//! are not decorated at all; an unclosed opener and an unexpected closer are `isInvalid`.
//! The class is `level % 30` ([`BracketClass::Level`]); the view picks the colour from
//! the theme's defined `editorBracketHighlight.foreground1..6`.
//!
//! What is bounded. VS Code keeps the tree for the whole text and updates it
//! incrementally; here the stack at every [`CHECKPOINT_LINES`]th line start is kept, an edit
//! drops those after it, and a window is read from the nearest one before it. When that is
//! more than [`MAX_LOOKBACK`] bytes away (a jump far from an earlier edit, or from the top)
//! the stack at the window is read from the syntax tree: the brackets among the first
//! children of the nodes that contain the window's start are the pairs open around it, which
//! is the stack a scan from the top would hold for code the grammar parsed without
//! recovery. (A language without a tree reads the window from [`MAX_LOOKBACK`] bytes before
//! it with nothing open, and leaves a closer that may close what was opened further back
//! alone rather than calling it unexpected.) The checkpoints that read lays serve the next
//! frames there, and scrolling on from them is exact again. Whether an opener in the
//! window is closed is read off the tree when it can be (the closer is the last token of the
//! opener's node), else looked up in the text after it, up to [`MAX_LOOKAHEAD`] bytes;
//! further than that it counts as closed. A frame's work is therefore at most the bytes
//! between the nearest checkpoint and the window's end, plus those two bounds.
use crate::language_config::BracketConfig;
use nv_display::MAX_RENDER_LINE_UTF16;
use nv_syntax::{BracketRegions, SyntaxState};
use nv_text::Rope;
use std::{collections::HashMap, ops::Range, rc::Rc};

/// How far before a window its state is searched for, bytes.
pub const MAX_LOOKBACK: usize = 128 * 1024;
/// How far after a window an opener's closer is searched for, bytes.
pub const MAX_LOOKAHEAD: usize = 128 * 1024;
/// How far after a window an opener's closer is searched for in the text before the syntax
/// tree is asked, bytes.
pub const EXACT_LOOKAHEAD: usize = 8 * 1024;
/// A checkpoint is kept at every this many lines.
pub const CHECKPOINT_LINES: usize = 128;
/// VS Code's parser reads an opener at nesting level 300 (two levels per pair) as text.
pub const MAX_PAIR_DEPTH: usize = 150;
/// Above this many UTF-16 units there are no bracket colours, as in VS Code:
///
/// ```text
/// get canBuildAST(){return this.textModel.getValueLength()<=5e6}
/// ```
///
/// (`getBracketsInRange` is empty without the tree.) This is also below the size at which
/// syntax is off (`nv_fs::SYNTAX_SIZE_LIMIT`), so a bracket colour always has a tree when
/// the language has a grammar.
pub const MAX_BRACKET_UTF16: usize = 5_000_000;
/// `bracket-highlighting-${level % 30}`.
const CLASSES: usize = 30;
/// Bytes of text after the window read per step looking for where its open pairs close
/// (once the tree has been asked).
const LOOKAHEAD_STEP: usize = 64 * 1024;

/// Whether the text is over [`MAX_BRACKET_UTF16`] UTF-16 units. (A unit is at most three
/// bytes and at least one.)
fn too_big(rope: &Rope) -> bool {
    let len = rope.len_bytes();
    len > 3 * MAX_BRACKET_UTF16
        || (len > MAX_BRACKET_UTF16 && rope.byte_to_utf16(len) > MAX_BRACKET_UTF16)
}

/// How a bracket is coloured: by nesting depth, or as an unexpected bracket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BracketClass {
    /// `bracket-highlighting-N`, N below 30.
    Level(u8),
    /// `unexpected-closing-bracket`: an unmatched closer or an unclosed opener.
    Unexpected,
}

/// A bracket to colour: buffer bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BracketMark {
    pub range: Range<usize>,
    pub class: BracketClass,
}

#[derive(Debug)]
enum Kind {
    Open,
    Close {
        /// The openers (token numbers) this closes.
        opens: Vec<u16>,
        /// The openers it `closesColorized`.
        colorized: Vec<u16>,
    },
}

#[derive(Debug)]
struct Token {
    text: &'static str,
    kind: Kind,
    /// `<` and `>` of a language that counts only some of them (see
    /// `BracketConfig::angle_parents`).
    angle: bool,
    /// `${`, which the grammar reads as one token only in a template literal.
    template_open: bool,
}

/// A language's brackets: VS Code's `hUt` (`RichEditBrackets`).
#[derive(Debug)]
pub(crate) struct Table {
    config: &'static BracketConfig,
    tokens: Vec<Token>,
    /// Token numbers, longest text first (the tokenizer's regex alternation).
    order: Vec<u16>,
    first: [bool; 256],
    /// Whether any pair is colorized, so depths matter.
    any_colorized: bool,
    /// Per token: it is an opener every closer of which colorizes it.
    always_colorized: Vec<bool>,
    /// The pairs (open, close), and the opener's token number of each.
    pairs: Vec<(&'static str, &'static str)>,
    pair_open: Vec<u16>,
    /// The token `{`, which a `${` that is not a template substitution falls back to.
    brace: Option<u16>,
}

impl Table {
    fn new(config: &'static BracketConfig) -> Table {
        let mut tokens: Vec<Token> = Vec::new();
        let mut index: HashMap<&'static str, usize> = HashMap::new();
        let mut ensure = |tokens: &mut Vec<Token>, text: &'static str| {
            *index.entry(text).or_insert_with(|| {
                tokens.push(Token {
                    text,
                    kind: Kind::Open,
                    angle: !config.angle_parents.is_empty() && (text == "<" || text == ">"),
                    template_open: text == "${",
                });
                tokens.len() - 1
            })
        };
        let defaults: Vec<(&'static str, &'static str)>;
        let colorized: &[(&'static str, &'static str)] = match config.colorized {
            Some(pairs) => pairs,
            None => {
                defaults = config
                    .brackets
                    .iter()
                    .filter(|p| **p != ("<", ">"))
                    .copied()
                    .collect();
                &defaults
            }
        };
        let pairs = config
            .brackets
            .iter()
            .map(|p| (p, false))
            .chain(colorized.iter().map(|p| (p, true)));
        let mut all_pairs: Vec<(&'static str, &'static str)> = Vec::new();
        for (&(open, close), is_colorized) in pairs {
            if open.is_empty() || close.is_empty() {
                continue;
            }
            if !all_pairs.contains(&(open, close)) {
                all_pairs.push((open, close));
            }
            let o = ensure(&mut tokens, open) as u16;
            let c = ensure(&mut tokens, close);
            if !matches!(tokens[c].kind, Kind::Close { .. }) {
                tokens[c].kind = Kind::Close {
                    opens: Vec::new(),
                    colorized: Vec::new(),
                };
            }
            if let Kind::Close { opens, colorized } = &mut tokens[c].kind {
                if !opens.contains(&o) {
                    opens.push(o);
                }
                if is_colorized && !colorized.contains(&o) {
                    colorized.push(o);
                }
            }
        }
        let mut order: Vec<u16> = (0..tokens.len() as u16).collect();
        order.sort_by_key(|&t| std::cmp::Reverse(tokens[t as usize].text.len()));
        let mut first = [false; 256];
        for t in &tokens {
            first[t.text.as_bytes()[0] as usize] = true;
        }
        let always_colorized = (0..tokens.len() as u16)
            .map(|o| {
                tokens.iter().all(|t| match &t.kind {
                    Kind::Close { opens, colorized } => {
                        !opens.contains(&o) || colorized.contains(&o)
                    }
                    Kind::Open => true,
                })
            })
            .collect();
        let pair_open = all_pairs
            .iter()
            .map(|p| tokens.iter().position(|t| t.text == p.0).unwrap_or(0) as u16)
            .collect();
        let brace = tokens.iter().position(|t| t.text == "{").map(|t| t as u16);
        Table {
            config,
            pairs: all_pairs,
            pair_open,
            brace,
            any_colorized: tokens
                .iter()
                .any(|t| matches!(&t.kind, Kind::Close { colorized, .. } if !colorized.is_empty())),
            tokens,
            order,
            first,
            always_colorized,
        }
    }
}

/// Where a stack entry's opener is, relative to the window being marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Before,
    /// In the window: its index in the marks.
    In(u32),
    After,
}

/// An open pair.
#[derive(Clone, Copy, Debug)]
struct Entry {
    tok: u16,
    /// Pairs open around it.
    level: u16,
    /// Pairs open around it that the same text opened.
    same: u16,
    origin: Origin,
    /// Its closing decides the depth of marks in the window: it opened there, or before it
    /// and its pair may not be colorized.
    watched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    /// A closed pair that is not colorized: not decorated.
    Hidden,
    /// `isInvalid`.
    Invalid,
}

#[derive(Debug)]
struct Raw {
    range: Range<usize>,
    tok: u16,
    level: u16,
    same: u16,
    state: State,
}

struct Machine<'t> {
    table: &'t Table,
    stack: Vec<Entry>,
    counts: Vec<u16>,
    /// Marks are made for brackets starting here.
    window: Range<usize>,
    marks: Vec<Raw>,
    /// Entries on the stack that are `watched`.
    watched: usize,
    /// The stack at the start is a guess (nothing open): a closer that closes nothing may
    /// close what was opened before, so it is not called unexpected.
    lenient: bool,
}

impl<'t> Machine<'t> {
    fn new(table: &'t Table, window: Range<usize>) -> Self {
        Machine {
            table,
            stack: Vec::new(),
            counts: vec![0; table.tokens.len()],
            window,
            marks: Vec::new(),
            watched: 0,
            lenient: false,
        }
    }

    /// Start from a checkpoint's stack.
    fn restore(&mut self, entries: &[Entry]) {
        self.stack.clear();
        self.counts.fill(0);
        self.watched = 0;
        for &e in entries {
            let watched = self.table.any_colorized && !self.table.always_colorized[e.tok as usize];
            self.counts[e.tok as usize] += 1;
            self.watched += usize::from(watched);
            self.stack.push(Entry {
                origin: Origin::Before,
                watched,
                ..e
            });
        }
    }

    fn token(&mut self, at: usize, tok: u16) {
        let table = self.table;
        let token = &table.tokens[tok as usize];
        let range = at..at + token.text.len();
        let in_window = self.window.contains(&at);
        match &token.kind {
            Kind::Open => {
                if self.stack.len() >= MAX_PAIR_DEPTH {
                    return;
                }
                let (level, same) = (self.stack.len() as u16, self.counts[tok as usize]);
                let (origin, watched) = if in_window {
                    self.marks.push(Raw {
                        range,
                        tok,
                        level,
                        same,
                        state: State::Normal,
                    });
                    (Origin::In(self.marks.len() as u32 - 1), true)
                } else if at < self.window.start {
                    (Origin::Before, false)
                } else {
                    (Origin::After, false)
                };
                self.counts[tok as usize] += 1;
                self.watched += usize::from(watched);
                self.stack.push(Entry {
                    tok,
                    level,
                    same,
                    origin,
                    watched,
                });
            }
            Kind::Close { opens, colorized } => {
                let Some(k) = self.stack.iter().rposition(|e| opens.contains(&e.tok)) else {
                    if in_window && !self.lenient {
                        self.marks.push(Raw {
                            range,
                            tok,
                            level: 0,
                            same: 0,
                            state: State::Invalid,
                        });
                    }
                    return;
                };
                // The pairs opened inside the one this closes stay unclosed.
                while self.stack.len() > k + 1 {
                    let e = self.pop();
                    if let Origin::In(i) = e.origin {
                        self.marks[i as usize].state = State::Invalid;
                    }
                }
                let e = self.pop();
                let p = colorized.contains(&e.tok);
                if in_window {
                    self.marks.push(Raw {
                        range,
                        tok: e.tok,
                        level: e.level,
                        same: e.same,
                        state: if p { State::Normal } else { State::Hidden },
                    });
                }
                if !p {
                    if let Origin::In(i) = e.origin {
                        self.marks[i as usize].state = State::Hidden;
                    }
                    if table.any_colorized {
                        // Its pair did not count: everything opened inside it is one level
                        // (and, for its own text, one of that text) shallower.
                        let from = match e.origin {
                            Origin::Before => 0,
                            Origin::In(i) => i as usize + 1,
                            Origin::After => self.marks.len(),
                        };
                        for m in &mut self.marks[from..] {
                            m.level = m.level.saturating_sub(1);
                            if m.tok == e.tok {
                                m.same = m.same.saturating_sub(1);
                            }
                        }
                    }
                }
            }
        }
    }

    fn pop(&mut self) -> Entry {
        let e = self.stack.pop().expect("a non-empty stack");
        self.counts[e.tok as usize] -= 1;
        self.watched -= usize::from(e.watched);
        e
    }

    /// The text ended: what is still open in the window is unclosed.
    fn end_of_text(&mut self) {
        for e in &self.stack {
            if let Origin::In(i) = e.origin {
                self.marks[i as usize].state = State::Invalid;
            }
        }
    }
}

/// End of the last line read whole when scanning rows from `from`'s row while their line
/// start is before `to`. `regions` must cover up to here, not `to`: the overhanging last
/// line's tokens are still scanned and looked up in `regions`. A line too long to be scanned
/// adds nothing.
fn scanned_line_end(rope: &Rope, from: usize, to: usize) -> usize {
    let mut row = rope.byte_to_line(from);
    while row + 1 < rope.len_lines() && rope.line_range(row + 1).start < to {
        row += 1;
    }
    let line = rope.line_range(row);
    if too_long(rope, &line) {
        to
    } else {
        line.end.max(to)
    }
}

/// A line over the render limit has its brackets left out: it is not scanned.
fn too_long(rope: &Rope, line: &Range<usize>) -> bool {
    let len = line.len();
    // Each UTF-16 unit takes at most three bytes and at least one.
    if len <= MAX_RENDER_LINE_UTF16 {
        false
    } else if len > 3 * MAX_RENDER_LINE_UTF16 {
        true
    } else {
        rope.byte_to_utf16(line.end) - rope.byte_to_utf16(line.start) > MAX_RENDER_LINE_UTF16
    }
}

/// One stack, at the start of a line.
#[derive(Debug)]
struct Checkpoint {
    offset: usize,
    stack: Vec<Entry>,
}

/// An editor's bracket state: its language's table and the checkpoints.
#[derive(Default)]
pub(crate) struct BracketCache {
    table: Option<Rc<Table>>,
    points: Vec<Checkpoint>,
    /// Checkpoints laid reading a window far from `points`, from a guess of the state at
    /// the start of the read: they save the next frames the same read.
    approx: Vec<Checkpoint>,
    /// The first of `approx` was read from a guess ([`Machine::lenient`]).
    approx_lenient: bool,
    has_tree: bool,
    /// Bytes scanned in all (tests check a window's work is bounded).
    pub(crate) scanned: usize,
}

impl BracketCache {
    /// An edit starting at `offset`: states after it are stale.
    pub(crate) fn edited(&mut self, offset: usize) {
        let keep = self.points.partition_point(|p| p.offset <= offset);
        self.points.truncate(keep);
        let keep = self.approx.partition_point(|p| p.offset <= offset);
        self.approx.truncate(keep);
    }

    pub(crate) fn reset(&mut self) {
        self.table = None;
        self.points.clear();
        self.approx.clear();
    }

    fn table(&mut self, config: &'static BracketConfig) -> Rc<Table> {
        match &self.table {
            Some(t) if std::ptr::eq(t.config, config) => t.clone(),
            _ => {
                self.points.clear();
                self.approx.clear();
                let t = Rc::new(Table::new(config));
                self.table = Some(t.clone());
                t
            }
        }
    }
}

/// Scans lines for brackets and feeds them to a machine.
struct Scanner<'a> {
    rope: &'a Rope,
    table: &'a Table,
    regions: Option<&'a BracketRegions>,
    skip_ix: usize,
    line: Vec<u8>,
    found: Vec<(usize, u16)>,
}

impl<'a> Scanner<'a> {
    fn new(rope: &'a Rope, table: &'a Table, regions: Option<&'a BracketRegions>) -> Self {
        Scanner {
            rope,
            table,
            regions,
            skip_ix: 0,
            line: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Whether `at` is in a string, comment or regex.
    fn skipped(&mut self, at: usize) -> bool {
        let Some(r) = self.regions else { return false };
        while r.skip.get(self.skip_ix).is_some_and(|s| s.end <= at) {
            self.skip_ix += 1;
        }
        r.skip.get(self.skip_ix).is_some_and(|s| s.start <= at)
    }

    /// The bracket tokens of the lines starting in `from..to` (`from` is a line start), in
    /// order. `before_line` sees each line start and the machine before the line is read;
    /// it answers whether to go on after the line.
    fn scan(
        &mut self,
        m: &mut Machine,
        from: usize,
        to: usize,
        scanned: &mut usize,
        mut before_line: impl FnMut(usize, usize, &Machine),
        mut go_on: impl FnMut(&Machine) -> bool,
    ) -> bool {
        let rows = self.rope.len_lines();
        let mut row = self.rope.byte_to_line(from);
        self.skip_ix = self
            .regions
            .map_or(0, |r| r.skip.partition_point(|s| s.end <= from));
        while row < rows {
            let range = self.rope.line_range(row);
            let start = range.start;
            if start >= to {
                return true;
            }
            before_line(row, start, m);
            if !too_long(self.rope, &range) {
                *scanned += range.len();
                self.line_tokens(m, range);
            }
            row += 1;
            if !go_on(m) {
                return false;
            }
        }
        true
    }

    fn line_tokens(&mut self, m: &mut Machine, range: Range<usize>) {
        self.line_into(range, &mut |at, t| m.token(at, t));
    }

    /// The bracket tokens of one line (skipped regions and non-bracket angles left out), in
    /// order, as (offset, token number).
    fn line_into(&mut self, range: Range<usize>, sink: &mut dyn FnMut(usize, u16)) {
        let mut chunks = self.rope.byte_chunks(range.clone());
        let first = chunks.next();
        let second = chunks.next();
        let bytes: &[u8] = match (first, second) {
            (Some(a), None) => a,
            (Some(a), Some(b)) => {
                self.line.clear();
                self.line.extend_from_slice(a);
                self.line.extend_from_slice(b);
                for c in chunks {
                    self.line.extend_from_slice(c);
                }
                // `chunks` borrowed the rope, not `self.line`; reborrow it.
                &self.line
            }
            _ => return,
        };
        // The tokens are found first, so the borrow of the line ends before they are fed.
        self.found.clear();
        let mut i = 0;
        while i < bytes.len() {
            if !self.table.first[bytes[i] as usize] {
                i += 1;
                continue;
            }
            let hit =
                self.table.order.iter().copied().find(|&t| {
                    bytes[i..].starts_with(self.table.tokens[t as usize].text.as_bytes())
                });
            match hit {
                Some(t) => {
                    self.found.push((range.start + i, t));
                    i += self.table.tokens[t as usize].text.len();
                }
                None => i += 1,
            }
        }
        for ix in 0..self.found.len() {
            let (mut at, mut t) = self.found[ix];
            if self.table.tokens[t as usize].template_open
                && let Some(r) = self.regions
                && r.template_opens.binary_search(&at).is_err()
            {
                // Not a template substitution: a `$` and a `{`.
                match self.table.brace {
                    Some(brace) => (at, t) = (at + 1, brace),
                    None => continue,
                }
            }
            if self.skipped(at) {
                continue;
            }
            if self.table.tokens[t as usize].angle
                && let Some(r) = self.regions
                && r.angles.binary_search(&at).is_err()
            {
                continue;
            }
            sink(at, t);
        }
    }
}

/// The bracket marks overlapping `range`, in order.
pub(crate) fn marks(
    cache: &mut BracketCache,
    rope: &Rope,
    syntax: Option<&mut SyntaxState>,
    config: &'static BracketConfig,
    range: Range<usize>,
    independent: bool,
) -> Vec<BracketMark> {
    let len = rope.len_bytes();
    let table = cache.table(config);
    if len == 0 || too_big(rope) || table.tokens.is_empty() || range.start >= len {
        return Vec::new();
    }
    let mut syntax = syntax;
    let has_tree = syntax.as_deref_mut().is_some_and(|s| s.tree().is_some());
    if has_tree != cache.has_tree {
        cache.points.clear();
        cache.approx.clear();
        cache.has_tree = has_tree;
    }
    if cache.points.is_empty() {
        cache.points.push(Checkpoint {
            offset: 0,
            stack: Vec::new(),
        });
    }
    let angle_parents = table.config.angle_parents;
    let regions_for = |syntax: &mut Option<&mut SyntaxState>, r: Range<usize>| {
        syntax
            .as_deref_mut()
            .and_then(|s| s.bracket_regions(r, angle_parents))
    };

    // The window: whole lines.
    let first_row = rope.byte_to_line(range.start);
    let last_row = rope.byte_to_line(range.end.clamp(range.start + 1, len) - 1);
    let w0 = rope.line_to_byte(first_row);
    let w1 = if last_row + 1 < rope.len_lines() {
        rope.line_to_byte(last_row + 1)
    } else {
        len
    };

    // Where the state at `w0` comes from: the checkpoint before it if that is within
    // MAX_LOOKBACK (exact), else a checkpoint laid by an earlier far read, else the pairs
    // the tree has open there, else (no tree) nothing open MAX_LOOKBACK before the window.
    let base = cache.points.partition_point(|p| p.offset <= w0) - 1;
    let base_offset = cache.points[base].offset;
    let mut scanned = 0;
    let mut machine = Machine::new(&table, w0..w1);
    let exact = w0 - base_offset <= MAX_LOOKBACK;
    let scan_from = if exact {
        machine.restore(&cache.points[base].stack);
        base_offset
    } else {
        let near = cache.approx.partition_point(|p| p.offset <= w0);
        match near.checked_sub(1).map(|i| &cache.approx[i]) {
            Some(p) if w0 - p.offset <= MAX_LOOKBACK => {
                machine.restore(&p.stack);
                machine.lenient = cache.approx_lenient;
                p.offset
            }
            _ => {
                cache.approx.clear();
                let open = syntax
                    .as_deref_mut()
                    .and_then(|s| s.open_brackets_at(w0, &table.pairs, angle_parents));
                cache.approx_lenient = open.is_none();
                machine.lenient = open.is_none();
                match open {
                    Some(open) => {
                        machine.restore(&seed(&table, &open));
                        w0
                    }
                    None => rope.line_to_byte(rope.byte_to_line(w0 - MAX_LOOKBACK)),
                }
            }
        }
    };
    let regions = regions_for(&mut syntax, scan_from..w1);
    let mut scanner = Scanner::new(rope, &table, regions.as_ref());
    let (points, approx) = (&mut cache.points, &mut cache.approx);
    scanner.scan(
        &mut machine,
        scan_from,
        w1,
        &mut scanned,
        |row, start, m| {
            if row % CHECKPOINT_LINES == 0 {
                let list = if exact { &mut *points } else { &mut *approx };
                if start > list.last().map_or(0, |p| p.offset) {
                    list.push(Checkpoint {
                        offset: start,
                        stack: m.stack.clone(),
                    });
                }
            }
        },
        |_| true,
    );
    // Openers of the window whose pairs are still open: find where they close. The text
    // after the window is read for EXACT_LOOKAHEAD bytes (a function's worth, whatever the
    // tree makes of broken code); if they are still open then, the tree says whether each
    // has its closer, and only if it has not is the text read on, up to MAX_LOOKAHEAD.
    let mut at = w1;
    let mut asked_tree = false;
    while machine.watched > 0 && at < len && at - w1 < MAX_LOOKAHEAD {
        if at - w1 >= EXACT_LOOKAHEAD && !asked_tree {
            asked_tree = true;
            if closed_in_tree(&machine, &table, &mut syntax) {
                machine.watched = 0;
                break;
            }
        }
        let limit = if asked_tree {
            LOOKAHEAD_STEP
        } else {
            EXACT_LOOKAHEAD
        };
        let to = (at + limit).min(len);
        let region_end = scanned_line_end(rope, at, to).max(at + 1);
        let regions = regions_for(&mut syntax, at..region_end);
        let mut scanner = Scanner::new(rope, &table, regions.as_ref());
        scanner.scan(
            &mut machine,
            at,
            to,
            &mut scanned,
            |_, _, _| {},
            |m| m.watched > 0,
        );
        // The first line that starts at or after `to`.
        let row = rope.byte_to_line(to);
        at = if rope.line_to_byte(row) >= to {
            to
        } else if row + 1 < rope.len_lines() {
            rope.line_to_byte(row + 1)
        } else {
            len
        };
    }
    if at >= len {
        machine.end_of_text();
    }
    cache.scanned += scanned;
    machine
        .marks
        .iter()
        .filter(|m| {
            m.state != State::Hidden && m.range.start < range.end && m.range.end > range.start
        })
        .map(|m| BracketMark {
            range: m.range.clone(),
            class: match m.state {
                State::Invalid => BracketClass::Unexpected,
                _ => BracketClass::Level(
                    ((if independent { m.same } else { m.level }) as usize % CLASSES) as u8,
                ),
            },
        })
        .collect()
}

/// The stack of the pairs `open` (indices into the table's pairs, outermost first), as a
/// checkpoint holds it.
fn seed(table: &Table, open: &[usize]) -> Vec<Entry> {
    let mut counts = vec![0u16; table.tokens.len()];
    open.iter()
        .take(MAX_PAIR_DEPTH)
        .enumerate()
        .map(|(level, &ix)| {
            let tok = table.pair_open[ix];
            let same = counts[tok as usize];
            counts[tok as usize] += 1;
            Entry {
                tok,
                level: level as u16,
                same,
                origin: Origin::Before,
                watched: false,
            }
        })
        .collect()
}

/// Whether every opener of the window that is still open has its closer as the last token
/// of its node in the syntax tree. Only openers all of whose closers colorize them qualify:
/// which closer ends the pair decides nothing then.
fn closed_in_tree(machine: &Machine, table: &Table, syntax: &mut Option<&mut SyntaxState>) -> bool {
    let Some(syntax) = syntax.as_deref_mut() else {
        return false;
    };
    machine
        .stack
        .iter()
        .filter(|e| e.watched)
        .all(|e| match e.origin {
            Origin::In(i) if table.always_colorized[e.tok as usize] => {
                syntax.has_closer(machine.marks[i as usize].range.start, &table.pairs) == Some(true)
            }
            _ => false,
        })
}

// ---- pairs around a position (the matching-bracket highlight) -------------------------------

/// Bytes read in one step looking for a partner.
const PAIR_STEP: usize = 16 * 1024;
/// How far from the position a partner is looked for, bytes, in each direction. VS Code gives
/// `matchBracket` 20 ms; the bound here is the work, not the clock.
pub const MAX_PAIR_REACH: usize = 128 * 1024;
/// The most bytes one `match_pair` or `enclosing_pair` call reads in all, whatever the number
/// of unmatched openers it walks past. VS Code bounds the same lookups by time:
/// `matchBracket(position, 20)` and `findEnclosingBrackets(position, 20)` give up after 20 ms
/// (`timeoutMs`, `TextModel`); the bound here is the work, so it cannot depend on the machine.
pub const PAIR_CALL_BUDGET: usize = 512 * 1024;
/// The most bytes the pair searches of one highlight update or one bracket command read in
/// all, whatever the cursor count (pre-audit T12-09): once it is spent, no more lookups start.
pub const BRACKET_CALL_BUDGET: usize = 1 << 20;

/// A bracket pair, buffer bytes.
pub(crate) type Pair = (Range<usize>, Range<usize>);

/// One bracket token: where it is and which token of the table.
type Tok = (Range<usize>, u16);

impl Table {
    fn is_open(&self, t: u16) -> bool {
        matches!(self.tokens[t as usize].kind, Kind::Open)
    }

    /// The openers closer `c` closes.
    fn opens_of(&self, c: u16) -> &[u16] {
        match &self.tokens[c as usize].kind {
            Kind::Close { opens, .. } => opens,
            Kind::Open => &[],
        }
    }

    /// Whether token `c` is a closer of opener `o`.
    fn closes(&self, c: u16, o: u16) -> bool {
        self.opens_of(c).contains(&o)
    }

    /// The openers that count when looking for the closer of `o`: `o` and every opener sharing
    /// a closer with it (`${` and `{` both end at `}`).
    fn family(&self, o: u16) -> Vec<u16> {
        let mut out = vec![o];
        for tok in &self.tokens {
            if let Kind::Close { opens, .. } = &tok.kind
                && opens.contains(&o)
            {
                for &other in opens {
                    if !out.contains(&other) {
                        out.push(other);
                    }
                }
            }
        }
        out
    }

    fn family_closes(&self, c: u16, family: &[u16]) -> bool {
        self.opens_of(c).iter().any(|o| family.contains(o))
    }
}

/// Reads bracket tokens in line windows, outside strings and comments.
struct PairReader<'a> {
    rope: &'a Rope,
    table: &'a Table,
    syntax: Option<&'a mut SyntaxState>,
    scanned: usize,
}

impl PairReader<'_> {
    /// The call's byte budget is used up: nothing more is read and searches end unfound.
    fn spent(&self) -> bool {
        self.scanned >= PAIR_CALL_BUDGET
    }

    /// The tokens of the whole lines from the one holding `from` up to the line holding
    /// `to - 1`, in order.
    fn lines(&mut self, from: usize, to: usize) -> Vec<Tok> {
        if self.spent() {
            return Vec::new();
        }
        let rope = self.rope;
        let first = rope.byte_to_line(from);
        let w0 = rope.line_to_byte(first);
        let region_end = scanned_line_end(rope, w0, to).max(w0 + 1);
        let regions = self
            .syntax
            .as_deref_mut()
            .and_then(|s| s.bracket_regions(w0..region_end, self.table.config.angle_parents));
        let mut scanner = Scanner::new(rope, self.table, regions.as_ref());
        let mut out: Vec<Tok> = Vec::new();
        let mut row = first;
        while row < rope.len_lines() {
            let range = rope.line_range(row);
            if range.start >= to || self.spent() {
                break;
            }
            if !too_long(rope, &range) {
                self.scanned += range.len();
                let table = self.table;
                scanner.line_into(range, &mut |at, t| {
                    out.push((at..at + table.tokens[t as usize].text.len(), t));
                });
            }
            row += 1;
        }
        out
    }

    /// The closer of the opener `o` ending at `after`, looking forward.
    fn find_close(&mut self, o: u16, after: usize) -> Option<Range<usize>> {
        let len = self.rope.len_bytes();
        let family = self.table.family(o);
        let limit = (after + MAX_PAIR_REACH).min(len);
        let mut depth = 1usize;
        let mut at = after;
        while at < limit {
            if self.spent() {
                return None;
            }
            let to = (at + PAIR_STEP).min(limit);
            for (range, t) in self.lines(at, to) {
                if range.start < after {
                    continue;
                }
                if self.table.is_open(t) {
                    if family.contains(&t) {
                        depth += 1;
                    }
                } else if self.table.family_closes(t, &family) {
                    depth -= 1;
                    if depth == 0 {
                        return self.table.closes(t, o).then_some(range);
                    }
                }
            }
            // The first line start at or after `to`.
            let row = self.rope.byte_to_line(to);
            at = if self.rope.line_to_byte(row) >= to {
                to
            } else if row + 1 < self.rope.len_lines() {
                self.rope.line_to_byte(row + 1)
            } else {
                len
            };
        }
        None
    }

    /// The opener of the closer `c` starting at `before`, looking backward.
    fn find_open(&mut self, c: u16, before: usize) -> Option<Range<usize>> {
        let opens = self.table.opens_of(c).to_vec();
        let mut family: Vec<u16> = Vec::new();
        for &o in &opens {
            for f in self.table.family(o) {
                if !family.contains(&f) {
                    family.push(f);
                }
            }
        }
        let floor = before.saturating_sub(MAX_PAIR_REACH);
        let mut depth = 1usize;
        let mut to = before;
        loop {
            if self.spent() {
                return None;
            }
            let from = to.saturating_sub(PAIR_STEP).max(floor);
            for (range, t) in self.lines(from, to).into_iter().rev() {
                if range.end > before {
                    continue;
                }
                if self.table.is_open(t) {
                    if family.contains(&t) {
                        depth -= 1;
                        if depth == 0 {
                            return opens.contains(&t).then_some(range);
                        }
                    }
                } else if self.table.family_closes(t, &family) {
                    depth += 1;
                }
            }
            let start = self.rope.line_to_byte(self.rope.byte_to_line(from));
            if start <= floor || start == 0 {
                return None;
            }
            to = start;
        }
    }
}

/// The pairs having a bracket whose range touches `pos` (a range contains its end), and the
/// one whose touching bracket starts last: `)|(` picks the bracket after the cursor, `((a)|)`
/// the outer pair. VS Code's `matchBracket` reads its pair tree for the same.
pub(crate) fn match_pair(
    cache: &mut BracketCache,
    rope: &Rope,
    syntax: Option<&mut SyntaxState>,
    config: &'static BracketConfig,
    pos: usize,
) -> Option<Pair> {
    let table = cache.table(config);
    if table.tokens.is_empty() || too_big(rope) || pos > rope.len_bytes() {
        return None;
    }
    let mut reader = PairReader {
        rope,
        table: &table,
        syntax,
        scanned: 0,
    };
    let row = rope.byte_to_line(pos);
    let line = rope.line_range(row);
    let mut touching: Vec<Tok> = reader
        .lines(line.start, line.end.max(line.start + 1))
        .into_iter()
        .filter(|(r, _)| r.start <= pos && pos <= r.end && r.start >= line.start)
        .collect();
    // The bracket that starts last first.
    touching.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut found = None;
    for (range, t) in touching {
        let pair = if table.is_open(t) {
            reader
                .find_close(t, range.end)
                .map(|close| (range.clone(), close))
        } else {
            reader
                .find_open(t, range.start)
                .map(|open| (open, range.clone()))
        };
        if pair.is_some() {
            found = pair;
            break;
        }
    }
    let scanned = reader.scanned;
    cache.scanned += scanned;
    found
}

/// The innermost pair around `pos` (`findEnclosingBrackets`): the nearest opener before it
/// that no closer between it and `pos` closes, with its closer.
pub(crate) fn enclosing_pair(
    cache: &mut BracketCache,
    rope: &Rope,
    syntax: Option<&mut SyntaxState>,
    config: &'static BracketConfig,
    pos: usize,
) -> Option<Pair> {
    let table = cache.table(config);
    if table.tokens.is_empty() || too_big(rope) || pos > rope.len_bytes() {
        return None;
    }
    let mut reader = PairReader {
        rope,
        table: &table,
        syntax,
        scanned: 0,
    };
    let floor = pos.saturating_sub(MAX_PAIR_REACH);
    let mut closers: Vec<u16> = Vec::new();
    let mut to = pos;
    let mut found = None;
    'outer: loop {
        if reader.spent() {
            break;
        }
        let from = to.saturating_sub(PAIR_STEP).max(floor);
        let toks = reader.lines(from, to.max(from + 1));
        for (range, t) in toks.into_iter().rev() {
            if range.end > pos {
                continue;
            }
            if !table.is_open(t) {
                closers.push(t);
            } else if let Some(&top) = closers.last() {
                if table.closes(top, t) {
                    closers.pop();
                }
            } else if let Some(close) = reader.find_close(t, range.end)
                && close.start >= pos
            {
                found = Some((range, close));
                break 'outer;
            }
        }
        let start = rope.line_to_byte(rope.byte_to_line(from));
        if start <= floor || start == 0 {
            break;
        }
        to = start;
    }
    let scanned = reader.scanned;
    cache.scanned += scanned;
    found
}

/// The first bracket whose range ends after `pos` (`findNextBracket`, 1.143.0 WB 1480337, AST
/// path `getFirstBracketAfter` WB 1468785), outside strings and comments. A closer that closes
/// no opener is an unexpected bracket in VS Code's tree, which it skips. Deviation (pre-audit
/// T12-08): VS Code reads its pair tree with no distance limit; here the search stops
/// [`MAX_PAIR_REACH`] bytes after `pos` and within [`PAIR_CALL_BUDGET`].
pub(crate) fn next_bracket(
    cache: &mut BracketCache,
    rope: &Rope,
    syntax: Option<&mut SyntaxState>,
    config: &'static BracketConfig,
    pos: usize,
) -> Option<Range<usize>> {
    let table = cache.table(config);
    if table.tokens.is_empty() || too_big(rope) || pos > rope.len_bytes() {
        return None;
    }
    let mut reader = PairReader {
        rope,
        table: &table,
        syntax,
        scanned: 0,
    };
    let len = rope.len_bytes();
    let limit = (pos + MAX_PAIR_REACH).min(len);
    let mut at = rope.line_to_byte(rope.byte_to_line(pos));
    let mut found = None;
    'outer: while at < limit && !reader.spent() {
        let to = (at + PAIR_STEP).min(limit);
        for (range, t) in reader.lines(at, to) {
            if range.end <= pos {
                continue;
            }
            if table.is_open(t) || reader.find_open(t, range.start).is_some() {
                found = Some(range);
                break 'outer;
            }
        }
        // The first line start at or after `to`.
        let row = rope.byte_to_line(to);
        at = if rope.line_to_byte(row) >= to {
            to
        } else if row + 1 < rope.len_lines() {
            rope.line_to_byte(row + 1)
        } else {
            len
        };
    }
    let scanned = reader.scanned;
    cache.scanned += scanned;
    found
}
