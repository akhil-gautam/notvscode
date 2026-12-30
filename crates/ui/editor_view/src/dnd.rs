//! Mouse drag and drop of selected text, VS Code 1.143.0 `MouseHandler` DND branch
//! (`_mouseDownOperation.start` around WB 1044091) and `DragAndDropController`
//! (`_1e` around WB 2957100-2960700).
use crate::EditorView;
use gpui::{
    Context, CursorStyle, KeyDownEvent, KeyUpEvent, Modifiers, MouseDownEvent, Pixels, Point,
    point, px,
};
use nv_text::{Bias, Selections};
use std::ops::Range;

/// State of a gesture that pressed inside the primary selection (VS Code `_isActive` with
/// `isDragAndDrop`, plus `DragAndDropController`'s `_dragSelection` / `_modifierPressed`).
pub(crate) struct DndDrag {
    /// The dragged range (the primary selection at the press).
    pub source: Range<usize>,
    /// Current `mouseStyle` (`"text"` before the first drag move, then `"default"` or `"copy"`).
    pub cursor: CursorStyle,
    /// `DragAndDropController._modifierPressed`: Alt held since keydown, for `event.altKey || _modifierPressed`.
    pub alt_held: bool,
    /// Document version at the press; a text change invalidates the source range.
    pub version: u64,
    /// Offset of the `.dnd-target` decoration (None: decoration removed).
    pub target: Option<usize>,
    /// Whether a mouse drag fired (`_dragSelection !== null`).
    pub moved: bool,
}

impl EditorView {
    /// Mouse down on content text (type 6): start DND when the bundle's mouse handler does
    /// (`!readOnly && dragAndDrop && !columnSelection && !altKey && detail < 2 && primary non-empty
    /// && contains position`), without dispatching the normal click (`_dispatchMouse` skipped).
    pub(crate) fn try_start_dnd(&mut self, ev: &MouseDownEvent) -> Option<usize> {
        if ev.click_count >= 2
            || ev.modifiers.alt
            || self.editor.is_dragging()
            || self.sticky.focused.is_some()
        {
            return None;
        }
        let offset = self.content_text_offset(ev.position)?;
        let source = self.editor.drag_source_at(offset)?;
        self.fold_press = None;
        self.dnd = Some(DndDrag {
            source,
            cursor: CursorStyle::IBeam,
            alt_held: false,
            version: self.editor.version(),
            target: None,
            moved: false,
        });
        Some(offset)
    }

    /// `MouseTargetType.ContentText` (6): over a line's glyphs, not its margin, past its end,
    /// on an empty line, below the last line, or on a widget/scrollbar.
    fn content_text_offset(&self, position: Point<Pixels>) -> Option<usize> {
        let l = self.layout.as_ref()?;
        let local_x = (position.x - l.bounds.origin.x).as_f32();
        let local_y = (position.y - l.bounds.origin.y).as_f32();
        if local_x < l.text_x
            || local_y < 0.0
            || local_y >= l.metrics.height
            || l.metrics.line_height <= 0.0
            || self.scrollbar_context_at(position)
            || self.sticky_hit(position).is_some()
        {
            return None;
        }
        let row_f = self.editor.scroll_row() + local_y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f >= self.editor.layout_row(last) + 1.0 {
            return None;
        }
        let row = self.editor.row_at_layout(row_f);
        let (line, shaped) = crate::element::find_shaped_row(&l.rows, row)?;
        let line_end_x = shaped.x_for_index(line.text.len()).as_f32();
        let content_x = local_x - l.text_x + self.scroll_x;
        if content_x >= line_end_x {
            return None;
        }
        Some(self.offset_for_position(position))
    }

    /// `onMouseDrag`: Alt sets the copy cursor (`x1e`), the target position outside the drag
    /// selection shows `dnd-target` and `revealPosition(pos, 1)` (minimal scroll into view);
    /// inside the drag selection the decoration is removed.
    pub(crate) fn dnd_drag_to(
        &mut self,
        position: Point<Pixels>,
        alt: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(dnd) = self.dnd.as_ref() else {
            return;
        };
        if self.editor.version() != dnd.version
            || !self.editor.options.drag_and_drop
            || self.editor.options.column_selection
            || self.editor.options.read_only
        {
            self.cancel_dnd(cx);
            return;
        }
        let source = dnd.source.clone();
        let offset = self.hover_offset_at(position);
        let target = if offset >= source.start && offset <= source.end {
            None
        } else {
            Some(offset)
        };
        if let Some(d) = self.dnd.as_mut() {
            d.cursor = if alt {
                CursorStyle::DragCopy
            } else {
                CursorStyle::Arrow
            };
            d.alt_held = alt;
            d.moved = true;
            d.target = target;
        }
        if let Some(t) = target {
            self.reveal_dnd_target(t, cx);
        }
        cx.notify();
    }

    /// Position carried by `onMouseDrag` outside the text lines (`_getPositionOutsideEditor`
    /// gives column 1 above, the row under the pointer elsewhere).
    fn hover_offset_at(&self, position: Point<Pixels>) -> usize {
        let Some(l) = &self.layout else {
            return self.editor.selections().primary().head;
        };
        let local_y = (position.y - l.bounds.origin.y).as_f32();
        let row_f = self.editor.scroll_row() + local_y / l.metrics.line_height;
        if row_f < 0.0 {
            let row = self.editor.row_at_layout(row_f.max(0.0));
            self.editor
                .offset_at(nv_display::DisplayPoint::new(row, 0), Bias::Left)
        } else {
            self.offset_for_position(position)
        }
    }

    /// `revealPosition(pos, 1)`: type 1 is smooth scrolling, vertical type 0 (minimum scrolling),
    /// horizontal reveal of the position (`_sendRevealRange` / `_computeScrollTopToRevealRange`).
    fn reveal_dnd_target(&mut self, offset: usize, cx: &mut Context<Self>) {
        let drow = self.editor.display_point(offset).row;
        let lrow = self.editor.layout_row(drow);
        let x_new = self.dnd_horizontal_reveal(offset);
        self.update_editor(cx, |ed| ed.reveal_layout_rows(lrow, lrow + 1.0));
        if let Some(x) = x_new {
            self.set_scroll_x(x, cx);
        }
    }

    fn dnd_horizontal_reveal(&self, offset: usize) -> Option<f32> {
        let l = self.layout.as_ref()?;
        let dp = self.editor.display_point(offset);
        let x_in_line = match crate::element::find_shaped_row(&l.rows, dp.row) {
            Some((line, shaped)) => shaped
                .x_for_index(line.text_index(offset.saturating_sub(line.buffer_start)))
                .as_f32(),
            None => dp.column as f32 * l.metrics.digit_width,
        };
        let width = l
            .metrics
            .content_width(crate::plan::line_count(&self.editor))
            - crate::plan::SCROLLBAR_WIDTH;
        let len = width.max(1.0);
        let scroll_x = self.scroll_x;
        if x_in_line < scroll_x {
            Some(x_in_line.max(0.0))
        } else if x_in_line > scroll_x + len {
            Some((x_in_line - len).max(0.0))
        } else {
            None
        }
    }

    /// Where a drop lands: content (type 6/7) at the hit offset, or margin (type 2/3/4) at the
    /// line start (`_hitTestMargin` position is the line's start position). `None` for outside
    /// the editor, scrollbars/minimap and overlay widgets (`_onEditorMouseDrop` does nothing then).
    fn drop_offset_at(&self, position: Point<Pixels>) -> Option<usize> {
        let l = self.layout.as_ref()?;
        let local_x = (position.x - l.bounds.origin.x).as_f32();
        let local_y = (position.y - l.bounds.origin.y).as_f32();
        if local_x < 0.0
            || local_x >= l.metrics.width
            || local_y < 0.0
            || local_y >= l.metrics.height
        {
            return None;
        }
        if self.sticky_hit(position).is_some() || self.scrollbar_context_at(position) {
            return None;
        }
        if local_x < l.text_x {
            let off = self.offset_for_position(point(l.bounds.origin.x + px(l.text_x), position.y));
            let rope = self.editor.rope();
            return Some(rope.line_to_byte(rope.byte_to_line(off)));
        }
        Some(self.offset_for_position(position))
    }

    /// `DragAndDropController._onEditorMouseDrop` for a gesture that started DND, with state
    /// reset (`mouseStyle` back to `"text"`, decoration removed). `dnd` was already taken out
    /// of `self.dnd` by `end_drag`.
    pub(crate) fn finish_dnd(
        &mut self,
        dnd: DndDrag,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.sticky.focused.is_some() {
            cx.notify();
            return;
        }
        if self.editor.version() != dnd.version
            || !self.editor.options.drag_and_drop
            || self.editor.options.column_selection
            || self.editor.options.read_only
        {
            cx.notify();
            return;
        }
        if let Some(target) = self.drop_offset_at(position) {
            self.update_editor(cx, |ed| {
                if !dnd.moved {
                    // `_dragSelection === null`: shift extends from selectionStart, else collapse
                    // the selections containing the target to the target.
                    if modifiers.shift {
                        let anchor = ed.selections().primary().anchor;
                        ed.set_selections(Selections::single(nv_text::SelRange::new(
                            anchor, target,
                        )));
                    } else {
                        let sels = ed.selections();
                        let primary = sels.primary_index();
                        let ranges: Vec<nv_text::SelRange> = sels
                            .ranges()
                            .iter()
                            .map(|r| {
                                if target >= r.start() && target <= r.end() {
                                    nv_text::SelRange::cursor(target)
                                } else {
                                    *r
                                }
                            })
                            .collect();
                        ed.set_selections(Selections::from_ranges(ranges, primary));
                    }
                    ed.mouse_up();
                } else {
                    let copy = modifiers.alt || dnd.alt_held;
                    ed.drop_text(dnd.source.clone(), target, copy);
                    ed.mouse_up();
                }
            });
        }
        cx.notify();
    }

    pub(crate) fn cancel_dnd(&mut self, cx: &mut Context<Self>) {
        if self.dnd.take().is_some() {
            cx.notify();
        }
    }

    /// `onEditorKeyDown` (Alt sets `_modifierPressed` and `mouseStyle: copy` while pressed) and
    /// the `MouseMoveMonitor` keydown listener (any non-modifier key cancels DND).
    pub(crate) fn dnd_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.dnd.is_none() {
            return;
        }
        let key = ev.keystroke.key.as_str();
        if matches!(
            key,
            "shift" | "alt" | "control" | "ctrl" | "cmd" | "meta" | "caps_lock" | "fn"
        ) {
            if key == "alt"
                && self.editor.options.drag_and_drop
                && !self.editor.options.column_selection
                && let Some(d) = self.dnd.as_mut()
            {
                d.alt_held = true;
                d.cursor = CursorStyle::DragCopy;
                cx.notify();
            }
            return;
        }
        self.cancel_dnd(cx);
    }

    pub(crate) fn dnd_key_up(&mut self, ev: &KeyUpEvent, cx: &mut Context<Self>) {
        if ev.keystroke.key != "alt"
            || !self.editor.options.drag_and_drop
            || self.editor.options.column_selection
        {
            return;
        }
        if let Some(d) = self.dnd.as_mut() {
            d.alt_held = false;
            d.cursor = CursorStyle::Arrow;
            cx.notify();
        }
    }

    pub(crate) fn dnd_modifiers_changed(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if !self.editor.options.drag_and_drop || self.editor.options.column_selection {
            return;
        }
        if let Some(d) = self.dnd.as_mut()
            && d.alt_held != modifiers.alt
        {
            d.alt_held = modifiers.alt;
            d.cursor = if modifiers.alt {
                CursorStyle::DragCopy
            } else {
                CursorStyle::Arrow
            };
            cx.notify();
        }
    }
}
