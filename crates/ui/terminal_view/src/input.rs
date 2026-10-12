//! Keys and text for the program: key presses xterm.js encodes (`nv_terminal::input`), and
//! typed text and IME composition from macOS (`insertText:`, `setMarkedText:`), which
//! xterm.js takes from its hidden textarea.
use crate::TerminalView;
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, KeyDownEvent, Keystroke, Pixels, Point,
    UTF16Selection, Window, point, px, size,
};
use nv_terminal::alacritty_terminal::term::TermMode;
use nv_terminal::input::{KeyAction, KeyInput, KeyModes, encode_key, paste_bytes, prepare_text};
use std::ops::Range;

pub(crate) fn key_input(k: &Keystroke) -> KeyInput {
    KeyInput {
        key: k.key.clone(),
        shift: k.modifiers.shift,
        alt: k.modifiers.alt,
        ctrl: k.modifiers.control,
        cmd: k.modifiers.platform,
    }
}

impl TerminalView {
    /// What `keystroke` does in this terminal now.
    pub fn key_action(&self, keystroke: &Keystroke) -> KeyAction {
        let mode = self.terminal.mode();
        let modes = KeyModes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            option_is_meta: self.style.behavior.option_is_meta,
        };
        encode_key(&key_input(keystroke), modes)
    }

    /// The terminal does something with this key: sends it, selects all, pages, or types
    /// it. Any other key (cmd+p, ctrl+`) goes on to the workbench even when the shell keeps
    /// its keybindings (xterm.js `_keyDown`: `if (!result.key) return true`).
    pub fn takes_key(&self, keystroke: &Keystroke) -> bool {
        match self.key_action(keystroke) {
            KeyAction::Text => {
                let m = &keystroke.modifiers;
                keystroke.key_char.is_some() && !m.control && !m.platform
            }
            _ => true,
        }
    }

    /// Input for the program, typed by the user: scrolls down, clears the selection and
    /// restarts the blink.
    pub fn send_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.terminal.user_input(bytes);
        self.restart_blink(cx);
        cx.notify();
    }

    /// `workbench.action.terminal.sendSequence` / `sendText`: line breaks become Enter.
    pub fn send_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.send_input(prepare_text(text).into_bytes(), cx);
    }

    /// `ITerminalInstance.sendText(text, shouldExecute, bracketedPasteMode)`: the text for the
    /// program, in brackets when `bracketed` and the program turned bracketed paste on (what
    /// the `ignoreBracketedPasteMode` setting says is not looked at, as in VS Code), line
    /// breaks as Enter, and Enter at the end when `execute`.
    pub fn send_text_to_run(
        &mut self,
        text: &str,
        execute: bool,
        bracketed: bool,
        cx: &mut Context<Self>,
    ) {
        let bracketed = bracketed && self.terminal.mode().contains(TermMode::BRACKETED_PASTE);
        self.send_input(
            nv_terminal::input::send_text_bytes(text, execute, bracketed),
            cx,
        );
    }

    pub(crate) fn on_key_down(
        &mut self,
        ev: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() {
            // The IME owns keys while composing.
            return;
        }
        match self.key_action(&ev.keystroke) {
            KeyAction::Send(bytes) => {
                self.send_input(bytes, cx);
                cx.stop_propagation();
            }
            KeyAction::SelectAll => {
                self.select_all(cx);
                cx.stop_propagation();
            }
            action @ (KeyAction::PageUp | KeyAction::PageDown) => {
                self.terminal.scroll_page(action == KeyAction::PageUp);
                cx.notify();
                cx.stop_propagation();
            }
            KeyAction::Text => {}
        }
    }

    // ---- clipboard ------------------------------------------------------------------------

    /// Copy the selection (`workbench.action.terminal.copySelection`); `false` when nothing
    /// is selected.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        match self.terminal.selection_text() {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                true
            }
            None => false,
        }
    }

    /// Paste the clipboard's text (`workbench.action.terminal.paste`), bracketed when the
    /// program asked for it.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
            return;
        };
        self.paste_text(&text, cx);
    }

    /// Whether a paste is sent bracketed: the program asked for it and the setting does not
    /// ignore that.
    pub fn bracketed_paste(&self) -> bool {
        self.terminal.mode().contains(TermMode::BRACKETED_PASTE)
            && !self.style.behavior.ignore_bracketed_paste
    }

    pub fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let bracketed = self.bracketed_paste();
        self.send_input(paste_bytes(text, bracketed), cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.terminal.select_all();
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.terminal.clear_selection();
        cx.notify();
    }

    pub fn has_selection(&self) -> bool {
        self.terminal.has_selection()
    }

    /// The composition the IME is showing.
    pub fn marked_text(&self) -> Option<&str> {
        self.marked.as_deref()
    }

    /// Where the cursor cell is on screen (the IME's candidate window goes below it).
    fn cursor_bounds(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        let g = self.measured?.geometry;
        let frame = self.terminal.frame(self.frame_options());
        let c = frame.cursor?;
        let origin = crate::element::content_origin(bounds);
        Some(Bounds::new(
            point(
                origin.x + px(c.col as f32 * g.cell_width_pt()),
                origin.y + px(c.row as f32 * g.cell_height_pt()),
            ),
            size(px(g.cell_width_pt()), px(g.cell_height_pt())),
        ))
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        actual_range.replace(0..0);
        Some(String::new())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        if !text.is_empty() {
            self.send_text(text, cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds()
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
