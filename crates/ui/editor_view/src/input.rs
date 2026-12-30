//! macOS text input: typed characters (`insertText:`) and IME composition (`setMarkedText:`)
//! arrive here in UTF-16 offsets; the rope converts them.
use crate::EditorView;
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

impl EditorView {
    fn to_bytes(&self, r: &Range<usize>) -> Range<usize> {
        let rope = self.editor.rope();
        rope.utf16_to_byte(r.start)..rope.utf16_to_byte(r.end.max(r.start))
    }

    fn to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let rope = self.editor.rope();
        rope.byte_to_utf16(r.start)..rope.byte_to_utf16(r.end)
    }
}

/// Byte offset of UTF-16 offset `u` inside `text` (clamped to a char boundary).
fn utf16_to_byte_in(text: &str, u: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= u {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.to_bytes(&range_utf16);
        actual_range.replace(self.to_utf16(&bytes));
        Some(self.editor.rope().slice(bytes).into_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let p = *self.editor.selections().primary();
        Some(UTF16Selection {
            range: self.to_utf16(&p.range()),
            reversed: p.is_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| self.to_utf16(m))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.editor.end_composition();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sticky.focused.is_some() {
            return;
        }
        let range = range_utf16
            .map(|r| self.to_bytes(&r))
            .or_else(|| self.marked.take());
        self.marked = None;
        // Announced first, so listeners see it before the change (VS Code `onWillType`),
        // with the text already there.
        if !self.editor.options.read_only {
            cx.emit(crate::EditorEvent::Typed);
        }
        if let Err(err) = self.update_editor(cx, |ed| ed.input_text(range, text)) {
            tracing::warn!(%err, "text input failed");
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sticky.focused.is_some() {
            return;
        }
        let range = range_utf16
            .map(|r| self.to_bytes(&r))
            .or_else(|| self.marked.clone());
        let selected = new_selected_range_utf16
            .map(|r| utf16_to_byte_in(text, r.start)..utf16_to_byte_in(text, r.end.max(r.start)));
        match self.update_editor(cx, |ed| ed.input_marked(range, text, selected)) {
            Ok(marked) => self.marked = marked,
            Err(err) => {
                self.marked = None;
                tracing::warn!(%err, "composition failed");
            }
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let bytes = self.to_bytes(&range_utf16);
        let row = self.editor.display_point(bytes.start).row;
        let (line, shaped) = crate::element::find_shaped_row(&l.rows, row)?;
        let x_of = |b: usize| {
            let col = b.saturating_sub(line.buffer_start).min(line.buffer_len);
            shaped.x_for_index(line.text_index(col))
        };
        let x0 = x_of(bytes.start);
        let x1 = if self.editor.display_point(bytes.end).row == row {
            x_of(bytes.end)
        } else {
            shaped.width()
        };
        let y = (self.editor.layout_row(row) - l.scroll_row) * l.metrics.line_height;
        Some(Bounds::new(
            point(
                l.bounds.origin.x + px(l.text_x - l.scroll_x) + x0,
                l.bounds.origin.y + px(y),
            ),
            size((x1 - x0).max(px(0.)), px(l.metrics.line_height)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        let offset = self.offset_for_position(point);
        Some(self.editor.rope().byte_to_utf16(offset))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.sticky.focused.is_none()
    }
}
