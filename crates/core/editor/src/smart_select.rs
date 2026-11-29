//! Expand and Shrink Selection (VS Code `SmartSelectController`, WB 1.143.0 ~3650753): the
//! ranges around a position that Expand walks outwards through. External ranges (LSP
//! `textDocument/selectionRange` or syntax tree ancestors) are merged with the editor's own
//! (subword, word via language word definition, whitespace-only line, whole text); when no
//! external ranges exist, the bracket provider joins in. Offsets are bytes of the text.
use crate::word_definition;
use nv_text::{Bias, Rope, SelRange, Selections};
use std::ops::Range;

/// Maximum bytes scanned from each end of a line for whitespace expansions (T13-10 deviation).
const MAX_WS_SCAN: usize = 10_000;
/// Bytes sliced on each side of the cursor when looking up the word on a long line.
/// 500 UTF-16 code units are at most 1500 UTF-8 bytes, so 2048 bytes on each side covers
/// `word_definition::word_at`'s 1000-UTF-16-unit window with margin while staying O(1).
const WORD_SLICE_RADIUS: usize = 2048;

/// `editor.smartSelect.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub select_subwords: bool,
    pub select_leading_and_trailing_whitespace: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            select_subwords: true,
            select_leading_and_trailing_whitespace: true,
        }
    }
}

/// `_addInWordRanges`: the hump or `_`/`-` separated part of the word `word` (slice-relative
/// bytes) that the slice-relative column `pos` is in.
fn in_word(text: &str, word: Range<usize>, pos: usize) -> Option<Range<usize>> {
    let chars: Vec<(usize, char)> = text[word.clone()]
        .char_indices()
        .map(|(i, c)| (word.start + i, c))
        .collect();
    let a = chars
        .iter()
        .position(|(i, _)| *i >= pos)
        .unwrap_or(chars.len());
    // The word's last position is a valid cursor but holds no character.
    let mut c = a as isize;
    let mut l = a;
    let mut u = '\0';
    let at = |i: usize| chars.get(i).map(|(_, ch)| *ch);
    while c >= 0 {
        let Some(p) = at(c as usize) else {
            c -= 1;
            continue;
        };
        if c as usize != a && (p == '_' || p == '-') {
            break;
        }
        if p.is_ascii_lowercase() && u.is_ascii_uppercase() {
            break;
        }
        u = p;
        c -= 1;
    }
    c += 1;
    while l < chars.len() {
        let p = chars[l].1;
        if p.is_ascii_uppercase() && u.is_ascii_lowercase() {
            break;
        }
        if p == '_' || p == '-' {
            break;
        }
        u = p;
        l += 1;
    }
    let (c, l) = (c as usize, l);
    if c >= l {
        return None;
    }
    let end = chars.get(l).map_or(word.end, |(i, _)| *i);
    Some(chars[c].0..end)
}

/// The editor's own chain at `pos` under `language_id`'s word definition (G-02 / T13-09),
/// innermost first and not yet filtered: the subword, the word, a whitespace-only line, and
/// the whole text.
pub fn builtin_for_language(
    rope: &Rope,
    pos: usize,
    language_id: &str,
    subwords: bool,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let row = rope.byte_to_line(pos);
    let line = rope.line_range(row);
    let clamped = pos.clamp(line.start, line.end);
    // Slice at most ±WORD_SLICE_RADIUS around `clamped` so huge lines stay O(1).
    let slice_start = if clamped.saturating_sub(line.start) > WORD_SLICE_RADIUS {
        rope.clip(clamped - WORD_SLICE_RADIUS, Bias::Left)
            .max(line.start)
    } else {
        line.start
    };
    let slice_end = if line.end.saturating_sub(clamped) > WORD_SLICE_RADIUS {
        rope.clip(clamped + WORD_SLICE_RADIUS, Bias::Right)
            .min(line.end)
    } else {
        line.end
    };
    let text = rope.slice(slice_start..slice_end);
    let col = clamped - slice_start;
    if let Some(w) = word_definition::word_at(&text, col, language_id) {
        let word = slice_start + w.start..slice_start + w.end;
        if subwords && let Some(r) = in_word(&text, w, col) {
            out.push(slice_start + r.start..slice_start + r.end);
        }
        out.push(word);
    }
    if !line.is_empty() && line.len() <= MAX_WS_SCAN {
        let full = rope.line_text(row);
        if first_non_blank(&full).is_none() {
            out.push(line);
        }
    }
    out.push(0..rope.len_bytes());
    out
}

/// The editor's own chain at `pos` using the default word definition (`plaintext`).
pub fn builtin(rope: &Rope, pos: usize, _separators: &str, subwords: bool) -> Vec<Range<usize>> {
    builtin_for_language(rope, pos, "plaintext", subwords)
}

/// The byte of the first character that is not a space or a tab (`getLineFirstNonWhitespaceColumn`
/// does not count other Unicode whitespace as blank); `None` for a blank line.
fn first_non_blank(text: &str) -> Option<usize> {
    text.find(|c| c != ' ' && c != '\t')
}

/// The byte after the last character that is not a space or a tab; `None` for a blank line.
fn last_non_blank(text: &str) -> Option<usize> {
    text.rfind(|c| c != ' ' && c != '\t')
        .map(|i| i + text[i..].chars().next().map_or(1, char::len_utf8))
}

/// First non-whitespace byte offset within `row`, scanning at most `MAX_WS_SCAN` bytes.
fn first_non_blank_in(rope: &Rope, row: usize) -> Option<usize> {
    let line = rope.line_range(row);
    let end = if line.len() > MAX_WS_SCAN {
        rope.clip(line.start + MAX_WS_SCAN, Bias::Left)
            .max(line.start)
    } else {
        line.end
    };
    first_non_blank(&rope.slice(line.start..end))
}

/// Last non-whitespace end byte offset within `row`, scanning at most `MAX_WS_SCAN` bytes
/// from the end of the line.
fn last_non_blank_in(rope: &Rope, row: usize) -> Option<usize> {
    let line = rope.line_range(row);
    let start = if line.len() > MAX_WS_SCAN {
        rope.clip(line.end - MAX_WS_SCAN, Bias::Right).min(line.end)
    } else {
        line.start
    };
    last_non_blank(&rope.slice(start..line.end)).map(|col| (start - line.start) + col)
}

fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// `C5o` for one position using `language_id`'s word definition: `extra` (external ranges)
/// and the editor's own ranges that hold `pos`, innermost first, each strictly larger than
/// the one before; with `select_leading_and_trailing_whitespace`, a range between two lines'
/// ends is first tried without and then with the whitespace around the lines it covers.
pub fn chain_for_language(
    rope: &Rope,
    pos: usize,
    extra: &[Range<usize>],
    language_id: &str,
    options: Options,
) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = extra
        .iter()
        .cloned()
        .chain(builtin_for_language(
            rope,
            pos,
            language_id,
            options.select_subwords,
        ))
        .filter(|r| r.start <= pos && pos <= r.end)
        .collect();
    // Later starts first, then earlier ends.
    all.sort_by(|a, b| b.start.cmp(&a.start).then(a.end.cmp(&b.end)));
    let mut l: Vec<Range<usize>> = Vec::new();
    for m in all {
        if l.last().is_none_or(|u| contains(&m, u) && m != *u) {
            l.push(m);
        }
    }
    if !options.select_leading_and_trailing_whitespace || l.is_empty() {
        return l;
    }
    let mut p = vec![l[0].clone()];
    // A position as the bundle's (line, column) with column 0 for a blank line's first and last
    // non-blank column: a range that starts there starts before the line.
    let to_pos = |at: usize| {
        let row = rope.byte_to_line(at);
        (row, at - rope.line_range(row).start + 1)
    };
    let within = |outer: &((usize, usize), (usize, usize)),
                  inner: &((usize, usize), (usize, usize))| {
        outer.0 <= inner.0 && inner.1 <= outer.1
    };
    let tuple = |r: &Range<usize>| (to_pos(r.start), to_pos(r.end));
    for i in 1..l.len() {
        let (g, f) = (&l[i - 1], &l[i]);
        let (g_start, g_end) = (rope.byte_to_line(g.start), rope.byte_to_line(g.end));
        if g_start != rope.byte_to_line(f.start) || g_end != rope.byte_to_line(f.end) {
            let start_line = rope.line_range(g_start);
            let end_line = rope.line_range(g_end);
            // T13-10: lines longer than MAX_WS_SCAN with no non-ws in the scan window get no
            // whitespace expansions.
            let first_col = first_non_blank_in(rope, g_start).map_or(0, |c| c + 1);
            let last_col = last_non_blank_in(rope, g_end).map_or(0, |c| c + 1);
            let skip_ws = (start_line.len() > MAX_WS_SCAN && first_col == 0)
                || (end_line.len() > MAX_WS_SCAN && last_col == 0);
            if !skip_ws {
                let v = ((g_start, first_col), (g_end, last_col));
                let (gt, ft) = (tuple(g), tuple(f));
                let to_offset =
                    |(row, col): (usize, usize)| rope.line_range(row).start + col.saturating_sub(1);
                if within(&v, &gt) && v != gt && within(&ft, &v) && v != ft {
                    p.push(to_offset(v.0)..to_offset(v.1));
                }
                let b = ((g_start, 1), (g_end, end_line.len() + 1));
                if within(&b, &gt) && b != v && within(&ft, &b) && b != ft {
                    p.push(to_offset(b.0)..to_offset(b.1));
                }
            }
        }
        p.push(f.clone());
    }
    p
}

/// `C5o` for one position using the default word definition (`plaintext`).
pub fn chain(
    rope: &Rope,
    pos: usize,
    extra: &[Range<usize>],
    _separators: &str,
    options: Options,
) -> Vec<Range<usize>> {
    chain_for_language(rope, pos, extra, "plaintext", options)
}

/// One selection's walk through its chain (`Z4i`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walker {
    index: usize,
    ranges: Vec<Range<usize>>,
}

impl Walker {
    /// The selection `selection`, then the ranges of `chain` that hold all of it.
    pub fn new(selection: Range<usize>, chain: Vec<Range<usize>>) -> Walker {
        let mut ranges = vec![selection.clone()];
        ranges.extend(chain.into_iter().filter(|r| contains(r, &selection)));
        Walker { index: 0, ranges }
    }

    /// One step outwards (`forward`) or back in, over ranges equal to the current one.
    pub fn step(&mut self, forward: bool) {
        loop {
            let next = if forward {
                self.index + 1
            } else {
                match self.index.checked_sub(1) {
                    Some(n) => n,
                    None => return,
                }
            };
            if next >= self.ranges.len() {
                return;
            }
            let same = self.ranges[next] == self.ranges[self.index];
            self.index = next;
            if !same {
                return;
            }
        }
    }

    pub fn current(&self) -> Range<usize> {
        self.ranges[self.index].clone()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SmartSelectState {
    version: u64,
    selections: Selections,
    walkers: Vec<Walker>,
}

impl crate::Editor {
    /// Ancestor byte ranges from the syntax tree at `pos`, innermost first.
    fn tree_selection_ranges(&mut self, pos: usize) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut slot = self.syntax.borrow_mut();
        if let Some(syntax) = slot.as_mut()
            && let Some(tree) = syntax.tree()
        {
            let mut node = tree.root_node().descendant_for_byte_range(pos, pos);
            while let Some(n) = node {
                out.push(n.start_byte()..n.end_byte());
                node = n.parent();
            }
        }
        out
    }

    /// Expand (`forward`) or shrink every selection one step along its chain.
    pub fn smart_select(&mut self, forward: bool) {
        let version = self.version();
        let mut walkers = match self.smart_select.take() {
            Some(state) if state.version == version && state.selections == self.selections => {
                state.walkers
            }
            _ => {
                let rope = self.rope();
                let lang_id = self.language.id;
                let opts = Options {
                    select_subwords: self.options.smart_select_subwords,
                    select_leading_and_trailing_whitespace: self
                        .options
                        .smart_select_leading_trailing_whitespace,
                };
                let external = self
                    .external_selection_ranges
                    .as_ref()
                    .filter(|(v, _)| *v == version)
                    .map(|(_, chains)| chains.clone());
                let current: Vec<(Range<usize>, usize)> = self
                    .selections
                    .ranges()
                    .iter()
                    .map(|r| (r.range(), r.head))
                    .collect();
                current
                    .into_iter()
                    .enumerate()
                    .map(|(i, (sel, head))| {
                        // External LSP ranges take priority; then syntax tree ancestors (T13-11);
                        // only when neither has any range containing `head` does the bracket
                        // provider run.
                        let ext: Vec<Range<usize>> = external
                            .as_ref()
                            .and_then(|chains| chains.get(i))
                            .map(|c| {
                                c.iter()
                                    .filter(|r| r.start <= head && head <= r.end)
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        let extra = if !ext.is_empty() {
                            ext
                        } else {
                            let tree: Vec<Range<usize>> = self
                                .tree_selection_ranges(head)
                                .into_iter()
                                .filter(|r| r.start <= head && head <= r.end)
                                .collect();
                            if !tree.is_empty() {
                                tree
                            } else {
                                self.bracket_ranges(head)
                            }
                        };
                        let ranges = chain_for_language(&rope, head, &extra, lang_id, opts);
                        Walker::new(sel, ranges)
                    })
                    .collect()
            }
        };
        for w in &mut walkers {
            w.step(forward);
        }
        let primary = self.selections.primary_index();
        let ranges: Vec<SelRange> = walkers
            .iter()
            .map(|w| {
                let r = w.current();
                SelRange::new(r.start, r.end)
            })
            .collect();
        self.selections = Selections::from_ranges(ranges, primary);
        self.smart_select = Some(SmartSelectState {
            version: self.version(),
            selections: self.selections.clone(),
            walkers,
        });
    }

    /// 7D feeds the server's `textDocument/selectionRange` result for the selection heads:
    /// one chain of byte ranges per selection, valid at buffer `version`. `smart_select`
    /// uses it only while `self.version() == version`.
    pub fn set_external_selection_ranges(&mut self, version: u64, chains: Vec<Vec<Range<usize>>>) {
        self.external_selection_ranges = Some((version, chains));
    }
}

pub(crate) fn expand(
    ed: &mut crate::Editor,
    _: &nv_command::Args,
) -> Result<(), crate::EditorError> {
    ed.smart_select(true);
    Ok(())
}

pub(crate) fn shrink(
    ed: &mut crate::Editor,
    _: &nv_command::Args,
) -> Result<(), crate::EditorError> {
    ed.smart_select(false);
    Ok(())
}
