//! The chat input's text and selection, edited like VS Code's chat input (a small code editor):
//! grapheme-wise left/right, alt for words, cmd for line ends, up/down through the wrapped
//! lines the view laid out, the request history on up/down at the first/last line, and
//! undo/redo with typing (and deleting) runs grouped as one step.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Where the view laid out the text: visual (wrapped) lines and x positions in them.
pub trait Layout {
    /// The visual line holding `offset`, and its x.
    fn position(&self, offset: usize) -> (usize, f32);
    /// The offset nearest `x` on visual line `line`.
    fn offset_at(&self, line: usize, x: f32) -> usize;
    fn line_count(&self) -> usize;
}

/// One text line per `\n`, 1.0 per char: for tests and before the first layout.
pub struct Unwrapped<'a>(pub &'a str);

impl Layout for Unwrapped<'_> {
    fn position(&self, offset: usize) -> (usize, f32) {
        let before = &self.0[..offset.min(self.0.len())];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        (line, before[start..].chars().count() as f32)
    }
    fn offset_at(&self, line: usize, x: f32) -> usize {
        let mut start = 0;
        for (i, l) in self.0.split('\n').enumerate() {
            if i == line {
                let chars = x.round().max(0.) as usize;
                return start
                    + l.char_indices()
                        .nth(chars)
                        .map(|(i, _)| i)
                        .unwrap_or(l.len());
            }
            start += l.len() + 1;
        }
        self.0.len()
    }
    fn line_count(&self) -> usize {
        self.0.split('\n').count()
    }
}

/// Undo steps kept; the oldest go first.
pub const UNDO_LIMIT: usize = 100;

/// What the last edit was: runs of typing, or of deleting, undo as one step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum EditKind {
    /// A move (or nothing) since the last edit: the next edit starts a new step.
    #[default]
    None,
    Typing,
    Deleting,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Snapshot {
    text: String,
    anchor: usize,
    head: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputBuffer {
    text: String,
    anchor: usize,
    head: usize,
    /// The x that up/down keep to (VS Code keeps the column across short lines).
    goal_x: Option<f32>,
    /// Sent requests, oldest first, and the one being shown (`None`: the draft).
    history: Vec<String>,
    history_at: Option<usize>,
    draft: String,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: EditKind,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl InputBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// The selection, ordered.
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn cursor(&self) -> usize {
        self.head
    }

    /// Replace the text (a recalled request), as an undo step of its own.
    pub fn set_text(&mut self, text: &str) {
        if self.text != text {
            self.push_undo(self.snapshot());
            self.redo.clear();
        }
        self.text = text.to_string();
        self.anchor = self.text.len();
        self.head = self.text.len();
        self.goal_x = None;
        self.last_edit = EditKind::None;
    }

    /// Clear after sending, remembering `sent` for up-arrow recall.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        self.clear();
        text
    }

    /// Empty, with nothing to undo or redo (a new chat); sent requests are still recalled.
    pub fn clear(&mut self) {
        self.history_at = None;
        self.draft.clear();
        self.set_text("");
        self.undo.clear();
        self.redo.clear();
    }

    fn push_undo(&mut self, s: Snapshot) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(s);
    }

    pub fn set_selection(&mut self, range: Range<usize>) {
        let len = self.text.len();
        let (anchor, head) = (
            self.snap(range.start.min(len)),
            self.snap(range.end.min(len)),
        );
        self.anchor = anchor;
        self.head = head;
        self.goal_x = None;
        self.last_edit = EditKind::None;
    }

    fn snap(&self, mut o: usize) -> usize {
        while !self.text.is_char_boundary(o) {
            o -= 1;
        }
        o
    }

    fn place(&mut self, offset: usize, select: bool) {
        self.head = offset;
        if !select {
            self.anchor = offset;
        }
        self.goal_x = None;
        self.last_edit = EditKind::None;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            head: self.head,
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.text = s.text;
        self.anchor = s.anchor;
        self.head = s.head;
        self.goal_x = None;
        self.last_edit = EditKind::None;
    }

    /// Replace `range` with `text`, as undo step `kind` (joining the previous step when it
    /// was the same run of typing or deleting).
    fn edit(&mut self, range: Range<usize>, text: &str, kind: EditKind) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        if kind == EditKind::Other || kind != self.last_edit {
            self.push_undo(self.snapshot());
        }
        self.redo.clear();
        self.text.replace_range(range.clone(), text);
        self.place(range.start + text.len(), false);
        self.last_edit = kind;
    }

    /// Replace the selection with `text` (typing, paste).
    pub fn insert(&mut self, text: &str) {
        let r = self.selection();
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let kind = match text.chars().count() {
            0 => EditKind::Deleting,
            1 if text != "\n" => EditKind::Typing,
            _ => EditKind::Other,
        };
        if kind == EditKind::Typing && !r.is_empty() {
            // Typing over a selection is a step of its own, as in VS Code.
            self.last_edit = EditKind::None;
        }
        self.edit(r, &text, kind);
    }

    /// Replace `range` (IME, UTF-8 offsets) with `text` and put the cursor after it.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.snap(range.start.min(self.text.len()));
        let end = self.snap(range.end.min(self.text.len())).max(start);
        self.edit(start..end, text, EditKind::Typing);
    }

    /// cmd+z: back to before the last step. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(s);
        true
    }

    /// shift+cmd+z: the step undone last, again.
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.push_undo(self.snapshot());
        self.restore(s);
        true
    }

    fn prev_grapheme(&self, o: usize) -> usize {
        self.text[..o]
            .grapheme_indices(true)
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_grapheme(&self, o: usize) -> usize {
        self.text[o..]
            .graphemes(true)
            .next()
            .map(|g| o + g.len())
            .unwrap_or(self.text.len())
    }

    fn prev_word(&self, o: usize) -> usize {
        let before: Vec<(usize, char)> = self.text[..o].char_indices().collect();
        let mut i = before.len();
        while i > 0 && !is_word(before[i - 1].1) {
            i -= 1;
        }
        while i > 0 && is_word(before[i - 1].1) {
            i -= 1;
        }
        before.get(i).map(|(b, _)| *b).unwrap_or(o)
    }

    fn next_word(&self, o: usize) -> usize {
        let mut it = self.text[o..].char_indices().peekable();
        while it.peek().is_some_and(|(_, c)| !is_word(*c)) {
            it.next();
        }
        while it.peek().is_some_and(|(_, c)| is_word(*c)) {
            it.next();
        }
        it.peek().map(|(i, _)| o + i).unwrap_or(self.text.len())
    }

    fn line_start(&self, o: usize) -> usize {
        self.text[..o].rfind('\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self, o: usize) -> usize {
        self.text[o..]
            .find('\n')
            .map(|i| o + i)
            .unwrap_or(self.text.len())
    }

    pub fn left(&mut self, select: bool) {
        let r = self.selection();
        let to = if !select && !r.is_empty() {
            r.start
        } else {
            self.prev_grapheme(self.head)
        };
        self.place(to, select);
    }

    pub fn right(&mut self, select: bool) {
        let r = self.selection();
        let to = if !select && !r.is_empty() {
            r.end
        } else {
            self.next_grapheme(self.head)
        };
        self.place(to, select);
    }

    pub fn word_left(&mut self, select: bool) {
        self.place(self.prev_word(self.head), select);
    }

    pub fn word_right(&mut self, select: bool) {
        self.place(self.next_word(self.head), select);
    }

    pub fn home(&mut self, select: bool) {
        self.place(self.line_start(self.head), select);
    }

    pub fn end(&mut self, select: bool) {
        self.place(self.line_end(self.head), select);
    }

    pub fn doc_start(&mut self, select: bool) {
        self.place(0, select);
    }

    pub fn doc_end(&mut self, select: bool) {
        self.place(self.text.len(), select);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.head = self.text.len();
        self.goal_x = None;
        self.last_edit = EditKind::None;
    }

    pub fn backspace(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.prev_grapheme(self.head);
        }
        self.insert("");
    }

    pub fn delete(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.next_grapheme(self.head);
        }
        self.insert("");
    }

    pub fn delete_word_left(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.prev_word(self.head);
        }
        self.insert("");
    }

    /// cmd+backspace: delete to the start of the line.
    pub fn delete_line_left(&mut self) {
        if self.selection().is_empty() {
            let start = self.line_start(self.head);
            self.anchor = if start == self.head {
                self.prev_grapheme(self.head)
            } else {
                start
            };
        }
        self.insert("");
    }

    /// Up (`-1`) or down (`1`) one visual line; on the first (last) line, to the start (end).
    /// Returns false when the cursor was already there: the caller may recall history.
    pub fn vertical(&mut self, delta: isize, layout: &dyn Layout, select: bool) -> bool {
        let (line, x) = layout.position(self.head);
        let goal = self.goal_x.unwrap_or(x);
        let target = line as isize + delta;
        if target < 0 || target >= layout.line_count() as isize {
            let edge = if delta < 0 { 0 } else { self.text.len() };
            let moved = self.head != edge || (!select && self.anchor != edge);
            self.place(edge, select);
            return moved;
        }
        let to = layout.offset_at(target as usize, goal);
        self.place(to, select);
        self.goal_x = Some(goal);
        true
    }

    /// Up on the first line: the previous request (the draft is kept to come back to).
    pub fn history_previous(&mut self) -> bool {
        let at = match self.history_at {
            None if self.history.is_empty() => return false,
            None => {
                self.draft = self.text.clone();
                self.history.len() - 1
            }
            Some(0) => return false,
            Some(i) => i - 1,
        };
        self.history_at = Some(at);
        let text = self.history[at].clone();
        self.set_text(&text);
        true
    }

    /// Down on the last line: the next request, then the draft.
    pub fn history_next(&mut self) -> bool {
        let Some(at) = self.history_at else {
            return false;
        };
        if at + 1 < self.history.len() {
            self.history_at = Some(at + 1);
            let text = self.history[at + 1].clone();
            self.set_text(&text);
        } else {
            self.history_at = None;
            let draft = std::mem::take(&mut self.draft);
            self.set_text(&draft);
        }
        true
    }
}
