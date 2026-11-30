//! The chat input: VS Code's chat input editor (13 px system font, 20 px lines, 12 px padding
//! above and below, growing to 250 px then scrolling), wrapping as it types. Editing is
//! [`InputBuffer`]'s; this is the element, the keys and the IME.
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, ScrollWheelEvent, SharedString, Style, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, div, fill, font, point, prelude::*, px, relative, size,
};
use nv_chat::input::{InputBuffer, Layout, Unwrapped};
use std::ops::Range;

pub const FONT_SIZE: f32 = 13.;
pub const LINE_HEIGHT: f32 = 20.;
/// `Fci.default`: the editor's padding above and below the text.
pub const PADDING_Y: f32 = 12.;
/// `Fcn`: the editor's tallest, padding included.
pub const MAX_HEIGHT: f32 = 250.;
/// VS Code's `DEFAULT_FONT_FAMILY` (`system-ui`) on macOS.
pub const FONT_FAMILY: &str = ".SystemUIFont";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatInputStyle {
    pub foreground: Hsla,
    pub placeholder: Hsla,
    pub selection: Hsla,
    pub cursor: Hsla,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatInputEvent {
    Changed,
    /// Plain enter: send (the owner decides whether it can).
    Submit,
    /// The cursor or the selection moved; the text did not change.
    Moved,
    /// Backspace in an empty input (the owner removes the last attachment).
    BackspaceWhenEmpty,
    /// Paste of a clipboard holding an image and no text: a PNG, JPEG, GIF or WebP image.
    PasteImage {
        mime: String,
        data: Vec<u8>,
    },
    /// Paste of a clipboard holding only an image of another format.
    UnsupportedImage,
}

/// The MIME type of a pasted image an agent can take (ACP agents take these; VS Code's own
/// paste provider takes png/jpeg/bmp/gif/tiff and re-encodes, pre-audit T15-05).
fn image_mime(format: gpui::ImageFormat) -> Option<&'static str> {
    match format {
        gpui::ImageFormat::Png => Some("image/png"),
        gpui::ImageFormat::Jpeg => Some("image/jpeg"),
        gpui::ImageFormat::Gif => Some("image/gif"),
        gpui::ImageFormat::Webp => Some("image/webp"),
        _ => None,
    }
}

pub struct ChatInput {
    focus_handle: FocusHandle,
    style: ChatInputStyle,
    buffer: InputBuffer,
    placeholder: SharedString,
    marked: Option<Range<usize>>,
    layout: Option<TextLayout>,
    scroll: Pixels,
    selecting: bool,
}

impl EventEmitter<ChatInputEvent> for ChatInput {}

/// A visual (wrapped) line.
#[derive(Clone, Copy, Debug)]
struct Row {
    para: usize,
    /// Byte range in the whole text; `end` is the next row's start when wrapped.
    start: usize,
    end: usize,
    /// Where the row starts in its paragraph's unwrapped layout.
    x0: Pixels,
    last_in_para: bool,
}

/// The text as last painted: one shaped paragraph per `\n`-separated line.
struct TextLayout {
    text: String,
    paras: Vec<(usize, Option<WrappedLine>)>,
    rows: Vec<Row>,
    line_height: Pixels,
    /// The text's origin (top left of the first row, before scrolling).
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
}

impl TextLayout {
    fn shape(
        text: &str,
        runs: &[TextRun],
        font_size: Pixels,
        wrap: Option<Pixels>,
        window: &Window,
    ) -> Vec<(usize, Option<WrappedLine>)> {
        let mut out = Vec::new();
        let mut start = 0;
        for para in text.split('\n') {
            let end = start + para.len();
            let shaped = if para.is_empty() {
                None
            } else {
                window
                    .text_system()
                    .shape_text(
                        SharedString::from(para.to_string()),
                        font_size,
                        &slice_runs(runs, start..end),
                        wrap,
                        None,
                    )
                    .ok()
                    .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
            };
            out.push((start, shaped));
            start = end + 1;
        }
        out
    }

    fn rows(paras: &[(usize, Option<WrappedLine>)]) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, (start, line)) in paras.iter().enumerate() {
            let Some(line) = line else {
                rows.push(Row {
                    para: i,
                    start: *start,
                    end: *start,
                    x0: Pixels::ZERO,
                    last_in_para: true,
                });
                continue;
            };
            let layout = &line.unwrapped_layout;
            let mut row_start = 0;
            let mut x0 = Pixels::ZERO;
            for b in line.wrap_boundaries.iter() {
                let glyph = &layout.runs[b.run_ix].glyphs[b.glyph_ix];
                rows.push(Row {
                    para: i,
                    start: start + row_start,
                    end: start + glyph.index,
                    x0,
                    last_in_para: false,
                });
                row_start = glyph.index;
                x0 = glyph.position.x;
            }
            rows.push(Row {
                para: i,
                start: start + row_start,
                end: start + line.len(),
                x0,
                last_in_para: true,
            });
        }
        rows
    }

    fn x_in_row(&self, row: &Row, offset: usize) -> Pixels {
        match &self.paras[row.para] {
            (start, Some(line)) => line.unwrapped_layout.x_for_index(offset - start) - row.x0,
            _ => Pixels::ZERO,
        }
    }

    fn row_of(&self, offset: usize) -> usize {
        // A wrap boundary belongs to the row it starts.
        self.rows
            .iter()
            .rposition(|r| r.start <= offset)
            .unwrap_or(0)
    }

    fn point_for(&self, offset: usize) -> Point<Pixels> {
        let r = self.row_of(offset);
        let row = &self.rows[r];
        point(
            self.origin.x + self.x_in_row(row, offset),
            self.origin.y + self.line_height * r as f32,
        )
    }

    fn offset_for_point(&self, p: Point<Pixels>) -> usize {
        let r = ((p.y - self.origin.y) / self.line_height).floor();
        let r = (r.max(0.) as usize).min(self.rows.len().saturating_sub(1));
        self.offset_in_row(r, p.x - self.origin.x)
    }

    fn offset_in_row(&self, r: usize, x: Pixels) -> usize {
        let Some(row) = self.rows.get(r) else {
            return self.text.len();
        };
        let (start, Some(line)) = &self.paras[row.para] else {
            return row.start;
        };
        let local = line.unwrapped_layout.closest_index_for_x(x + row.x0) + start;
        let mut o = local.clamp(row.start, row.end);
        if !row.last_in_para && o >= row.end && row.end > row.start {
            // Stay on this row: before its last character, not at the next row's start.
            o = self.text[..row.end]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(row.start)
                .max(row.start);
        }
        o
    }
}

impl Layout for TextLayout {
    fn position(&self, offset: usize) -> (usize, f32) {
        let r = self.row_of(offset);
        (r, f32::from(self.x_in_row(&self.rows[r], offset)))
    }
    fn offset_at(&self, line: usize, x: f32) -> usize {
        self.offset_in_row(line, px(x))
    }
    fn line_count(&self) -> usize {
        self.rows.len().max(1)
    }
}

/// The part of `runs` (covering the whole text) that covers `range`.
fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (s, e) = (at, at + run.len);
        at = e;
        let (s, e) = (s.max(range.start), e.min(range.end));
        if s < e {
            out.push(TextRun {
                len: e - s,
                ..run.clone()
            });
        }
    }
    out
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

impl ChatInput {
    /// An IME composition is under way (marked text): it owns the keys until it ends.
    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn new(
        placeholder: impl Into<SharedString>,
        style: ChatInputStyle,
        cx: &mut Context<Self>,
    ) -> Self {
        ChatInput {
            focus_handle: cx.focus_handle(),
            style,
            buffer: InputBuffer::new(),
            placeholder: placeholder.into(),
            marked: None,
            layout: None,
            scroll: Pixels::ZERO,
            selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    /// Nothing to send (empty or only whitespace).
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn selection(&self) -> Range<usize> {
        self.buffer.selection()
    }

    /// The cursor's byte offset (the selection's moving end).
    pub fn cursor(&self) -> usize {
        self.buffer.cursor()
    }

    /// Replace the text and put the cursor at `cursor` (clamped).
    pub fn set_text_with_cursor(&mut self, text: &str, cursor: usize, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        let mut at = cursor.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        self.buffer.set_selection(at..at);
        self.marked = None;
        self.changed(cx);
    }

    /// Type `text` at the cursor, replacing the selection.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buffer.insert(text);
        self.marked = None;
        self.changed(cx);
    }

    /// Put the selection on the clipboard (and remove it when `cut`). Whether there was a
    /// selection.
    fn copy_selection(&mut self, cut: bool, cx: &mut Context<Self>) -> bool {
        let r = self.buffer.selection();
        if r.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.buffer.text()[r].to_string()));
        if cut {
            self.buffer.insert("");
        }
        true
    }

    /// Insert the clipboard's text at the cursor. Whether the text changed. A clipboard with
    /// an image and no text raises [`ChatInputEvent::PasteImage`] instead.
    fn paste_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        if let Some(text) = item.text() {
            self.buffer.insert(&text);
            return true;
        }
        let image = item.into_entries().find_map(|e| match e {
            gpui::ClipboardEntry::Image(image) => Some(image),
            _ => None,
        });
        if let Some(image) = image {
            cx.emit(match image_mime(image.format) {
                Some(mime) => ChatInputEvent::PasteImage {
                    mime: mime.to_string(),
                    data: image.bytes,
                },
                None => ChatInputEvent::UnsupportedImage,
            });
        }
        false
    }

    /// The Edit menu's items (and the keys') on this input.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let edited = self.buffer.undo();
        self.edited(edited, cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        let edited = self.buffer.redo();
        self.edited(edited, cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buffer.select_all();
        self.edited(false, cx);
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        self.copy_selection(false, cx);
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        let edited = self.copy_selection(true, cx);
        self.edited(edited, cx);
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let edited = self.paste_clipboard(cx);
        self.edited(edited, cx);
    }

    /// After an edit made outside the key handler: the composition ends.
    fn edited(&mut self, text_changed: bool, cx: &mut Context<Self>) {
        self.marked = None;
        if text_changed {
            self.changed(cx);
        } else {
            cx.notify();
        }
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        self.marked = None;
        self.changed(cx);
    }

    /// Empty, with nothing to undo (a new chat).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        self.marked = None;
        self.changed(cx);
    }

    /// Clear after sending; the text is kept for up-arrow recall.
    pub fn take(&mut self, cx: &mut Context<Self>) -> String {
        let text = self.buffer.take();
        self.marked = None;
        self.changed(cx);
        text
    }

    pub fn placeholder(&self) -> &SharedString {
        &self.placeholder
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = text.into();
        cx.notify();
    }

    pub fn set_style(&mut self, style: ChatInputStyle, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(ChatInputEvent::Changed);
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        cx.emit(ChatInputEvent::Moved);
        cx.notify();
    }

    fn vertical(&mut self, delta: isize, select: bool, cx: &mut Context<Self>) {
        let moved = match &self.layout {
            Some(layout) => self.buffer.vertical(delta, layout, select),
            None => {
                let text = self.buffer.text().to_string();
                self.buffer.vertical(delta, &Unwrapped(&text), select)
            }
        };
        if !moved && !select {
            let recalled = if delta < 0 {
                self.buffer.history_previous()
            } else {
                self.buffer.history_next()
            };
            if recalled {
                self.marked = None;
                self.changed(cx);
                return;
            }
        }
        self.moved(cx);
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        // The IME owns the keys of a composition (an Enter it declined included).
        if m.function || self.marked.is_some() {
            return;
        }
        let (cmd, alt, shift, ctrl) = (m.platform, m.alt, m.shift, m.control);
        let edited = match (ks.key.as_str(), cmd, alt, ctrl) {
            ("enter", false, false, false) if !shift => {
                cx.emit(ChatInputEvent::Submit);
                cx.stop_propagation();
                return;
            }
            ("enter", false, false, false) => {
                self.buffer.insert("\n");
                true
            }
            ("backspace", false, false, false) if self.buffer.text().is_empty() => {
                cx.emit(ChatInputEvent::BackspaceWhenEmpty);
                cx.stop_propagation();
                return;
            }
            ("backspace", false, false, false) => {
                self.buffer.backspace();
                true
            }
            ("backspace", false, true, false) => {
                self.buffer.delete_word_left();
                true
            }
            ("backspace", true, false, false) => {
                self.buffer.delete_line_left();
                true
            }
            ("delete", false, false, false) => {
                self.buffer.delete();
                true
            }
            ("left", false, false, false) => {
                self.buffer.left(shift);
                false
            }
            ("right", false, false, false) => {
                self.buffer.right(shift);
                false
            }
            ("left", false, true, false) => {
                self.buffer.word_left(shift);
                false
            }
            ("right", false, true, false) => {
                self.buffer.word_right(shift);
                false
            }
            ("left", true, false, false) | ("home", false, false, false) => {
                self.buffer.home(shift);
                false
            }
            ("right", true, false, false) | ("end", false, false, false) => {
                self.buffer.end(shift);
                false
            }
            ("up", true, false, false) => {
                self.buffer.doc_start(shift);
                false
            }
            ("down", true, false, false) => {
                self.buffer.doc_end(shift);
                false
            }
            ("up", false, false, false) => {
                self.vertical(-1, shift, cx);
                cx.stop_propagation();
                return;
            }
            ("down", false, false, false) => {
                self.vertical(1, shift, cx);
                cx.stop_propagation();
                return;
            }
            ("z", true, false, false) => {
                if shift {
                    self.buffer.redo()
                } else {
                    self.buffer.undo()
                }
            }
            ("a", true, false, false) if !shift => {
                self.buffer.select_all();
                false
            }
            ("c", true, false, false) | ("x", true, false, false) if !shift => {
                let cut = ks.key == "x";
                if !self.copy_selection(cut, cx) {
                    cx.stop_propagation();
                    return;
                }
                if !cut {
                    cx.stop_propagation();
                    return;
                }
                true
            }
            ("v", true, false, false) if !shift => self.paste_clipboard(cx),
            _ => return,
        };
        cx.stop_propagation();
        self.marked = None;
        if edited {
            self.changed(cx);
        } else {
            cx.emit(ChatInputEvent::Moved);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.selecting = true;
        let at = self.offset_for_mouse(ev.position);
        let r = self.buffer.selection();
        if ev.modifiers.shift {
            let anchor = if at < r.start { r.end } else { r.start };
            self.buffer.set_selection(anchor..at);
        } else {
            self.buffer.set_selection(at..at);
        }
        self.moved(cx);
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let at = self.offset_for_mouse(ev.position);
            let r = self.buffer.selection();
            let anchor = if self.buffer.cursor() == r.end {
                r.start
            } else {
                r.end
            };
            self.buffer.set_selection(anchor..at);
            self.moved(cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = ev.delta.pixel_delta(window.line_height()).y;
        let max = self.max_scroll();
        let scroll = (self.scroll - delta).clamp(Pixels::ZERO, max);
        if scroll != self.scroll {
            self.scroll = scroll;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn max_scroll(&self) -> Pixels {
        let Some(l) = &self.layout else {
            return Pixels::ZERO;
        };
        let content = l.line_height * l.rows.len() as f32;
        (content - l.bounds.size.height).max(Pixels::ZERO)
    }

    fn offset_for_mouse(&self, p: Point<Pixels>) -> usize {
        match &self.layout {
            Some(l) if !self.buffer.text().is_empty() => {
                l.offset_for_point(point(p.x, p.y + self.scroll))
            }
            _ => 0,
        }
    }

    // ---- UTF-16 (the platform input handler's offsets) ------------------------------------

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let t = self.buffer.text();
        utf16_len(&t[..offset.min(t.len())])
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let t = self.buffer.text();
        let mut utf16 = 0;
        for (i, c) in t.char_indices() {
            if utf16 >= offset {
                return i;
            }
            utf16 += c.len_utf16();
        }
        t.len()
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(r.start);
        start..self.offset_from_utf16(r.end).max(start)
    }
}

impl EntityInputHandler for ChatInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&r));
        Some(self.buffer.text()[r].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.buffer.selection();
        Some(UTF16Selection {
            range: self.range_to_utf16(&r),
            reversed: self.buffer.cursor() == r.start && !r.is_empty(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.buffer.selection());
        self.buffer.replace(range, text);
        self.marked = None;
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.buffer.selection());
        self.buffer.replace(range.clone(), text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(sel) = new_selected_range_utf16 {
            // Relative to the marked text.
            let base = self.offset_to_utf16(range.start);
            let r = self.range_from_utf16(&(base + sel.start..base + sel.end));
            self.buffer.set_selection(r);
        }
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let r = self.range_from_utf16(&range_utf16);
        let scroll = point(Pixels::ZERO, self.scroll);
        let start = l.point_for(r.start) - scroll;
        let end = l.point_for(r.end) - scroll;
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x), end.y + l.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let l = self.layout.as_ref()?;
        let o = l.offset_for_point(point(p.x, p.y + self.scroll));
        Some(self.offset_to_utf16(o))
    }
}

impl Focusable for ChatInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ChatInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("chat-input")
            .debug_selector(|| "chat-input".into())
            .key_context("ChatInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .w_full()
            .py(px(PADDING_Y))
            .child(InputElement { input: cx.entity() })
    }
}

struct InputElement {
    input: Entity<ChatInput>,
}

impl IntoElement for InputElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

struct Prepaint {
    layout: TextLayout,
    placeholder: bool,
    selection: Vec<Bounds<Pixels>>,
    cursor: Option<Bounds<Pixels>>,
}

fn base_run(text_len: usize, color: Hsla) -> TextRun {
    TextRun {
        len: text_len,
        font: font(FONT_FAMILY),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn runs_for(text: &str, color: Hsla, marked: Option<&Range<usize>>) -> Vec<TextRun> {
    let base = base_run(text.len(), color);
    match marked {
        Some(m) if m.end <= text.len() => [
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
    }
}

impl Element for InputElement {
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
        let input = self.input.read(cx);
        let (text, color) = if input.buffer.text().is_empty() {
            (input.placeholder.to_string(), input.style.placeholder)
        } else {
            (input.buffer.text().to_string(), input.style.foreground)
        };
        let runs = runs_for(&text, color, None);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let max_rows = ((MAX_HEIGHT - 2. * PADDING_Y) / LINE_HEIGHT).floor();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let paras = TextLayout::shape(&text, &runs, px(FONT_SIZE), width, window);
            let rows = TextLayout::rows(&paras).len().max(1) as f32;
            size(
                width.unwrap_or(Pixels::ZERO),
                px(LINE_HEIGHT * rows.min(max_rows)),
            )
        });
        (id, ())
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
        let placeholder = input.buffer.text().is_empty();
        let (text, color) = if placeholder {
            (input.placeholder.to_string(), input.style.placeholder)
        } else {
            (input.buffer.text().to_string(), input.style.foreground)
        };
        let runs = runs_for(&text, color, input.marked.as_ref().filter(|_| !placeholder));
        let line_height = px(LINE_HEIGHT);
        let paras = TextLayout::shape(&text, &runs, px(FONT_SIZE), Some(bounds.size.width), window);
        let rows = TextLayout::rows(&paras);
        let mut layout = TextLayout {
            text,
            paras,
            rows,
            line_height,
            origin: bounds.origin,
            bounds,
        };
        let (sel, head) = (input.buffer.selection(), input.buffer.cursor());
        let mut selection = Vec::new();
        let mut cursor = None;
        if placeholder {
            cursor = Some(Bounds::new(bounds.origin, size(px(1.), line_height)));
        } else if sel.is_empty() {
            let p = layout.point_for(head);
            cursor = Some(Bounds::new(p, size(px(1.), line_height)));
        } else {
            for (i, row) in layout.rows.iter().enumerate() {
                let (s, e) = (sel.start.max(row.start), sel.end.min(row.end));
                let through_end = sel.end > row.end;
                if s > e || (s == e && !through_end) {
                    continue;
                }
                let x0 = layout.x_in_row(row, s);
                let mut x1 = layout.x_in_row(row, e);
                if through_end && row.last_in_para {
                    // The selected line break, as VS Code draws it.
                    x1 += px(FONT_SIZE / 3.);
                }
                selection.push(Bounds::from_corners(
                    point(bounds.left() + x0, bounds.top() + line_height * i as f32),
                    point(
                        bounds.left() + x1,
                        bounds.top() + line_height * (i + 1) as f32,
                    ),
                ));
            }
        }
        // Keep the cursor in view.
        let mut scroll = input.scroll;
        let content = line_height * layout.rows.len() as f32;
        let max = (content - bounds.size.height).max(Pixels::ZERO);
        if let Some(c) = cursor {
            let top = c.top() - bounds.top();
            if top < scroll {
                scroll = top;
            } else if top + line_height > scroll + bounds.size.height {
                scroll = top + line_height - bounds.size.height;
            }
        }
        scroll = scroll.clamp(Pixels::ZERO, max);
        let shift = point(Pixels::ZERO, -scroll);
        layout.origin = bounds.origin;
        for s in &mut selection {
            s.origin += shift;
        }
        if let Some(c) = &mut cursor {
            c.origin += shift;
        }
        self.input.update(cx, |input, _| input.scroll = scroll);
        Prepaint {
            layout,
            placeholder,
            selection,
            cursor,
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
        let (focus_handle, style, scroll) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.style, input.scroll)
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let line_height = prepaint.layout.line_height;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for s in &prepaint.selection {
                window.paint_quad(fill(*s, style.selection));
            }
            let mut row = 0;
            for (_, line) in &prepaint.layout.paras {
                let y = bounds.top() + line_height * row as f32 - scroll;
                match line {
                    Some(line) => {
                        let _ = line.paint(
                            point(bounds.left(), y),
                            line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        row += line.wrap_boundaries.len() + 1;
                    }
                    None => row += 1,
                }
            }
            if focus_handle.is_focused(window)
                && let Some(c) = prepaint.cursor
            {
                window.paint_quad(fill(c, style.cursor));
            }
        });
        let layout = std::mem::replace(
            &mut prepaint.layout,
            TextLayout {
                text: String::new(),
                paras: Vec::new(),
                rows: Vec::new(),
                line_height,
                origin: bounds.origin,
                bounds,
            },
        );
        let placeholder = prepaint.placeholder;
        self.input.update(cx, |input, _| {
            // Positions come from the real text, never from the placeholder.
            input.layout = (!placeholder).then_some(layout);
        });
    }
}
