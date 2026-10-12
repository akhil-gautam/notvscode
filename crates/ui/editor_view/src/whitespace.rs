//! Render whitespace (VS Code's SVG overlay `xKt`): which blanks of a row get a mark, and the
//! circle and arrow shapes. Positions are in pixels.
use nv_settings::RenderWhitespace;
use std::ops::Range;

/// A blank to mark: its byte index in the row's buffer content, and whether it is a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WsMark {
    pub index: usize,
    pub tab: bool,
}

/// `_applyRenderWhitespace`'s choice of blanks for one row. `selected` are byte ranges of
/// `content` (any order); `continues` is [`nv_display::DisplayLine::continues`].
pub fn whitespace_marks(
    content: &str,
    mode: RenderWhitespace,
    selected: &[Range<usize>],
    continues: bool,
) -> Vec<WsMark> {
    if mode == RenderWhitespace::None
        || (mode == RenderWhitespace::Selection && selected.is_empty())
        || (mode == RenderWhitespace::Trailing && continues)
    {
        return Vec::new();
    }
    let bytes = content.as_bytes();
    let len = bytes.len();
    let blank = |b: u8| b == b' ' || b == b'\t';
    // `M` and `F`: the first and last char that is not a blank; an all-blank line has both at
    // its end, and every blank of it is drawn.
    let first = bytes.iter().position(|&b| !blank(b));
    let (all_blank, first, last) = match first {
        None => (true, len, len),
        Some(f) => (
            false,
            f,
            bytes.iter().rposition(|&b| !blank(b)).unwrap_or(f),
        ),
    };
    let pieces = sorted_pieces(selected);
    let boundary = mode == RenderWhitespace::Boundary;
    let trailing = mode == RenderWhitespace::Trailing;
    let mut out = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if !blank(b) || (trailing && !all_blank && i <= last) {
            continue;
        }
        if boundary && i >= first && i <= last && b == b' ' {
            let before = if i > 0 { bytes[i - 1] } else { 0 };
            let after = bytes.get(i + 1).copied().unwrap_or(0);
            if before != b' ' && after != b' ' {
                continue;
            }
        }
        if boundary && continues && i + 1 == len {
            let before = if i > 0 { bytes[i - 1] } else { 0 };
            if b == b' ' && before != b' ' && before != b'\t' {
                continue;
            }
        }
        if mode == RenderWhitespace::Selection && !pieces.iter().any(|p| p.contains(&i)) {
            continue;
        }
        out.push(WsMark {
            index: i,
            tab: b == b'\t',
        });
    }
    out
}

/// Non-empty pieces, sorted and merged where they touch.
fn sorted_pieces(selected: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut pieces: Vec<Range<usize>> = selected
        .iter()
        .filter(|r| r.start < r.end)
        .cloned()
        .collect();
    pieces.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(pieces.len());
    for p in pieces {
        match out.last_mut() {
            Some(last) if p.start <= last.end => last.end = last.end.max(p.end),
            _ => out.push(p),
        }
    }
    out
}

/// `Number(x.toFixed(2))`.
fn round2(x: f32) -> f32 {
    ((f64::from(x) * 100.0).round() / 100.0) as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
}

/// `_renderCircle`: the mark of a space whose left edge is at `left`.
pub fn circle(line_height: f32, space_width: f32, left: f32) -> Circle {
    Circle {
        cx: round2(left + space_width / 2.0),
        cy: line_height / 2.0,
        r: round2(space_width / 7.0),
    }
}

/// `_renderArrow`: the ten points of the arrow of a tab whose left edge is at `left`, with the
/// row's top at y 0.
pub fn arrow(line_height: f32, space_width: f32, left: f32) -> [(f32, f32); 10] {
    let e = space_width;
    let i = e / 7.0;
    let (cy, a) = (line_height / 2.0, left);
    let c = (0.0, i / 2.0);
    let l = (100.0 / 125.0 * e, c.1);
    let u = (l.0 - 0.2 * l.0, l.1 + 0.2 * l.0);
    let p = (u.0 + 0.1 * l.0, u.1 + 0.1 * l.0);
    let m = (p.0 + 0.35 * l.0, p.1 - 0.35 * l.0);
    [
        c,
        l,
        u,
        p,
        m,
        (m.0, -m.1),
        (p.0, -p.1),
        (u.0, -u.1),
        (l.0, -l.1),
        (c.0, -c.1),
    ]
    .map(|(x, y)| (a + x, cy + y))
}

/// A blank's mark: its left edge in pixels from the editor's left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WhitespaceGlyph {
    pub x: f32,
    pub tab: bool,
}

/// The marks of one planned row.
#[derive(Clone, Debug, PartialEq)]
pub struct WhitespaceRow {
    pub row: u32,
    pub y: f32,
    pub glyphs: Vec<WhitespaceGlyph>,
}

/// What the plan needs for render whitespace; `mode` `None` plans nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WhitespaceOptions {
    pub mode: RenderWhitespace,
    /// The advance of a space as shaped.
    pub space_width: f32,
}

impl Default for WhitespaceOptions {
    fn default() -> Self {
        Self {
            mode: RenderWhitespace::None,
            space_width: 0.0,
        }
    }
}

/// What a planned frame's marks depend on: a frame with the same key reuses the last frame's
/// (blink, hover and cursor frames change none of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhitespaceKey {
    version: u64,
    display: u64,
    mode: RenderWhitespace,
    /// `origin_x`, `digit_width`, `line_height` and `space_width`, as bits.
    sizes: [u32; 4],
    /// The visible rows and their y, hashed.
    rows: u64,
    /// The selections, hashed: only `selection` mode reads them.
    selections: u64,
    /// Inline decorations move the marks right of them without an edit.
    injections: u64,
}

impl WhitespaceKey {
    pub(crate) fn new(
        version: u64,
        display: u64,
        mode: RenderWhitespace,
        sizes: [f32; 4],
        rows: u64,
        selections: u64,
        injections: u64,
    ) -> Self {
        Self {
            version,
            display,
            mode,
            sizes: sizes.map(f32::to_bits),
            rows,
            selections,
            injections,
        }
    }
}

/// The last frame's marks and how many frames built them. Shared by the view and the plan
/// (the plan is built from a shared reference).
#[derive(Debug, Default)]
pub struct WhitespaceCache {
    last: std::cell::RefCell<Option<(WhitespaceKey, std::rc::Rc<[WhitespaceRow]>)>>,
    builds: std::cell::Cell<usize>,
}

/// A cache is equal to itself only (a `ViewState` holds a shared one).
impl PartialEq for WhitespaceCache {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl WhitespaceCache {
    /// The marks for `key`: the last ones when the key is the same, else `build`'s.
    pub(crate) fn rows(
        &self,
        key: WhitespaceKey,
        build: impl FnOnce() -> Vec<WhitespaceRow>,
    ) -> std::rc::Rc<[WhitespaceRow]> {
        if let Some((k, rows)) = &*self.last.borrow()
            && *k == key
        {
            return rows.clone();
        }
        self.builds.set(self.builds.get() + 1);
        let rows: std::rc::Rc<[WhitespaceRow]> = build().into();
        *self.last.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    /// How many times the marks were built.
    pub fn builds(&self) -> usize {
        self.builds.get()
    }

    /// Forget the marks (a new style may shape the blanks differently).
    pub fn clear(&self) {
        *self.last.borrow_mut() = None;
    }
}
