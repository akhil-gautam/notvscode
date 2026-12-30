//! The view's side of the matching-bracket and selection highlights: which frame recomputes
//! them. The brackets need no timer (the editor caches its lookup by version, selections and
//! mode); the selection occurrences are searched at once for a selection or find change and
//! 300 ms after a content change (`mae.updateSoon`), the list being empty meanwhile.
use crate::{EditorView, plan::HighlightState};
use gpui::Context;
use nv_editor::{FindState, SELECTION_HIGHLIGHT_DELAY_MS};
use nv_text::Selections;
use nv_widgets::busy;
use std::{ops::Range, rc::Rc, time::Duration};

/// What the last list was searched for.
#[derive(Default)]
pub(crate) struct HighlightFrame {
    started: bool,
    version: u64,
    selections: Option<Selections>,
    find: Option<FindState>,
    options: Option<(bool, u32, bool, nv_settings::SelectedTextMatchMode)>,
    text_focused: bool,
    list: Rc<[Range<usize>]>,
    list_epoch: u64,
    /// A content change is waiting out its 300 ms.
    waiting: bool,
    /// The wait is over: search at the next frame.
    due: bool,
    epoch: u64,
    task: Option<gpui::Task<()>>,
}

fn same_find(a: &FindState, b: &FindState) -> bool {
    (a.revealed, a.is_regex, a.whole_word, a.match_case)
        == (b.revealed, b.is_regex, b.whole_word, b.match_case)
        && a.search == b.search
}

impl EditorView {
    /// Tell the selection highlight a document highlight provider is registered (the
    /// occurrences are then its marks, not the overview ruler's and the minimap's).
    pub fn set_document_highlights_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.document_highlights_active != active {
            self.document_highlights_active = active;
            cx.notify();
        }
    }

    /// The lists for this frame.
    pub(crate) fn frame_highlights(&mut self, cx: &mut Context<Self>) -> HighlightState {
        let widget_focused = self.focused || self.widget_focused;
        let brackets =
            crate::plan::refresh_brackets(&mut self.editor, &self.style.display, widget_focused);
        let d = &self.style.display;
        let options = (
            d.selection_highlight,
            d.selection_highlight_max_length,
            d.selection_highlight_multiline,
            d.selected_text_match_mode,
        );
        let h = &mut self.highlight;
        let version = self.editor.version();
        let content_changed = h.started && version != h.version;
        let other_changed = !h.started
            || h.selections.as_ref() != Some(self.editor.selections())
            || !h
                .find
                .as_ref()
                .is_some_and(|f| same_find(f, self.editor.find_state()))
            || h.options != Some(options)
            || h.text_focused != self.focused;
        if other_changed {
            h.selections = Some(self.editor.selections().clone());
            if !h
                .find
                .as_ref()
                .is_some_and(|f| same_find(f, self.editor.find_state()))
            {
                h.find = Some(self.editor.find_state().clone());
            }
            h.options = Some(options);
            h.text_focused = self.focused;
        }
        h.version = version;
        let was_started = std::mem::replace(&mut h.started, true);
        if content_changed {
            // A new search 300 ms after the last edit; nothing is painted until then.
            h.list = Rc::from([]);
            h.list_epoch += 1;
            h.waiting = true;
            h.due = false;
            h.epoch += 1;
            let (epoch, window) = (h.epoch, self.window);
            h.task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(SELECTION_HIGHLIGHT_DELAY_MS))
                    .await;
                busy::update_when_free(window, &this, cx, |this, cx| {
                    if this.highlight.epoch == epoch {
                        this.highlight.due = true;
                        cx.notify();
                    }
                })
                .await;
            }));
        } else if other_changed || h.due || !was_started {
            h.task = None;
            h.waiting = false;
            h.due = false;
            h.epoch += 1;
            let next = crate::plan::refresh_selection_highlights(
                &mut self.editor,
                &self.style.display,
                self.focused,
                &h.list,
            );
            if !Rc::ptr_eq(&h.list, &next) {
                h.list_epoch += 1;
            }
            h.list = next;
        }
        HighlightState {
            brackets,
            selection: h.list.clone(),
            selection_epoch: h.list_epoch,
        }
    }
}
