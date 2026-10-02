//! Go to Line/Column (`:` in Quick Open, Ctrl+G): VS Code `GotoLineQuickAccessProvider`
//! parsing and messages. `::N` goes to a character offset.
use crate::Editor;
use nv_display::DisplayPoint;
use nv_text::{Bias, SelRange, Selections};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GotoLine {
    /// Where Enter goes; `None` until the input names a line.
    pub target: Option<usize>,
    /// The picker's only item.
    pub label: String,
    /// `::` character-offset mode.
    pub offset_mode: bool,
}

/// JS `parseInt(s, 10)` on a trimmed string: optional sign then leading digits.
fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let n = digits[..end].parse::<i64>().unwrap_or(i64::MAX);
    Some(if neg { -n } else { n })
}

impl Editor {
    /// Parse the text typed after `:`.
    pub fn parse_goto_line(&self, input: &str) -> GotoLine {
        if let Some(rest) = input.strip_prefix(':') {
            return self.parse_goto_offset(rest);
        }
        let parts: Vec<&str> = input.split([',', ':', '#']).collect();
        let lines = self.row_count() as i64;
        let Some(mut line) = parts.first().and_then(|p| parse_int(p)) else {
            return GotoLine {
                target: None,
                label: format!("Type a line number to go to (from 1 to {lines})."),
                offset_mode: false,
            };
        };
        if line < 0 {
            line += lines + 1;
        }
        let line = line.clamp(1, lines);
        let row = (line - 1) as usize;
        let end = self.line_range(row).end;
        let max_column = self.display_point(end).column as i64 + 1;
        let column = parts.get(1).and_then(|p| parse_int(p));
        let Some(mut column) = column else {
            let label = if parts.len() < 2 {
                format!(
                    "Press 'Enter' to go to line {line} or enter colon : to add a column number."
                )
            } else {
                format!(
                    "Press 'Enter' to go to line {line} or enter a column number (from 1 to {max_column})."
                )
            };
            return GotoLine {
                target: Some(self.line_start(row)),
                label,
                offset_mode: false,
            };
        };
        if column < 0 {
            column += max_column;
        }
        let column = column.clamp(1, max_column);
        let target = self.offset_at(
            DisplayPoint::new(row as u32, (column - 1) as u32),
            Bias::Left,
        );
        GotoLine {
            target: Some(target),
            label: format!("Press 'Enter' to go to line {line} at column {column}."),
            offset_mode: false,
        }
    }

    fn parse_goto_offset(&self, input: &str) -> GotoLine {
        let len = self.rope().len_utf16() as i64;
        let Some(mut offset) = parse_int(input) else {
            return GotoLine {
                target: None,
                label: format!("Type a character position to go to (from 1 to {len})."),
                offset_mode: true,
            };
        };
        let negative = offset < 0;
        offset -= offset.signum();
        if negative {
            offset += len;
        }
        let utf16 = offset.clamp(0, len) as usize;
        let target = self.rope().utf16_to_byte(utf16);
        let p = self.display_point(target);
        GotoLine {
            target: Some(target),
            label: format!(
                "Press 'Enter' to go to line {} at column {}.",
                self.rope().byte_to_line(target) + 1,
                p.column + 1
            ),
            offset_mode: true,
        }
    }

    /// Accepting Go to Line: one cursor at `offset`, revealed mid-viewport.
    pub fn go_to_offset(&mut self, offset: usize) {
        let offset = self
            .rope()
            .clip(offset.min(self.rope().len_bytes()), Bias::Left);
        self.set_selections(Selections::single(SelRange::cursor(offset)));
        self.reveal_offset_center(offset);
    }
}
