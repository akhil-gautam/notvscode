//! Expand and Shrink Selection (VS Code `SmartSelectController`): the ranges around a
//! position that Expand walks outwards through. A language server's chain (if any) is merged
//! with the editor's own: the subword, the word, a blank line and the whole text. Offsets are
//! bytes of the text.
use crate::words;
use nv_text::Rope;
use std::ops::Range;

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

/// `_addInWordRanges`: the hump or `_`/`-` separated part of the word `word` (line-relative
/// bytes) that the line-relative column `pos` is in.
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
        if p.is_lowercase() && u.is_uppercase() {
            break;
        }
        u = p;
        c -= 1;
    }
    c += 1;
    while l < chars.len() {
        let p = chars[l].1;
        if p.is_uppercase() && u.is_lowercase() {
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

/// The editor's own chain at `pos`, innermost first and not yet filtered: the subword, the
/// word, the whole line when it is only whitespace, and the whole text.
pub fn builtin(rope: &Rope, pos: usize, separators: &str, subwords: bool) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let row = rope.byte_to_line(pos);
    let line = rope.line_range(row);
    let text = rope.line_text(row);
    let col = pos.saturating_sub(line.start).min(text.len());
    if let Some(w) = words::word_at(&text, col, separators) {
        let word = line.start + w.start..line.start + w.end;
        if subwords && let Some(r) = in_word(&text, w, col) {
            out.push(line.start + r.start..line.start + r.end);
        }
        out.push(word);
    }
    if !text.is_empty() && first_non_blank(&text).is_none() {
        out.push(line.clone());
    }
    out.push(0..rope.len_bytes());
    out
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

fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// `C5o` for one position: `extra` (a server's chain) and the editor's own ranges that hold
/// `pos`, innermost first, each strictly larger than the one before; with
/// `select_leading_and_trailing_whitespace`, a range between two lines' ends is first
/// tried without and then with the whitespace around the lines it covers.
pub fn chain(
    rope: &Rope,
    pos: usize,
    extra: &[Range<usize>],
    separators: &str,
    options: Options,
) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = extra
        .iter()
        .cloned()
        .chain(builtin(rope, pos, separators, options.select_subwords))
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
    let pos = |at: usize| {
        let row = rope.byte_to_line(at);
        (row, at - rope.line_range(row).start + 1)
    };
    let within = |outer: &((usize, usize), (usize, usize)),
                  inner: &((usize, usize), (usize, usize))| {
        outer.0 <= inner.0 && inner.1 <= outer.1
    };
    let tuple = |r: &Range<usize>| (pos(r.start), pos(r.end));
    for i in 1..l.len() {
        let (g, f) = (&l[i - 1], &l[i]);
        let (g_start, g_end) = (rope.byte_to_line(g.start), rope.byte_to_line(g.end));
        if g_start != rope.byte_to_line(f.start) || g_end != rope.byte_to_line(f.end) {
            let first = rope.line_text(g_start);
            let last = rope.line_text(g_end);
            // 1-based columns, 0 when the line is blank.
            let first_col = first_non_blank(&first).map_or(0, |c| c + 1);
            let last_col = last_non_blank(&last).map_or(0, |c| c + 1);
            let v = ((g_start, first_col), (g_end, last_col));
            let (gt, ft) = (tuple(g), tuple(f));
            let to_offset =
                |(row, col): (usize, usize)| rope.line_range(row).start + col.saturating_sub(1);
            if within(&v, &gt) && v != gt && within(&ft, &v) && v != ft {
                p.push(to_offset(v.0)..to_offset(v.1));
            }
            let b = ((g_start, 1), (g_end, rope.line_text(g_end).len() + 1));
            if within(&b, &gt) && b != v && within(&ft, &b) && b != ft {
                p.push(to_offset(b.0)..to_offset(b.1));
            }
        }
        p.push(f.clone());
    }
    p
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
