use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ShapedLine, SharedString,
    Style, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point, prelude::*, px,
    relative, size,
};
use std::{ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

/// Opens the input's context menu (Undo, Redo, Cut, Copy, Paste, Select All): the host
/// installs this once, and every [`TextInput`] calls it on a right click, with the input and
/// the pointer. Without it an input has no context menu.
#[derive(Clone)]
pub struct TextInputMenuHook(pub Rc<MenuHookFn>);

/// What a [`TextInputMenuHook`] runs: the input, the pointer, the window.
pub type MenuHookFn = dyn Fn(Entity<TextInput>, Point<Pixels>, &mut Window, &mut App);

impl gpui::Global for TextInputMenuHook {}

/// Every input made, to find the one that has the focus ([`TextInput::focused`]).
#[derive(Default)]
struct Inputs(Vec<gpui::WeakEntity<TextInput>>);

impl gpui::Global for Inputs {}

/// `text` with every kind of line break folded into one space.
pub fn fold_line_breaks(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

/// What Undo returns to: the text and selection before an edit.
#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    content: SharedString,
    selected_range: Range<usize>,
}

/// Undo steps kept.
const HISTORY_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug)]
pub struct TextInputStyle {
    pub background: Hsla,
    pub foreground: Hsla,
    pub placeholder: Hsla,
    pub selection: Hsla,
    pub cursor: Hsla,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    Changed,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    style: TextInputStyle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled left, so the caret stays inside the box.
    scroll_x: Pixels,
    /// A password: a dot is drawn for each character, and it cannot be copied.
    masked: bool,
    is_selecting: bool,
    /// Before each edit, oldest first; a run of typed characters is one step.
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// The edit run in progress: the next edit of the same kind continues it (one undo step).
    run: Run,
    /// The state from before the composition in progress; it is the undo step when the
    /// composition commits, and dropped when it is cancelled.
    composition_origin: Option<Snapshot>,
}

/// What a password shows for each of its characters.
const DOT: &str = "\u{2022}";

/// What the last edit was, so the next one can join it in one undo step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    None,
    /// Typed characters; the next one continues it at this offset.
    Typing(usize),
    /// Backspaces; the caret is at this offset, the next one deletes before it.
    Backspace(usize),
    /// Forward deletes; the caret stays at this offset.
    Delete(usize),
}

/// How an edit relates to the run before it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    /// Typing, or whatever replaces the selection: joins a typed run if it is one character.
    Typed,
    /// Always its own step (paste, cut, replacing a selection).
    Own,
    Backspace,
    Delete,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(
        placeholder: impl Into<SharedString>,
        style: TextInputStyle,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        let inputs = cx.default_global::<Inputs>();
        inputs.0.retain(|w| w.upgrade().is_some());
        inputs.0.push(weak);
        Self {
            focus_handle: cx.focus_handle(),
            style,
            content: "".into(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            masked: false,
            is_selecting: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            run: Run::None,
            composition_origin: None,
        }
    }

    /// The input that has the focus in `window`, if one does. For commands that act on
    /// "the focused text field", like the native Edit menu.
    pub fn focused(window: &Window, cx: &App) -> Option<Entity<TextInput>> {
        cx.try_global::<Inputs>()?
            .0
            .iter()
            .filter_map(|w| w.upgrade())
            .find(|input| input.read(cx).focus_handle.is_focused(window))
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// An IME composition is under way (marked text): it owns the keys until it ends.
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn style(&self) -> TextInputStyle {
        self.style
    }

    /// Restyle (a theme switch).
    pub fn set_style(&mut self, style: TextInputStyle, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    /// Shown while the input is empty.
    pub fn placeholder(&self) -> &SharedString {
        &self.placeholder
    }

    /// Shown while the input is empty.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        // The input has one line: a message with line breaks (an undone commit's) is folded.
        self.content = fold_line_breaks(&text.into()).into();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.composition_origin = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.run = Run::None;
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    /// Select the whole text (the find widget seeds its input this way).
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    /// Select `range` (byte offsets, clamped to char boundaries of the text).
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let clamp = |mut i: usize| {
            i = i.min(self.content.len());
            while !self.content.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let (start, end) = (clamp(range.start), clamp(range.end));
        self.selected_range = start.min(end)..end.max(start);
        self.selection_reversed = false;
        cx.notify();
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.run = Run::None;
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.run = Run::None;
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(i, _)| (i < offset).then_some(i))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > offset).then_some(i))
            .unwrap_or(self.content.len())
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
        }
    }

    /// Remember the state before an edit for Undo.
    fn push_undo(&mut self) {
        self.push_snapshot(self.snapshot());
    }

    fn push_snapshot(&mut self, snapshot: Snapshot) {
        if self.undo_stack.len() == HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snapshot);
        self.redo_stack.clear();
    }

    fn restore(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.content = snapshot.content;
        self.selected_range = snapshot.selected_range;
        self.selection_reversed = false;
        self.marked_range = None;
        self.composition_origin = None;
        self.run = Run::None;
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    /// Undo the last edit (a run of typed characters is one edit).
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.undo_stack.pop() {
            self.redo_stack.push(self.snapshot());
            self.restore(before, cx);
        }
    }

    /// Redo what [`TextInput::undo`] took back.
    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(after) = self.redo_stack.pop() {
            self.undo_stack.push(self.snapshot());
            self.restore(after, cx);
        }
    }

    /// Copy the selection to the clipboard.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    /// Cut the selection to the clipboard.
    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            self.copy(cx);
            self.edit(None, "", EditKind::Own, cx);
        }
    }

    /// Replace the selection with the clipboard's text.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.edit(None, &text, EditKind::Own, cx);
        }
    }

    /// Whether the text is a password.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        cx.notify();
    }

    /// The text as it is drawn.
    pub fn drawn(&self) -> SharedString {
        if self.masked {
            DOT.repeat(self.content.chars().count()).into()
        } else {
            self.content.clone()
        }
    }

    /// Where offset `ix` of the text is in what is drawn.
    fn text_to_drawn(&self, ix: usize) -> usize {
        if self.masked {
            self.content[..ix].chars().count() * DOT.len()
        } else {
            ix
        }
    }

    /// Which offset of the text is at `ix` of what is drawn.
    fn drawn_to_text(&self, ix: usize) -> usize {
        if !self.masked {
            return ix;
        }
        let mut starts = self.content.char_indices().map(|(i, _)| i);
        starts.nth(ix / DOT.len()).unwrap_or(self.content.len())
    }

    fn replace_selection(&mut self, new_text: &str, cx: &mut Context<Self>) {
        self.edit(None, new_text, EditKind::Typed, cx);
    }

    /// Replace `range` (the composition, else the selection) with `new_text`.
    fn edit(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) {
        let range = range.unwrap_or_else(|| {
            self.marked_range
                .clone()
                .unwrap_or(self.selected_range.clone())
        });
        // Single-line input: fold every kind of line break into one space.
        let new_text = fold_line_breaks(new_text);
        let origin = self.composition_origin.take();
        if range.is_empty() && new_text.is_empty() {
            self.marked_range = None;
            return;
        }
        let one_char = new_text.chars().count() == 1;
        let (joins, next_run) = match kind {
            EditKind::Typed => {
                let typing = self.marked_range.is_none() && range.is_empty() && one_char;
                let end = range.start + new_text.len();
                (
                    typing && self.run == Run::Typing(range.start),
                    if typing { Run::Typing(end) } else { Run::None },
                )
            }
            EditKind::Own => (false, Run::None),
            EditKind::Backspace => (
                self.run == Run::Backspace(range.end),
                Run::Backspace(range.start),
            ),
            EditKind::Delete => (
                self.run == Run::Delete(range.start),
                Run::Delete(range.start),
            ),
        };
        // A composition's step is the state from before it started.
        if origin.is_none() && !joins {
            self.push_undo();
        }
        self.redo_stack.clear();
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            new_text,
            &self.content[range.end..]
        )
        .into();
        if let Some(origin) = origin
            && origin.content != self.content
        {
            self.push_snapshot(origin);
        }
        let end = range.start + new_text.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.run = next_run;
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    /// Delete the grapheme before (`forward == false`) or after the caret, or the selection.
    /// Whether there was anything to delete.
    fn delete(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !self.selected_range.is_empty() {
            self.edit(None, "", EditKind::Own, cx);
            return true;
        }
        let at = self.cursor_offset();
        let other = if forward {
            self.next_boundary(at)
        } else {
            self.previous_boundary(at)
        };
        if other == at {
            return false;
        }
        let range = at.min(other)..at.max(other);
        let kind = if forward {
            EditKind::Delete
        } else {
            EditKind::Backspace
        };
        self.edit(Some(range), "", kind, cx);
        true
    }

    /// The composition is over: its start state becomes an undo step unless nothing changed.
    fn finish_composition(&mut self) {
        if let Some(origin) = self.composition_origin.take()
            && origin.content != self.content
        {
            self.push_snapshot(origin);
        }
    }

    /// The start of the word before `offset` (the browser's word segmentation, Unicode
    /// UAX #29), or the start of the text.
    fn word_before(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .rev()
            .find_map(|(i, _)| (i < offset).then_some(i))
            .unwrap_or(0)
    }

    /// The end of the word at or after `offset`, or the end of the text.
    fn word_after(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .find_map(|(i, w)| (i + w.len() > offset).then_some(i + w.len()))
            .unwrap_or(self.content.len())
    }

    /// The word under `offset` (double click); between words, the gap or the character.
    fn word_range_at(&self, offset: usize) -> Range<usize> {
        let words: Vec<(usize, usize)> = self
            .content
            .unicode_word_indices()
            .map(|(i, w)| (i, i + w.len()))
            .collect();
        if let Some(&(s, e)) = words.iter().find(|(s, e)| *s <= offset && offset <= *e) {
            return s..e;
        }
        let start = words
            .iter()
            .rev()
            .find_map(|&(_, e)| (e <= offset).then_some(e))
            .unwrap_or(0);
        let end = words
            .iter()
            .find_map(|&(s, _)| (s >= offset).then_some(s))
            .unwrap_or(self.content.len());
        start..end
    }

    /// Move the caret to `target`, extending the selection when `shift`.
    fn go(&mut self, target: usize, shift: bool, cx: &mut Context<Self>) {
        if shift {
            self.select_to(target, cx)
        } else {
            self.move_to(target, cx)
        }
    }

    /// Delete the selection, else from the caret to `target`. Whether anything went.
    fn delete_to(&mut self, target: usize, cx: &mut Context<Self>) -> bool {
        if !self.selected_range.is_empty() {
            self.edit(None, "", EditKind::Own, cx);
            return true;
        }
        let at = self.cursor_offset();
        if target == at {
            return false;
        }
        self.edit(Some(at.min(target)..at.max(target)), "", EditKind::Own, cx);
        true
    }

    /// The macOS text-field keys: arrows with Option (words) and Command (line ends), Home
    /// and End, and the Emacs-style Control keys.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // The IME owns the keys of a composition.
        if self.marked_range.is_some() {
            return;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let (alt, ctrl, cmd, shift) = (m.alt, m.control, m.platform, m.shift);
        let plain = !ctrl && !alt && !cmd && !m.function;
        let at = self.cursor_offset();
        let len = self.content.len();
        let acted = match ks.key.as_str() {
            "left" | "right" if !ctrl => {
                let forward = ks.key == "right";
                let target = match (cmd, alt) {
                    (true, _) => {
                        if forward {
                            len
                        } else {
                            0
                        }
                    }
                    (_, true) => {
                        if forward {
                            self.word_after(at)
                        } else {
                            self.word_before(at)
                        }
                    }
                    _ if !shift && !self.selected_range.is_empty() => {
                        if forward {
                            self.selected_range.end
                        } else {
                            self.selected_range.start
                        }
                    }
                    _ => {
                        if forward {
                            self.next_boundary(at)
                        } else {
                            self.previous_boundary(at)
                        }
                    }
                };
                self.go(target, shift, cx);
                true
            }
            "home" if !ctrl && !alt && !cmd => {
                self.go(0, shift, cx);
                true
            }
            "end" if !ctrl && !alt && !cmd => {
                self.go(len, shift, cx);
                true
            }
            "backspace" if cmd && !ctrl && !alt => self.delete_to(0, cx),
            "backspace" if alt && !ctrl && !cmd => self.delete_to(self.word_before(at), cx),
            "backspace" if plain => self.delete(false, cx),
            "delete" if alt && !ctrl && !cmd => self.delete_to(self.word_after(at), cx),
            "delete" if plain => self.delete(true, cx),
            "a" if ctrl && !alt && !cmd => {
                self.go(0, shift, cx);
                true
            }
            "e" if ctrl && !alt && !cmd => {
                self.go(len, shift, cx);
                true
            }
            "b" if ctrl && !alt && !cmd => {
                self.go(self.previous_boundary(at), shift, cx);
                true
            }
            "f" if ctrl && !alt && !cmd => {
                self.go(self.next_boundary(at), shift, cx);
                true
            }
            "h" if ctrl && !alt && !cmd => self.delete(false, cx),
            "d" if ctrl && !alt && !cmd => self.delete(true, cx),
            "k" if ctrl && !alt && !cmd => self.delete_to(len, cx),
            "a" if cmd && !shift => {
                self.move_to(0, cx);
                self.select_to(len, cx);
                true
            }
            "c" if cmd && !shift => {
                self.copy(cx);
                true
            }
            "x" if cmd && !shift => {
                self.cut(cx);
                true
            }
            "v" if cmd && !shift => {
                self.paste(cx);
                true
            }
            "z" if cmd && !shift => {
                self.undo(cx);
                true
            }
            "z" if cmd && shift => {
                self.redo(cx);
                true
            }
            _ => return,
        };
        // A delete with nothing to delete leaves the key to whatever is behind the input.
        if acted {
            cx.stop_propagation();
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        let ix = self.index_for_mouse_position(ev.position);
        // A double click selects the word, a triple click everything (a single line).
        if ev.click_count >= 3 {
            self.select_range(0..self.content.len(), cx);
            self.is_selecting = false;
        } else if ev.click_count == 2 {
            let word = self.word_range_at(ix);
            self.select_range(word, cx);
            self.is_selecting = false;
        } else if ev.modifiers.shift {
            self.select_to(ix, cx)
        } else {
            self.move_to(ix, cx)
        }
    }

    /// A right click: the input takes the focus (and the caret when the click is outside the
    /// selection), then the host's menu opens. The press goes no further, so what holds the
    /// input (the Explorer, an editor group) shows no menu of its own.
    fn on_right_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let ix = self.index_for_mouse_position(ev.position);
        if !(self.selected_range.start..=self.selected_range.end).contains(&ix)
            || self.selected_range.is_empty()
        {
            self.move_to(ix, cx);
        }
        cx.stop_propagation();
        if let Some(hook) = cx.try_global::<TextInputMenuHook>().cloned() {
            (hook.0)(cx.entity(), ev.position, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            let ix = self.index_for_mouse_position(ev.position);
            self.select_to(ix, cx);
        }
    }

    /// (scroll, the caret's x inside the box, the box's width), pixels. For tests.
    #[doc(hidden)]
    pub fn scroll_probe(&self) -> (f32, f32, f32) {
        let width = self.last_bounds.map_or(0., |b| f32::from(b.size.width));
        let caret = self.last_layout.as_ref().map_or(0., |l| {
            f32::from(l.x_for_index(self.text_to_drawn(self.cursor_offset())) - self.scroll_x)
        });
        (f32::from(self.scroll_x), caret, width)
    }

    /// The text offset under `position`. For tests.
    #[doc(hidden)]
    pub fn pointer_offset(&self, position: Point<Pixels>) -> usize {
        self.index_for_mouse_position(position)
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        // A single line: a pointer above or below it (in the padding, or a drag that left the
        // box) still points at the character under its x. The layout is the last paint's: the
        // text may have changed since, so the offset is made to fit the text as it is now.
        snap_to_char_boundary(
            &self.content,
            self.drawn_to_text(
                line.closest_index_for_x(position.x - bounds.left() + self.scroll_x),
            ),
        )
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(r.start);
        start..self.offset_from_utf16(r.end).max(start)
    }
}

/// Converts a UTF-16 offset within `text` to a UTF-8 byte offset, clamped to `text.len()`.
fn utf16_to_utf8(text: &str, offset: usize) -> usize {
    let (mut utf8, mut utf16) = (0, 0);
    for ch in text.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

/// Moves `offset` down to the nearest UTF-8 char boundary of `text`.
fn snap_to_char_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
        self.finish_composition();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = range_utf16 {
            self.selected_range = self.range_from_utf16(&r);
            self.marked_range = None;
        }
        self.replace_selection(new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Single-line input, as in `edit`.
        let new_text = &fold_line_breaks(new_text);
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        if self.marked_range.is_none() && self.composition_origin.is_none() {
            self.composition_origin = Some(self.snapshot());
        }
        self.run = Run::None;
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            new_text,
            &self.content[range.end..]
        )
        .into();
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        // The IME selection is relative to `new_text`, not to the whole content.
        let len = self.content.len();
        let selected = new_selected_range_utf16
            .as_ref()
            .map(|r| {
                let start = utf16_to_utf8(new_text, r.start);
                let end = utf16_to_utf8(new_text, r.end).max(start);
                range.start + start..range.start + end
            })
            .unwrap_or_else(|| {
                let e = range.start + new_text.len();
                e..e
            });
        let start = snap_to_char_boundary(&self.content, selected.start.min(len));
        let end = snap_to_char_boundary(&self.content, selected.end.min(len)).max(start);
        self.selected_range = start..end;
        self.selection_reversed = false;
        if self.marked_range.is_none() {
            // Emptied: the composition was cancelled (or ended with its text deleted).
            self.finish_composition();
        }
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + line.x_for_index(self.text_to_drawn(range.start)) - self.scroll_x,
                bounds.top(),
            ),
            point(
                bounds.left() + line.x_for_index(self.text_to_drawn(range.end)) - self.scroll_x,
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if self.content.is_empty() {
            return None;
        }
        let local = self.last_bounds?.localize(&point)?;
        let line = self.last_layout.as_ref()?;
        let ix = line.index_for_x(local.x + self.scroll_x)?;
        Some(self.offset_to_utf16(self.drawn_to_text(ix)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    line: Option<ShapedLine>,
    scroll_x: Pixels,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let input = self.input.read(cx);
        let st = input.style;
        let text_style = window.text_style();
        let (text, color) = if input.content.is_empty() {
            (input.placeholder.clone(), st.placeholder)
        } else {
            (input.drawn(), st.foreground)
        };
        let base = TextRun {
            len: text.len(),
            font: text_style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let marked = input.marked_range.as_ref();
        let marked = marked.map(|m| input.text_to_drawn(m.start)..input.text_to_drawn(m.end));
        let runs: Vec<TextRun> = match (&marked, input.content.is_empty()) {
            (Some(m), false) => vec![
                TextRun {
                    len: m.start,
                    ..base.clone()
                },
                TextRun {
                    len: m.end - m.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..base.clone()
                },
                TextRun {
                    len: text.len() - m.end,
                    ..base
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![base],
        };
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);
        let sel = &input.selected_range;
        let sel = input.text_to_drawn(sel.start)..input.text_to_drawn(sel.end);
        let cursor_x = line.x_for_index(input.text_to_drawn(input.cursor_offset()));
        // Scrolled just far enough that the caret is inside the box (a pixel of room for it).
        let room = px(2.);
        let mut scroll_x = input.scroll_x;
        if cursor_x - scroll_x > bounds.size.width - room {
            scroll_x = cursor_x - bounds.size.width + room;
        }
        if cursor_x < scroll_x {
            scroll_x = cursor_x;
        }
        let end = (line.width + room - bounds.size.width).max(px(0.));
        let scroll_x = if input.content.is_empty() {
            px(0.)
        } else {
            scroll_x.max(px(0.)).min(end)
        };
        let left = bounds.left() - scroll_x;
        let (selection, cursor) = if sel.is_empty() || input.content.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(left + cursor_x, bounds.top()),
                        size(px(1.5), bounds.size.height),
                    ),
                    st.cursor,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(sel.start), bounds.top()),
                        point(left + line.x_for_index(sel.end), bounds.bottom()),
                    ),
                    st.selection,
                )),
                None,
            )
        };
        Prepaint {
            line: Some(line),
            scroll_x,
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let scroll_x = prepaint.scroll_x;
        let line = prepaint.line.take().unwrap();
        // Text and caret are clipped to the box: scrolled text never paints over what is
        // beside the input.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(sel) = prepaint.selection.take() {
                window.paint_quad(sel);
            }
            line.paint(
                point(bounds.origin.x - scroll_x, bounds.origin.y),
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
            if focus_handle.is_focused(window)
                && let Some(cursor) = prepaint.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("text-input")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .bg(self.style.background)
            .text_color(self.style.foreground)
            .line_height(px(22.))
            .text_size(px(13.))
            .px_2()
            .py_1()
            .child(TextElement { input: cx.entity() })
    }
}
