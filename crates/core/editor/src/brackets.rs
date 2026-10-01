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
//! the window is read from [`MAX_LOOKBACK`] bytes before it with nothing open, so its depths
//! can differ from VS Code's where a pair opened further back is still open (it is the cost
//! of one read, about [`MAX_LOOKBACK`] bytes of text, once: the checkpoints it lays serve the
//! next frames there, and scrolling on from them is exact again). Whether an opener in the
//! window is closed is looked up in the text after it, up to [`MAX_LOOKAHEAD`] bytes;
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
/// A checkpoint is kept at every this many lines.
pub const CHECKPOINT_LINES: usize = 128;
/// VS Code's parser reads an opener at nesting level 300 (two levels per pair) as text.
pub const MAX_PAIR_DEPTH: usize = 150;
/// Above this the bracket pair tree is off, like syntax (`nv_fs::SYNTAX_SIZE_LIMIT`). (VS Code
/// itself builds no tree for more than 5e6 UTF-16 units; here the window is bounded instead.)
pub const MAX_BRACKET_BYTES: usize = 100 * 1024 * 1024;
/// `bracket-highlighting-${level % 30}`.
const CLASSES: usize = 30;
/// The bracket colours are one class per this many bytes of lookahead per step.
const LOOKAHEAD_STEP: usize = 64 * 1024;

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
        for (&(open, close), is_colorized) in pairs {
            if open.is_empty() || close.is_empty() {
                continue;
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
        Table {
            config,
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
                    if in_window {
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
            let (at, t) = self.found[ix];
            if self.skipped(at) {
                continue;
            }
            if self.table.tokens[t as usize].angle
                && let Some(r) = self.regions
                && r.angles.binary_search(&at).is_err()
            {
                continue;
            }
            m.token(at, t);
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
    if len == 0 || len > MAX_BRACKET_BYTES || table.tokens.is_empty() || range.start >= len {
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
    let mut regions_for = |r: Range<usize>| {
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
    // MAX_LOOKBACK (exact), else an approximate one laid by an earlier far read, else nothing
    // open MAX_LOOKBACK before the window.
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
                p.offset
            }
            _ => {
                cache.approx.clear();
                rope.line_to_byte(rope.byte_to_line(w0 - MAX_LOOKBACK))
            }
        }
    };
    let regions = regions_for(scan_from..w1);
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
    // Openers of the window whose pairs are still open: find where they close.
    let mut at = w1;
    while machine.watched > 0 && at < len && at - w1 < MAX_LOOKAHEAD {
        let to = (at + LOOKAHEAD_STEP).min(len);
        let regions = regions_for(at..to);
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
