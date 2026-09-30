//! Content widgets (VS Code `IContentWidget`): a view shown at a text position, below its
//! line or above it, such as the suggest widget. Whoever shows one sizes it and picks the
//! side from [`EditorView::line_box`]; the editor keeps it at the position's x (clamped
//! into the editor) as the text scrolls.
use crate::EditorView;
use gpui::{AnyElement, AnyView, Context, div, prelude::*, px};

#[derive(Clone)]
pub struct ContentWidget {
    pub view: AnyView,
    /// The buffer offset it is anchored at.
    pub offset: usize,
    /// Above the line (`ContentWidgetPositionPreference.ABOVE`), else below it.
    pub above: bool,
    /// Its outer size, borders included.
    pub width: f32,
    pub height: f32,
}

/// Where a line is in the editor, from the last frame, in pixels from the editor's
/// top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBox {
    pub top: f32,
    pub bottom: f32,
    /// The position's x.
    pub x: f32,
    pub editor_width: f32,
    pub editor_height: f32,
}

impl EditorView {
    /// Show `widget` (or none); one at a time.
    pub fn set_content_widget(&mut self, widget: Option<ContentWidget>, cx: &mut Context<Self>) {
        self.content_widget = widget;
        cx.notify();
    }

    pub fn content_widget(&self) -> Option<&ContentWidget> {
        self.content_widget.as_ref()
    }

    /// `offset`'s line and x in the last frame; `None` before one, or when the line is out
    /// of view.
    pub fn line_box(&self, offset: usize) -> Option<LineBox> {
        let l = self.layout.as_ref()?;
        let offset = offset.min(self.editor.rope().len_bytes());
        let row = self.editor.display_point(offset).row;
        let (line, shaped) = l.rows.iter().find(|(line, _)| line.row == row)?;
        let lh = l.metrics.line_height;
        let top = (self.editor.layout_row(row) - self.editor.scroll_row()) * lh;
        let col = offset
            .saturating_sub(line.buffer_start)
            .min(line.buffer_len);
        let x = l.text_x + shaped.x_for_index(line.text_index(col)).as_f32() - self.scroll_x;
        Some(LineBox {
            top,
            bottom: top + lh,
            x,
            editor_width: l.bounds.size.width.as_f32(),
            editor_height: l.bounds.size.height.as_f32(),
        })
    }

    /// `_layoutBoxInViewport`: at the position's x, moved left to fit the editor's width.
    pub(crate) fn render_content_widget(&self) -> Option<AnyElement> {
        let w = self.content_widget.as_ref()?;
        let b = self.line_box(w.offset)?;
        let left = b.x.min(b.editor_width - w.width).max(0.0);
        let top = if w.above { b.top - w.height } else { b.bottom };
        Some(
            div()
                .id("content-widget")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w.width))
                .h(px(w.height))
                .occlude()
                .child(w.view.clone())
                .into_any_element(),
        )
    }
}
