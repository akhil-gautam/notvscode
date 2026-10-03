//! Soft wrap: VS Code's monospace line-breaks computer (`createLineBreaksComputer`, the `J3n`
//! loop), as pure functions over one line of text.
use std::cell::Cell;

/// Columns a fullwidth char takes. VS Code measures the font's ratio; notvscode's is fixed.
pub const FULLWIDTH_COLUMNS: u32 = 2;

/// `editor.wordWrapBreakAfterCharacters` (option 151), the default.
pub const BREAK_AFTER: &str = " \t\u{007d}\u{0029}\u{005d}\u{003f}\u{007c}\u{002f}\u{0026}\u{002e}\u{002c}\u{003b}\u{00a2}\u{00b0}\u{2032}\u{2033}\u{2030}\u{2103}\u{3001}\u{3002}\u{ff61}\u{ff64}\u{ffe0}\u{ff0c}\u{ff0e}\u{ff1a}\u{ff1b}\u{ff1f}\u{ff01}\u{ff05}\u{30fb}\u{ff65}\u{309d}\u{309e}\u{30fd}\u{30fe}\u{30fc}\u{30a1}\u{30a3}\u{30a5}\u{30a7}\u{30a9}\u{30c3}\u{30e3}\u{30e5}\u{30e7}\u{30ee}\u{30f5}\u{30f6}\u{3041}\u{3043}\u{3045}\u{3047}\u{3049}\u{3063}\u{3083}\u{3085}\u{3087}\u{308e}\u{3095}\u{3096}\u{31f0}\u{31f1}\u{31f2}\u{31f3}\u{31f4}\u{31f5}\u{31f6}\u{31f7}\u{31f8}\u{31f9}\u{31fa}\u{31fb}\u{31fc}\u{31fd}\u{31fe}\u{31ff}\u{3005}\u{303b}\u{ff67}\u{ff68}\u{ff69}\u{ff6a}\u{ff6b}\u{ff6c}\u{ff6d}\u{ff6e}\u{ff6f}\u{ff70}\u{201d}\u{3009}\u{300b}\u{300d}\u{300f}\u{3011}\u{3015}\u{ff09}\u{ff3d}\u{ff5d}\u{ff63}";

/// `editor.wordWrapBreakBeforeCharacters` (option 152), the default.
pub const BREAK_BEFORE: &str = "\u{0028}\u{005b}\u{007b}\u{2018}\u{201c}\u{3008}\u{300a}\u{300c}\u{300e}\u{3010}\u{3014}\u{ff08}\u{ff3b}\u{ff5b}\u{ff62}\u{00a3}\u{00a5}\u{ff04}\u{ffe1}\u{ffe5}\u{002b}\u{ff0b}";

/// Columns saturate here so a 10 MB line cannot overflow `u32`.
const COLUMN_CAP: u32 = u32::MAX / 2;

/// `editor.wrappingIndent` (option 156).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapIndent {
    None,
    Same,
    Indent,
    DeepIndent,
}

/// `editor.wordBreak` (option 147).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordBreak {
    Normal,
    KeepAll,
}

/// How lines wrap: at `column` visible columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrapSpec {
    pub column: u32,
    pub indent: WrapIndent,
    pub word_break: WordBreak,
    pub tab_size: u32,
}

/// Where a line breaks: the byte offsets at which a continuation row starts, and the columns
/// those rows are indented by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineBreaks {
    /// Strictly increasing, each on a char boundary, each in `1..text.len()`.
    pub offsets: Vec<u32>,
    /// The visible column of the line at each break (`breakOffsetsVisibleColumn`): where the
    /// continuation row's tab stops start, whatever its wrap indent.
    pub cols: Vec<u32>,
    pub indent: u32,
}

thread_local! {
    static SCANS: Cell<u64> = const { Cell::new(0) };
}

/// How many lines [`compute_breaks`] scanned on this thread (tests check the cheap exits).
pub fn scans() -> u64 {
    SCANS.with(Cell::get)
}

/// The class of every char below 256 (the bundle's first table), and the sorted members of
/// the two break sets above that.
struct Classes {
    latin: [u8; 256],
    other: Vec<(char, u8)>,
}

fn classes() -> &'static Classes {
    static CLASSES: std::sync::OnceLock<Classes> = std::sync::OnceLock::new();
    CLASSES.get_or_init(|| {
        let mut latin = [0u8; 256];
        let mut other = Vec::new();
        for (set, class) in [(BREAK_BEFORE, 1u8), (BREAK_AFTER, 2)] {
            for c in set.chars() {
                if (c as u32) < 256 {
                    latin[c as usize] = class;
                } else {
                    other.retain(|(o, _)| *o != c);
                    other.push((c, class));
                }
            }
        }
        other.sort();
        Classes { latin, other }
    })
}

/// 0 other, 1 break-before, 2 break-after, 3 CJK: the bundle's `dBi.get`. Below 256 the table
/// (which holds `¢ ° £ ¥` too); then the CJK ranges, so the break-after members inside them
/// (`ー` and the small kana) are 3; then the break sets. The after set wins over the before
/// set where both name a char.
pub fn char_class(c: char) -> u8 {
    let classes = classes();
    if (c as u32) < 256 {
        return classes.latin[c as usize];
    }
    if matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}') {
        return 3;
    }
    match classes.other.binary_search_by_key(&c, |(o, _)| *o) {
        Ok(i) => classes.other[i].1,
        Err(_) => 0,
    }
}

/// `YS`: chars drawn two columns wide.
pub fn is_fullwidth(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff01}'..='\u{ff5e}' | '\u{ffe0}'..='\u{ffe6}')
}

/// `r0e` with two-cell fullwidth chars: the width of `c` placed at visible column `col`.
pub fn char_columns(c: char, col: u32, tab_size: u32) -> u32 {
    let tab = tab_size.max(1);
    if c == '\t' {
        tab - col % tab
    } else if is_fullwidth(c) || (c as u32) < 0x20 || (c as u32) > 0xffff {
        FULLWIDTH_COLUMNS
    } else {
        1
    }
}

/// `mBi`: whether a row may start at `cur` after `prev`.
pub fn can_break(prev: char, cur: char, keep_all: bool) -> bool {
    can_break_class(char_class(prev), cur, char_class(cur), keep_all)
}

fn can_break_class(prev: u8, cur: char, class: u8, keep_all: bool) -> bool {
    cur != ' '
        && ((prev == 2 && class != 2)
            || (prev != 1 && class == 1)
            || (!keep_all && prev == 3 && class != 2)
            || (!keep_all && class == 3 && prev != 1))
}

/// `MVo`: the columns a continuation row is indented by.
pub fn wrap_indent_columns(text: &str, spec: &WrapSpec) -> u32 {
    if spec.indent == WrapIndent::None {
        return 0;
    }
    let tab = spec.tab_size.max(1);
    let mut indent = 0u32;
    let mut blank = true;
    for c in text.chars() {
        match c {
            ' ' => indent = indent.saturating_add(1).min(COLUMN_CAP),
            '\t' => indent = indent.saturating_add(tab - indent % tab).min(COLUMN_CAP),
            _ => {
                blank = false;
                break;
            }
        }
    }
    if blank {
        return 0;
    }
    let next_stop = |s: u32| s.saturating_add(tab - s % tab);
    match spec.indent {
        WrapIndent::Indent => indent = next_stop(indent),
        WrapIndent::DeepIndent => indent = next_stop(next_stop(indent)),
        WrapIndent::None | WrapIndent::Same => {}
    }
    if indent.saturating_add(2) > spec.column {
        0
    } else {
        indent
    }
}

/// `J3n`: where the line `text` breaks. `None` when it fits (or `spec.column` is below 1).
pub fn compute_breaks(text: &str, spec: &WrapSpec) -> Option<LineBreaks> {
    if spec.column < 1 {
        return None;
    }
    let tab = spec.tab_size.max(1);
    // Every char takes at most `max(tab, 2)` columns, and a char takes at least a byte.
    if (text.len() as u64) * u64::from(tab.max(FULLWIDTH_COLUMNS)) <= u64::from(spec.column) {
        return None;
    }
    SCANS.with(|s| s.set(s.get() + 1));
    let indent = wrap_indent_columns(text, spec);
    let after_indent = spec.column - indent;
    let keep_all = spec.word_break == WordBreak::KeepAll;
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    let mut col = char_columns(first, 0, tab);
    let mut prev_class = char_class(first);
    let mut limit = spec.column;
    // The last break opportunity (0: none) and the column before it.
    let (mut cand, mut cand_col) = (0usize, 0u32);
    let mut last_break = 0usize;
    let mut offsets = Vec::new();
    let mut cols = Vec::new();
    for (i, c) in chars {
        let class = char_class(c);
        if can_break_class(prev_class, c, class, keep_all) {
            cand = i;
            cand_col = col;
        }
        let width = char_columns(c, col, tab);
        col = col.saturating_add(width).min(COLUMN_CAP);
        if col > limit {
            if cand == 0 || col - cand_col > after_indent {
                cand = i;
                cand_col = col.saturating_sub(width);
            }
            if cand > last_break {
                offsets.push(cand as u32);
                cols.push(cand_col);
                last_break = cand;
                limit = cand_col.saturating_add(after_indent);
                cand = 0;
            }
        }
        prev_class = class;
    }
    (!offsets.is_empty()).then_some(LineBreaks {
        offsets,
        cols,
        indent,
    })
}
