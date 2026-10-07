//! VS Code's `MessageController`: a one-line message above a position (below it on the
//! top line), such as `No definition found for 'x'`. It closes when the cursor moves, the
//! text changes, the editor blurs or shows another text, the pointer moves more than three
//! lines away, or on escape (`leaveEditorMessage`).
use crate::EditorView;
use gpui::{
    AnyElement, Bounds, Context, Font, PathBuilder, SharedString, TextRun, Window, canvas, div,
    point, prelude::*, px,
};

/// `.monaco-editor-overlaymessage`: 8px for the anchor between the message and its line.
const ANCHOR: f32 = 8.0;
/// The message text: the workbench's 13px, `line-height: normal`.
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 16.0;
/// `.message`: 2px 4px padding and a 1px border.
const MESSAGE_HEIGHT: f32 = LINE_HEIGHT + 2.0 * 2.0 + 2.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayMessage {
    pub text: SharedString,
    pub offset: usize,
}

impl EditorView {
    /// Show `text` at `offset` (VS Code `MessageController.showMessage`), revealing its line
    /// in the centre if it is out of view.
    pub fn show_message(
        &mut self,
        text: impl Into<SharedString>,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        let offset = offset.min(self.editor.rope().len_bytes());
        self.update_editor(cx, |e| e.reveal_offset_center_if_outside(offset));
        self.message = Some(OverlayMessage {
            text: text.into(),
            offset,
        });
        cx.notify();
    }

    /// `leaveEditorMessage`.
    pub fn close_message(&mut self, cx: &mut Context<Self>) {
        if self.message.take().is_some() {
            cx.notify();
        }
    }

    /// The message's text while one shows (`messageVisible`).
    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|m| m.text.as_ref())
    }

    /// The pointer moved to `row`: more than three lines from the message closes it.
    pub(crate) fn message_pointer_row(&mut self, row: u32, cx: &mut Context<Self>) {
        let Some(m) = &self.message else { return };
        let line = self.editor.rope().byte_to_line(m.offset) as i64;
        if (row as i64 - line).abs() > 3 {
            self.close_message(cx);
        }
    }

    pub(crate) fn render_message(&self, window: &mut Window) -> Option<AnyElement> {
        let m = self.message.as_ref()?;
        let l = self.layout.as_ref()?;
        let lh = l.metrics.line_height;
        let rope = self.editor.rope();
        let row = self.editor.display_point(m.offset).row;
        let top = (self.editor.layout_row(row) - self.editor.scroll_row()) * lh;
        // The position's x: the line's text before it, in the editor font.
        let line_start = rope.line_to_byte(rope.byte_to_line(m.offset));
        let before = rope.slice(line_start..m.offset).replace('\t', "    ");
        let font = Font {
            family: self.style.font_family.clone(),
            ..Font::default()
        };
        let width = if before.is_empty() {
            0.0
        } else {
            let run = TextRun {
                len: before.len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(
                    before.into(),
                    self.font_at(self.zoom_applied).0,
                    &[run],
                    None,
                )
                .width()
                .as_f32()
        };
        let x = l.text_x + width - self.scroll_x;
        // Above the line when it fits, else below it.
        let above = top - MESSAGE_HEIGHT - ANCHOR >= 0.0;
        let y = if above {
            top - MESSAGE_HEIGHT - ANCHOR
        } else {
            top + lh
        };
        let s = &self.style.message;
        let border = s.border;
        let anchor = canvas(
            |_, _, _| {},
            move |bounds: Bounds<gpui::Pixels>, _, window, _| {
                // A CSS border triangle 16px wide, pointing at the line.
                let o = bounds.origin;
                let (a, b, tip) = if above {
                    (
                        point(o.x, o.y),
                        point(o.x + px(16.), o.y),
                        point(o.x + px(8.), o.y + px(ANCHOR)),
                    )
                } else {
                    (
                        point(o.x, o.y + px(ANCHOR)),
                        point(o.x + px(16.), o.y + px(ANCHOR)),
                        point(o.x + px(8.), o.y),
                    )
                };
                let mut path = PathBuilder::fill();
                path.add_polygon(&[a, b, tip], true);
                if let Ok(path) = path.build() {
                    window.paint_path(path, border);
                }
            },
        )
        .absolute()
        .left(px(2.))
        .w(px(16.))
        .h(px(ANCHOR));
        let anchor = if above {
            anchor.top(px(MESSAGE_HEIGHT))
        } else {
            anchor.top_0()
        };
        Some(
            div()
                .debug_selector(|| "editor-message".into())
                .absolute()
                // `margin-left: -6px`.
                .left(px(x - 6.0))
                .top(px(y))
                .when(above, |d| d.pb(px(ANCHOR)))
                .when(!above, |d| d.pt(px(ANCHOR)))
                .child(
                    div()
                        .px(px(4.))
                        .py(px(2.))
                        .border_1()
                        .border_color(border)
                        .rounded(px(3.))
                        .bg(s.background)
                        .text_color(s.foreground)
                        .text_size(px(FONT_SIZE))
                        .line_height(px(LINE_HEIGHT))
                        .whitespace_nowrap()
                        .child(m.text.clone()),
                )
                .child(anchor)
                .into_any_element(),
        )
    }
}
