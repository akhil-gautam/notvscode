use std::collections::VecDeque;

use crate::{LogLevel, clock};

/// What one channel keeps (app constant): the oldest lines go first.
pub const MAX_CHANNEL_BYTES: usize = 2 * 1024 * 1024;
/// A longer line is cut and ends in `…` (app constant).
pub const MAX_LINE_BYTES: usize = 16 * 1024;
/// What all channels keep together (app constant): past it the oldest lines of the largest
/// channel go.
pub const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// What a line costs besides its text: its slot in the ring and the allocator's quantum for
/// its text. Charged to the byte bounds, so blank and tiny lines are bounded too.
pub const LINE_OVERHEAD: usize = std::mem::size_of::<Line>() + 16;
const ELLIPSIS: &str = "…";

/// `"git"`, `"lsp:rust-analyzer"`, `"agents"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChannelId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Plain,
    Log,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub level: Option<LogLevel>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    pub id: ChannelId,
    pub label: String,
    pub kind: ChannelKind,
}

/// A ring of lines. The text is stored once, in the line.
#[derive(Debug, Default)]
pub struct Channel {
    lines: VecDeque<Line>,
    bytes: usize,
    generation: u64,
    dropped: u64,
}

impl Channel {
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The bytes held: each line's text plus [`LINE_OVERHEAD`] (the bound is on this).
    pub fn byte_len(&self) -> usize {
        self.bytes
    }

    /// The memory the lines really hold: the ring's slots and the capacity of each text.
    pub fn heap_bytes(&self) -> usize {
        self.lines.capacity() * std::mem::size_of::<Line>()
            + self.lines.iter().map(|l| l.text.capacity()).sum::<usize>()
    }

    /// How many lines have been dropped from the front, ever: a view that holds line indices
    /// subtracts the change to keep them.
    pub fn dropped_lines(&self) -> u64 {
        self.dropped
    }

    /// Bumped by every append that adds a line and every clear: a view re-reads when it moved.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn push(&mut self, line: Line) {
        self.bytes += line.text.len() + LINE_OVERHEAD;
        self.lines.push_back(line);
        while self.bytes > MAX_CHANNEL_BYTES && self.drop_oldest() {}
        self.compact();
    }

    /// A ring that shrank gives its slots back (a deque keeps its peak capacity).
    fn compact(&mut self) {
        let len = self.lines.len();
        if self.lines.capacity() > 1024 && self.lines.capacity() > len * 2 {
            self.lines.shrink_to(len + len / 2);
        }
    }

    fn drop_oldest(&mut self) -> bool {
        match self.lines.pop_front() {
            Some(line) => {
                self.bytes -= line.text.len() + LINE_OVERHEAD;
                self.dropped += 1;
                true
            }
            None => false,
        }
    }

    fn clear(&mut self) {
        self.dropped += self.lines.len() as u64;
        self.lines = VecDeque::new();
        self.bytes = 0;
        self.generation += 1;
    }
}

/// Lossy text of one line, cut to [`MAX_LINE_BYTES`] (ellipsis included) at a character
/// boundary. Cuts the bytes first, so a huge line is never copied whole.
fn line_text(bytes: &[u8]) -> String {
    let room = MAX_LINE_BYTES - ELLIPSIS.len();
    if bytes.len() <= MAX_LINE_BYTES {
        let text = String::from_utf8_lossy(bytes);
        if text.len() <= MAX_LINE_BYTES {
            return text.into_owned();
        }
    }
    let mut text = String::from_utf8_lossy(&bytes[..room.min(bytes.len())]).into_owned();
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(ELLIPSIS);
    text.shrink_to_fit();
    text
}

/// Channels in creation order.
#[derive(Debug, Default)]
pub struct OutputHub {
    channels: Vec<(ChannelInfo, Channel)>,
}

impl OutputHub {
    pub fn new() -> OutputHub {
        OutputHub::default()
    }

    /// Create the channel when missing. `label` is what the picker shows.
    pub fn channel(&mut self, id: ChannelId, label: &str, kind: ChannelKind) {
        if self.channels.iter().any(|(i, _)| i.id == id) {
            return;
        }
        let info = ChannelInfo {
            id,
            label: label.to_string(),
            kind,
        };
        self.channels.push((info, Channel::default()));
    }

    fn slot(&mut self, id: &ChannelId) -> Option<&mut Channel> {
        self.channels
            .iter_mut()
            .find(|(i, _)| &i.id == id)
            .map(|(_, c)| c)
    }

    /// Plain lines (no timestamp, no level): `\n` and `\r\n` end a line, and a text without
    /// a trailing newline is a line. Invalid UTF-8 is replaced. An unknown channel is ignored.
    pub fn append_text(&mut self, id: &ChannelId, text: &[u8]) {
        let Some(channel) = self.slot(id) else { return };
        let mut rest = text;
        let mut added = false;
        while !rest.is_empty() {
            // CR, LF and CRLF all end a line, as in the editor's text buffer.
            let (line, next) = match rest.iter().position(|&b| b == b'\n' || b == b'\r') {
                Some(at) => {
                    let crlf = rest[at] == b'\r' && rest.get(at + 1) == Some(&b'\n');
                    (&rest[..at], &rest[at + 1 + usize::from(crlf)..])
                }
                None => (rest, &rest[rest.len()..]),
            };
            channel.push(Line {
                level: None,
                text: line_text(line),
            });
            added = true;
            rest = next;
        }
        if added {
            channel.generation += 1;
        }
        self.trim_total();
    }

    /// A log line, formatted by [`clock::format_log_line`].
    pub fn append_log(&mut self, id: &ChannelId, level: LogLevel, message: &str, now_unix_ms: i64) {
        let Some(channel) = self.slot(id) else { return };
        let text = clock::format_log_line(now_unix_ms, level, message);
        // Moved, not copied, unless it must be cut.
        let text = if text.len() <= MAX_LINE_BYTES {
            text
        } else {
            line_text(text.as_bytes())
        };
        channel.push(Line {
            level: Some(level),
            text,
        });
        channel.generation += 1;
        self.trim_total();
    }

    fn trim_total(&mut self) {
        let mut total: usize = self.channels.iter().map(|(_, c)| c.bytes).sum();
        while total > MAX_TOTAL_BYTES {
            let Some((_, largest)) = self.channels.iter_mut().max_by_key(|(_, c)| c.bytes) else {
                return;
            };
            let before = largest.bytes;
            if !largest.drop_oldest() {
                return;
            }
            // A view of that channel must re-read: its first line moved.
            largest.generation += 1;
            largest.compact();
            total -= before - largest.bytes;
        }
    }

    pub fn clear(&mut self, id: &ChannelId) {
        if let Some(channel) = self.slot(id) {
            channel.clear();
        }
    }

    /// Label-sorted, as the Output picker lists them.
    pub fn channels(&self) -> Vec<ChannelInfo> {
        let mut infos: Vec<ChannelInfo> = self.channels.iter().map(|(i, _)| i.clone()).collect();
        infos.sort_by_cached_key(|i| (i.label.to_lowercase(), i.label.clone()));
        infos
    }

    pub fn get(&self, id: &ChannelId) -> Option<&Channel> {
        self.channels
            .iter()
            .find(|(i, _)| &i.id == id)
            .map(|(_, c)| c)
    }

    pub fn remove(&mut self, id: &ChannelId) {
        self.channels.retain(|(i, _)| &i.id != id);
    }
}
