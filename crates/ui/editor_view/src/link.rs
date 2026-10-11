//! The cmd gesture of Go to Definition (VS Code `ClickLinkGesture`): with cmd held the view
//! reports the text under the pointer ([`EditorEvent::LinkHover`]); whoever resolves it sets
//! the link ([`EditorView::set_link`]), which is underlined in `editorLink.activeForeground`
//! under a pointing hand. A cmd+click that does not drag reports [`EditorEvent::LinkClick`].
use crate::{EditorEvent, EditorView};
use gpui::{Context, Modifiers, MouseMoveEvent, Pixels, Point};
use std::ops::Range;

impl EditorView {
    /// The link under the pointer, or none.
    pub fn set_link(&mut self, range: Option<Range<usize>>, cx: &mut Context<Self>) {
        if self.link != range {
            self.link = range;
            cx.notify();
        }
    }

    pub fn link(&self) -> Option<&Range<usize>> {
        self.link.as_ref()
    }

    /// cmd went down with the left button: a click that ends where it started is a link
    /// click.
    pub(crate) fn link_mouse_down(&mut self, modifiers: Modifiers, offset: usize) {
        self.link_down =
            (modifiers.platform && !modifiers.shift && !modifiers.alt).then_some(offset);
    }

    /// The pointer moved over the text.
    pub(crate) fn link_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if ev.pressed_button.is_some() {
            return;
        }
        if ev.modifiers.platform {
            self.link_hover_at(ev.position, cx);
        } else {
            self.end_link_hover(cx);
        }
    }

    fn link_hover_at(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        // The sticky widget covers the text under it.
        let Some(offset) = self
            .text_offset_at(position)
            .filter(|_| self.sticky_hit(position).is_none())
        else {
            self.end_link_hover(cx);
            return;
        };
        if self.link_hover != Some(offset) {
            self.link_hover = Some(offset);
            cx.emit(EditorEvent::LinkHover(Some(offset)));
        }
    }

    /// cmd went up or the pointer left: the link goes.
    pub(crate) fn end_link_hover(&mut self, cx: &mut Context<Self>) {
        if self.link_hover.take().is_some() {
            cx.emit(EditorEvent::LinkHover(None));
        }
        self.set_link(None, cx);
    }

    pub(crate) fn link_modifiers_changed(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if !modifiers.platform {
            self.end_link_hover(cx);
        } else if let Some(position) = self.pointer {
            self.link_hover_at(position, cx);
        }
    }

    /// The left button went up: after a cmd press that did not select anything, a link
    /// click at the cursor.
    pub(crate) fn link_mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some(offset) = self.link_down.take() else {
            return;
        };
        let primary = self.editor.selections().primary();
        if primary.is_empty() && primary.head == offset {
            cx.emit(EditorEvent::LinkClick(offset));
        }
    }

    /// Report where the pointer rests when that changes.
    pub(crate) fn report_mouse_hover(&mut self, offset: Option<usize>, cx: &mut Context<Self>) {
        if self.mouse_hover != offset {
            self.mouse_hover = offset;
            cx.emit(EditorEvent::MouseHover(offset));
        }
    }

    /// The buffer offset of the text under `position`, if it is over the text area's rows and
    /// not in the empty space past a line's end.
    pub(crate) fn text_offset_at(&self, position: Point<Pixels>) -> Option<usize> {
        let l = self.layout.as_ref()?;
        let x = (position.x - l.bounds.origin.x).as_f32();
        let y = (position.y - l.bounds.origin.y).as_f32();
        if x < l.text_x || y < 0.0 || y >= l.metrics.height {
            return None;
        }
        let row_f = self.editor.scroll_row() + y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f >= self.editor.layout_row(last) + 1.0 {
            return None;
        }
        // VS Code reports text (not empty space) only up to half a character past the end
        // of the line's text (`CONTENT_EMPTY` with a small horizontal distance).
        let row = self.editor.row_at_layout(row_f);
        if let Some((line, shaped)) = l.rows.iter().find(|(line, _)| line.row == row) {
            let text_x = x - l.text_x + self.scroll_x;
            let end = shaped.x_for_index(line.text.len()).as_f32();
            if text_x > end + l.metrics.digit_width / 2.0 {
                return None;
            }
        }
        Some(self.offset_for_position(position))
    }
}
