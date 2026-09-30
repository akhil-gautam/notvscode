use crate::{
    EditorElement, EditorStyle,
    cache::{LayoutKey, LineLayoutCache},
    plan::Metrics,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollWheelEvent, ShapedLine, Subscription, Window, div, prelude::*,
};
use nv_command::Args;
use nv_display::{DisplayLine, DisplayPoint};
use nv_editor::{ClickKind, ClipboardPayload, Editor};
use nv_keymap::ContextKeys;
use nv_text::Bias;
use std::{ops::Range, time::Duration};

/// VS Code's cursor blink interval.
pub const BLINK_INTERVAL: Duration = Duration::from_millis(500);

/// Context keys an editor owns; the shell clears them all when no editor has focus.
pub const CONTEXT_KEYS: [&str; 7] = [
    "editorTextFocus",
    "editorFocus",
    "textInputFocus",
    "editorHasSelection",
    "editorHasMultipleSelections",
    "editorLangId",
    "editorReadonly",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    Focused,
    Blurred,
    /// Text, selections or scroll changed (status bar, dirty dot, context keys).
    Changed,
}

/// What the last paint drew, for hit-testing and IME bounds.
pub(crate) struct LayoutSnapshot {
    pub bounds: Bounds<Pixels>,
    pub metrics: Metrics,
    pub text_x: f32,
    pub scroll_row: f32,
    pub rows: Vec<(DisplayLine, ShapedLine)>,
    pub plan: crate::plan::RenderPlan,
}

pub struct EditorView {
    pub(crate) editor: Editor,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) style: EditorStyle,
    pub(crate) marked: Option<Range<usize>>,
    pub(crate) layout: Option<LayoutSnapshot>,
    pub(crate) cache: LineLayoutCache<LayoutKey, ShapedLine>,
    pub(crate) digit_width: Option<Pixels>,
    pub(crate) focused: bool,
    pub(crate) cursor_visible: bool,
    blink_epoch: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for EditorView {}

impl EditorView {
    pub fn new(
        editor: Editor,
        style: EditorStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let subs = vec![
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.focused = true;
                this.restart_blink(cx);
                cx.emit(EditorEvent::Focused);
                cx.notify();
            }),
            // gpui blurs on window deactivation too, so an inactive window paints unfocused.
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.focused = false;
                this.cursor_visible = false;
                cx.emit(EditorEvent::Blurred);
                cx.notify();
            }),
        ];
        Self {
            editor,
            focus_handle,
            style,
            marked: None,
            layout: None,
            cache: LineLayoutCache::new(),
            digit_width: None,
            focused: false,
            cursor_visible: true,
            blink_epoch: 0,
            _subscriptions: subs,
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn style(&self) -> &EditorStyle {
        &self.style
    }

    pub fn set_style(&mut self, style: EditorStyle, cx: &mut Context<Self>) {
        self.style = style;
        self.cache.clear();
        self.digit_width = None;
        cx.notify();
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    /// What the last frame painted.
    pub fn last_plan(&self) -> Option<&crate::plan::RenderPlan> {
        self.layout.as_ref().map(|l| &l.plan)
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Mutate the editor; any text, selection or scroll change is announced, repaints, and
    /// holds the cursor solid (no blink while typing).
    pub fn update_editor<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Editor) -> R,
    ) -> R {
        let before = (
            self.editor.version(),
            self.editor.selections().clone(),
            self.editor.scroll_row(),
        );
        let result = f(&mut self.editor);
        let after = (
            self.editor.version(),
            self.editor.selections().clone(),
            self.editor.scroll_row(),
        );
        if before != after {
            if before.0 != after.0 && self.marked.is_some() {
                self.marked = None;
            }
            self.restart_blink(cx);
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
        result
    }

    /// Run an editor command by VS Code id. False when `id` is not an editor command.
    pub fn run_command(&mut self, id: &str, args: &Args, cx: &mut Context<Self>) -> bool {
        self.marked = None;
        self.update_editor(cx, |ed| match ed.run(id, args) {
            Ok(found) => found,
            Err(err) => {
                tracing::warn!(command = id, %err, "editor command failed");
                true
            }
        })
    }

    /// Context keys for the shell's `when` clauses.
    pub fn write_context(&self, ctx: &mut ContextKeys) {
        let focused = self.focused;
        ctx.set_bool("editorTextFocus", focused);
        ctx.set_bool("editorFocus", focused);
        ctx.set_bool("textInputFocus", focused);
        let sels = self.editor.selections();
        ctx.set_bool(
            "editorHasSelection",
            focused && sels.ranges().iter().any(|r| !r.is_empty()),
        );
        ctx.set_bool("editorHasMultipleSelections", focused && sels.len() > 1);
        ctx.set("editorLangId", self.editor.language().id);
        ctx.set_bool("editorReadonly", self.editor.options.read_only);
    }

    // ---- clipboard ------------------------------------------------------------------------

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let payload = self.editor.copy();
        cx.write_to_clipboard(clipboard_item(&payload));
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        let payload = self.update_editor(cx, |ed| ed.cut());
        match payload {
            Ok(p) => cx.write_to_clipboard(clipboard_item(&p)),
            Err(err) => tracing::warn!(%err, "cut failed"),
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let payload = item
            .metadata()
            .and_then(|m| serde_json::from_str::<ClipboardPayload>(m).ok());
        let text = item.text().unwrap_or_default();
        let result = self.update_editor(cx, |ed| match payload {
            // Our own copy, unchanged since: paste with its multi-cursor / whole-line shape.
            Some(p) if p.text == text => ed.paste(&p),
            _ => ed.paste_text(&text),
        });
        if let Err(err) = result {
            tracing::warn!(%err, "paste failed");
        }
    }

    // ---- blink ----------------------------------------------------------------------------

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.blink_epoch != epoch || !this.focused {
                            return false;
                        }
                        this.cursor_visible = !this.cursor_visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- geometry -------------------------------------------------------------------------

    /// Buffer offset under a window position (clamped into the text area).
    pub(crate) fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(l) = &self.layout else {
            return self.editor.selections().primary().head;
        };
        let local_y = (position.y - l.bounds.origin.y).as_f32();
        let row_f = l.scroll_row + local_y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f < 0.0 {
            return 0;
        }
        let row = (row_f.floor() as u32).min(last);
        if row_f.floor() as u32 > last {
            return self.editor.rope().len_bytes();
        }
        let x = (position.x - l.bounds.origin.x).as_f32() - l.text_x;
        match l.rows.iter().find(|(line, _)| line.row == row) {
            Some((line, shaped)) => {
                let ix = closest_text_index(line, shaped, gpui::px(x.max(0.0)));
                line.buffer_start + line.buffer_col(ix, Bias::Left)
            }
            None => {
                let col = (x.max(0.0) / l.metrics.digit_width).round() as u32;
                self.editor
                    .offset_at(DisplayPoint::new(row, col), Bias::Left)
            }
        }
    }

    // ---- input events ---------------------------------------------------------------------

    /// Enter never reaches the input handler on macOS (`insertNewline:` is dropped when not
    /// composing) and has no editor binding, so the view types the line break itself.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if ev.keystroke.key == "enter"
            && !(m.control || m.alt || m.platform || m.function)
            && self.marked.is_none()
        {
            self.run_command("type", &Args(serde_json::json!({ "text": "\n" })), cx);
            cx.stop_propagation();
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.marked = None;
        let offset = self.offset_for_position(ev.position);
        let kind = ClickKind::from_count(ev.click_count);
        let (shift, alt) = (ev.modifiers.shift, ev.modifiers.alt);
        self.update_editor(cx, |ed| ed.mouse_down(offset, kind, shift, alt));
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) || !self.editor.is_dragging() {
            return;
        }
        let offset = self.offset_for_position(ev.position);
        // Dragging past the top or bottom edge scrolls a row per move.
        let edge = self.layout.as_ref().map(|l| {
            let y = ev.position.y - l.bounds.origin.y;
            if y < gpui::px(0.) {
                -1.0
            } else if y > l.bounds.size.height {
                1.0
            } else {
                0.0
            }
        });
        self.update_editor(cx, |ed| {
            ed.mouse_drag(offset);
            if let Some(d) = edge.filter(|d| *d != 0.0) {
                ed.set_scroll_row(ed.scroll_row() + d);
            }
        });
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.update_editor(cx, |ed| ed.mouse_up());
    }

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lh = self.style.line_height;
        let dy = ev.delta.pixel_delta(lh).y;
        let rows = -(dy / lh);
        self.update_editor(cx, |ed| ed.set_scroll_row(ed.scroll_row() + rows));
    }
}

/// Nearest char boundary to `x`. (gpui's `closest_index_for_x` returns the line length for
/// any x past the start of the last glyph, so clicking the left half of the last char would
/// land after it.)
fn closest_text_index(line: &DisplayLine, shaped: &ShapedLine, x: Pixels) -> usize {
    if x >= shaped.width() {
        return line.text.len();
    }
    let ix = shaped.index_for_x(x).unwrap_or(line.text.len());
    let Some(c) = line.text.get(ix..).and_then(|t| t.chars().next()) else {
        return line.text.len();
    };
    let next = ix + c.len_utf8();
    let (left, right) = (shaped.x_for_index(ix), shaped.x_for_index(next));
    if x - left <= right - x { ix } else { next }
}

fn clipboard_item(p: &ClipboardPayload) -> ClipboardItem {
    let json = serde_json::to_string(p).expect("payload serializes");
    ClipboardItem::new_string_with_metadata(p.text.clone(), json)
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("editor")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .child(EditorElement::new(cx.entity()))
    }
}
