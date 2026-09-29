use crate::TextError;
use ropey::LineType;
use std::{borrow::Cow, fmt, io::Write, ops::Range};

const LT: LineType = LineType::LF_CR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bias {
    Left,
    Right,
}

/// Rope newtype: the only place ropey is named. Positions are byte offsets.
/// Line metric is LF / CRLF / lone CR (VS Code semantics), never LS/PS/NEL.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Rope(ropey::Rope);

impl fmt::Debug for Rope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rope({:?})", self.to_string())
    }
}

impl fmt::Display for Rope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.0.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

impl Rope {
    pub fn new() -> Self {
        Self(ropey::Rope::new())
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        Self(ropey::Rope::from_str(s))
    }

    pub fn len_bytes(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.len() == 0
    }
    pub fn len_lines(&self) -> usize {
        self.0.len_lines(LT)
    }

    pub fn line_to_byte(&self, row: usize) -> usize {
        let row = row.min(self.len_lines().saturating_sub(1));
        self.0.line_to_byte_idx(row, LT)
    }

    pub fn byte_to_line(&self, byte: usize) -> usize {
        let byte = byte.min(self.len_bytes());
        self.0.byte_to_line_idx(byte, LT)
    }

    /// Byte range of `row` excluding its terminator.
    /// An out-of-range `row` returns the last line's range.
    pub fn line_range(&self, row: usize) -> Range<usize> {
        let start = self.line_to_byte(row);
        let end_incl = if row.saturating_add(1) < self.len_lines() {
            self.line_to_byte(row + 1)
        } else {
            self.len_bytes()
        };
        let mut end = end_incl;
        // strip "\r\n", "\n" or "\r"
        if end > start && self.byte_at(end - 1) == b'\n' {
            end -= 1;
        }
        if end > start && self.byte_at(end - 1) == b'\r' {
            end -= 1;
        }
        start..end
    }

    pub fn line_text(&self, row: usize) -> Cow<'_, str> {
        self.slice(self.line_range(row))
    }

    /// Clamp `range` to the rope and clip both ends outward to valid boundaries,
    /// so ropey's panicking `slice` never sees bad input.
    fn clip_range(&self, range: Range<usize>) -> Range<usize> {
        let len = self.len_bytes();
        let start = self.clip(range.start.min(len), Bias::Left);
        let end = self.clip(range.end.min(len).max(start), Bias::Right);
        start..end
    }

    pub fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        Cow::from(self.0.slice(self.clip_range(range)))
    }

    pub fn chunks_in(&self, range: Range<usize>) -> impl Iterator<Item = &str> {
        self.0.slice(self.clip_range(range)).chunks()
    }

    fn byte_at(&self, byte: usize) -> u8 {
        self.0.byte(byte)
    }

    /// Char boundary that does not split a `\r\n` pair.
    pub fn is_boundary(&self, byte: usize) -> bool {
        let len = self.len_bytes();
        if byte > len {
            return false;
        }
        if byte == 0 || byte == len {
            return true;
        }
        if !self.0.is_char_boundary(byte) {
            return false;
        }
        !(self.byte_at(byte - 1) == b'\r' && self.byte_at(byte) == b'\n')
    }

    pub fn clip(&self, byte: usize, bias: Bias) -> usize {
        let mut b = byte.min(self.len_bytes());
        while !self.is_boundary(b) {
            match bias {
                Bias::Left => b -= 1,
                Bias::Right => b += 1,
            }
        }
        b
    }

    pub fn insert(&mut self, at: usize, text: &str) -> Result<(), TextError> {
        if !self.is_boundary(at) {
            return Err(TextError::InvalidOffset(at));
        }
        self.0.insert(at, text);
        Ok(())
    }

    pub fn remove(&mut self, range: Range<usize>) -> Result<(), TextError> {
        if range.start > range.end || !self.is_boundary(range.start) || !self.is_boundary(range.end)
        {
            return Err(TextError::InvalidRange(range));
        }
        self.0.remove(range);
        Ok(())
    }

    fn is_char_boundary(&self, byte: usize) -> bool {
        byte <= self.len_bytes() && self.0.is_char_boundary(byte)
    }

    /// Like [`Rope::insert`] but only requires a char boundary: `at` may sit between `\r` and
    /// `\n`. For `ChangeSet::apply`, where an edit (or its inverse) may create or destroy a
    /// CRLF pair. User-supplied edit ranges are validated with [`Rope::is_boundary`] by `Buffer`.
    pub(crate) fn insert_unchecked_crlf(&mut self, at: usize, text: &str) -> Result<(), TextError> {
        if !self.is_char_boundary(at) {
            return Err(TextError::InvalidOffset(at));
        }
        self.0.insert(at, text);
        Ok(())
    }

    /// Like [`Rope::remove`] but only requires char boundaries (see
    /// [`Rope::insert_unchecked_crlf`]).
    pub(crate) fn remove_unchecked_crlf(&mut self, range: Range<usize>) -> Result<(), TextError> {
        if range.start > range.end
            || !self.is_char_boundary(range.start)
            || !self.is_char_boundary(range.end)
        {
            return Err(TextError::InvalidRange(range));
        }
        self.0.remove(range);
        Ok(())
    }

    /// Exact slice at char boundaries (may split `\r\n`); `None` if `range` is not valid.
    pub(crate) fn slice_unchecked_crlf(&self, range: Range<usize>) -> Option<Cow<'_, str>> {
        (range.start <= range.end
            && self.is_char_boundary(range.start)
            && self.is_char_boundary(range.end))
        .then(|| Cow::from(self.0.slice(range)))
    }

    pub fn write_to<W: Write>(&self, mut w: W) -> std::io::Result<()> {
        for chunk in self.0.chunks() {
            w.write_all(chunk.as_bytes())?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct RopeBuilder(ropey::RopeBuilder);

impl RopeBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn append(&mut self, chunk: &str) {
        self.0.append(chunk);
    }
    pub fn finish(self) -> Rope {
        Rope(self.0.finish())
    }
}
