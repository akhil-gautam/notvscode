//! Occurrence highlights (VS Code `wordHighlighter.ts`). When the cursor comes to rest on a
//! word (50ms after it moves, or when the editor gains focus), the document's server's
//! `textDocument/documentHighlight` marks the word's occurrences: writes strongly, reads
//! and text matches lightly. Without a server, or when it answers nothing, every whole-word,
//! case-sensitive match of the word is marked. Moving within a marked occurrence keeps them;
//! typing, an edit, leaving the word, or the editor losing focus clears them. F7 and
//! Shift+F7 go to the next and previous one, wrapping around.
use crate::{
    definition::word_at,
    documents::{DocId, update_workbench},
    workbench::Workbench,
};
use gpui::{Context, Entity, Window};
use nv_editor_view::{EditorView, WordHighlight};
use nv_keymap::ContextKeys;
use nv_lsp::lsp::{
    DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams, TextDocumentIdentifier,
    TextDocumentPositionParams, request::DocumentHighlightRequest,
};
use nv_text::Rope;
use std::{ops::Range, time::Duration};

/// `runDelayer`: the cursor rests this long before the occurrences are asked for.
const RUN_DELAY: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(crate) struct WordHighlightState {
    /// Numbers runs: a wait or reply of an older one does nothing.
    epoch: u64,
    /// A run is waiting or asking.
    running: bool,
    shown: Option<Shown>,
    /// The document and text version the last change event saw: a new version is an
    /// edit, which clears the highlights instead of looking again.
    seen: Option<(DocId, u64)>,
    /// The request in flight: dropping it cancels the request at the server.
    task: Option<gpui::Task<()>>,
    /// When the cursor last moved: `editor.occurrencesHighlightDelay` counts from there
    /// (`_lastCursorPositionChangeTime`). `None` for the trigger command, which waits for
    /// nothing.
    moved_at: Option<std::time::Instant>,
}

struct Shown {
    doc: DocId,
    view: Entity<EditorView>,
    ranges: Vec<Range<usize>>,
}

/// `Bqo`: LSP `Write` is `wordHighlightStrong`, `Read` is `wordHighlight`, `Text` (the
/// default) is `wordHighlightText`.
fn kind_of(h: &DocumentHighlight) -> WordHighlight {
    match h.kind {
        Some(DocumentHighlightKind::WRITE) => WordHighlight::Write,
        Some(DocumentHighlightKind::READ) => WordHighlight::Read,
        _ => WordHighlight::Text,
    }
}

/// `findMatches`' default limit: the scan stops at this many matches.
const MAX_TEXTUAL_MATCHES: usize = 999;
/// Above this size only the lines around the cursor are scanned.
const WHOLE_DOCUMENT_BYTES: usize = 5 * 1024 * 1024;
/// How many lines either side of the cursor a huge document is scanned.
const WINDOW_LINES: usize = 2000;

/// `TextualDocumentHighlightProvider`: every whole-word, case-sensitive match of `word`
/// (`findMatches` goes line by line, so a line break bounds a word too), at most
/// [`MAX_TEXTUAL_MATCHES`]. A document over [`WHOLE_DOCUMENT_BYTES`] is scanned around
/// `near` only. Reads the rope line by line: no copy of the document is made.
fn textual(
    rope: &Rope,
    word: &str,
    separators: &str,
    near: usize,
) -> Vec<(Range<usize>, WordHighlight)> {
    if word.is_empty() {
        return Vec::new();
    }
    let edge = |c: Option<char>| {
        c.is_none_or(|c| {
            nv_editor::words::classify(c, separators) != nv_editor::words::CharClass::Regular
        })
    };
    let lines = rope.len_lines();
    let rows = if rope.len_bytes() > WHOLE_DOCUMENT_BYTES {
        let at = rope.byte_to_line(near.min(rope.len_bytes()));
        at.saturating_sub(WINDOW_LINES)..(at + WINDOW_LINES).min(lines)
    } else {
        0..lines
    };
    let mut out = Vec::new();
    for row in rows {
        let start = rope.line_range(row).start;
        let line = rope.line_text(row);
        for (at, w) in line.match_indices(word) {
            let end = at + w.len();
            if edge(line[..at].chars().next_back()) && edge(line[end..].chars().next()) {
                out.push((start + at..start + end, WordHighlight::Text));
                if out.len() >= MAX_TEXTUAL_MATCHES {
                    return out;
                }
            }
        }
    }
    out
}

impl Workbench {
    /// The occurrences marked in document `id`'s editor.
    pub fn word_highlights(&self, id: DocId) -> Vec<Range<usize>> {
        self.word_highlight
            .shown
            .as_ref()
            .filter(|s| s.doc == id)
            .map(|s| s.ranges.clone())
            .unwrap_or_default()
    }

    /// The editor of document `id` changed: an edit clears the highlights, a cursor move
    /// looks again once the cursor rests (`_onPositionChanged`).
    pub(crate) fn word_highlight_changed(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let version = doc
            .view_by_id(from)
            .unwrap_or(doc.cursor_view())
            .read(cx)
            .editor()
            .version();
        let edited = self
            .word_highlight
            .seen
            .is_some_and(|(d, v)| d == id && v != version);
        self.word_highlight.seen = Some((id, version));
        if edited {
            self.word_highlight_stop(cx);
            return;
        }
        self.word_highlight_schedule(id, from, window, cx);
    }

    /// The editor of document `id` gained focus (`onDidFocusEditorText`).
    pub(crate) fn word_highlight_focused(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.word_highlight.running {
            self.word_highlight_schedule(id, from, window, cx);
        }
    }

    fn word_highlight_schedule(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_highlight.epoch += 1;
        self.word_highlight.running = true;
        self.word_highlight.moved_at = Some(cx.background_executor().now());
        let epoch = self.word_highlight.epoch;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(RUN_DELAY).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.word_highlight.epoch == epoch {
                    wb.word_highlight_run(id, from, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// `editor.action.wordHighlight.trigger`.
    pub fn trigger_word_highlight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, from)) = self
            .editor_command_target(window, cx)
            .map(|d| (d.id, d.cursor_view().entity_id()))
        {
            self.word_highlight.shown = None;
            self.word_highlight.moved_at = None;
            self.word_highlight_run(id, from, window, cx);
        }
    }

    /// `_run`: the word under a one-line selection, unless the cursor is still in one of
    /// the marked occurrences.
    fn word_highlight_run(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_highlight.running = false;
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        // The view that moved or gained focus; the highlights land there, whichever group is
        // active by the time the answer comes.
        let Some(view) = doc.view_by_id(from).cloned() else {
            return;
        };
        // No wordHighlighter for a model too large for tokenization (bundle 1.141.0 offset
        // 3 686 558: `!model.isTooLargeForTokenization()`).
        if view.read(cx).editor().is_large_file() {
            self.word_highlight_stop(cx);
            return;
        }
        let path = doc.path.clone();
        let (rope, head, word, version, language, separators) = {
            let v = view.read(cx);
            let editor = v.editor();
            let rope = editor.rope().clone();
            let sel = editor.selections().primary();
            let one_line = rope.byte_to_line(sel.start()) == rope.byte_to_line(sel.end());
            let word = word_at(editor, sel.start())
                .filter(|w| one_line && w.start <= sel.start() && sel.end() <= w.end);
            let focused = v.is_focused();
            if !focused || word.is_none() {
                self.word_highlight_stop(cx);
                return;
            }
            (
                rope,
                sel.head,
                word,
                editor.version(),
                editor.language().id,
                editor.options.word_separators.clone(),
            )
        };
        let Some(word) = word else { return };
        let settings = &self.settings.for_language(language).editor;
        let delay = Duration::from_millis(settings.occurrences_highlight_delay);
        if !settings.occurrences_highlight {
            self.word_highlight_stop(cx);
            return;
        }
        if let Some(s) = &self.word_highlight.shown
            && s.doc == id
            && s.ranges.iter().any(|r| r.start <= head && head <= r.end)
        {
            return;
        }
        self.word_highlight_stop(cx);
        let epoch = self.word_highlight.epoch;
        let request =
            match (&path, self.server_for(id)) {
                (Some(path), Some(server))
                    if server
                        .capabilities
                        .document_highlight_provider
                        .as_ref()
                        .is_some_and(|p| !matches!(p, nv_lsp::lsp::OneOf::Left(false))) =>
                {
                    Some(server.server.request::<DocumentHighlightRequest>(
                        DocumentHighlightParams {
                            text_document_position_params: TextDocumentPositionParams {
                                text_document: TextDocumentIdentifier {
                                    uri: nv_lsp::path_to_uri(path),
                                },
                                position: nv_lsp::to_position(&rope, head),
                            },
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                        },
                    ))
                }
                _ => None,
            };
        let text = rope.slice(word).into_owned();
        let moved_at = self.word_highlight.moved_at;
        self.word_highlight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = match request {
                Some(r) => match r.await {
                    Ok(h) => h,
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "document highlights failed");
                        }
                        None
                    }
                },
                None => None,
            };
            // The server had nothing: the whole document is scanned for the word (as
            // VS Code does), off the UI thread, where a big file would stall it.
            let scan = if reply.is_none() {
                let (rope, text, separators) = (rope.clone(), text.clone(), separators.clone());
                Some(
                    cx.background_executor()
                        .spawn(async move { textual(&rope, &text, &separators, head) }),
                )
            } else {
                None
            };
            let scanned = match scan {
                Some(task) => Some(task.await),
                None => None,
            };
            // `editor.occurrencesHighlightDelay`, from the cursor move: only what is left
            // of it after the wait and the reply.
            let left = moved_at.map_or(Duration::ZERO, |at| {
                delay.saturating_sub(cx.background_executor().now().saturating_duration_since(at))
            });
            if !left.is_zero() {
                cx.background_executor().timer(left).await;
            }
            update_workbench(&this, cx, move |wb, _, cx| {
                let Some(doc) = wb.doc(id) else { return };
                let Some(view) = doc.view_by_id(from).cloned() else {
                    return;
                };
                if wb.word_highlight.epoch != epoch || view.read(cx).editor().version() != version {
                    return;
                }
                let highlights = match reply {
                    // The first provider with an answer: the server's, even an empty one.
                    Some(h) => h
                        .iter()
                        .map(|h| (nv_lsp::to_byte_range(&rope, &h.range), kind_of(h)))
                        .filter(|(r, _)| r.start <= r.end && r.end <= rope.len_bytes())
                        .collect(),
                    None => scanned.unwrap_or_default(),
                };
                wb.word_highlight_show(id, view, highlights, cx);
            })
            .await;
        }));
    }

    fn word_highlight_show(
        &mut self,
        id: DocId,
        view: Entity<EditorView>,
        highlights: Vec<(Range<usize>, WordHighlight)>,
        cx: &mut Context<Self>,
    ) {
        let mut ranges: Vec<Range<usize>> = highlights.iter().map(|(r, _)| r.clone()).collect();
        ranges.sort_by_key(|r| (r.start, r.end));
        view.update(cx, |v, cx| v.set_word_highlights(highlights, cx));
        self.word_highlight.shown = (!ranges.is_empty()).then_some(Shown {
            doc: id,
            view,
            ranges,
        });
        cx.notify();
    }

    /// Document `id` is closed (forgotten): drop its shown highlights and pending run without
    /// touching the outgoing view, so its handle is not kept alive by this state.
    pub(crate) fn word_highlight_closed(&mut self, id: DocId) {
        if self
            .word_highlight
            .shown
            .as_ref()
            .is_some_and(|s| s.doc == id)
        {
            self.word_highlight.shown = None;
            self.word_highlight.task = None;
            self.word_highlight.epoch += 1;
            self.word_highlight.running = false;
        }
    }

    /// One of a document's views was pruned: drop highlights shown on that view.
    pub(crate) fn word_highlight_view_pruned(&mut self, view: gpui::EntityId) {
        if self
            .word_highlight
            .shown
            .as_ref()
            .is_some_and(|s| s.view.entity_id() == view)
        {
            self.word_highlight.shown = None;
            self.word_highlight.task = None;
            self.word_highlight.epoch += 1;
            self.word_highlight.running = false;
        }
    }

    /// `_stopAll`: clear the highlights and drop any run.
    pub(crate) fn word_highlight_stop(&mut self, cx: &mut Context<Self>) {
        self.word_highlight.epoch += 1;
        self.word_highlight.task = None;
        self.word_highlight.running = false;
        if let Some(s) = self.word_highlight.shown.take() {
            s.view
                .update(cx, |v, cx| v.set_word_highlights(Vec::new(), cx));
            cx.notify();
        }
    }

    /// `editor.action.wordHighlight.next` and `.prev`.
    pub fn word_highlight_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(s) = &self.word_highlight.shown else {
            return;
        };
        let view = s.view.clone();
        let ranges = s.ranges.clone();
        let head = view.read(cx).editor().selections().primary().head;
        let n = ranges.len() as isize;
        let current = ranges
            .iter()
            .position(|r| r.start <= head && head <= r.end)
            .map_or(-1, |i| i as isize);
        let next = (current + delta).rem_euclid(n);
        let target = ranges[next as usize].clone();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                    target.start,
                )));
                e.reveal_offset_center_if_outside(target.start);
            })
        });
    }

    /// `hasWordHighlights`, for `view` (VS Code: `this._hasWordHighlights=y5i.bindTo(i)`, the
    /// editor's scoped context).
    pub(crate) fn write_word_highlight_context(
        &self,
        view: &Entity<EditorView>,
        keys: &mut ContextKeys,
    ) {
        let has = self
            .word_highlight
            .shown
            .as_ref()
            .is_some_and(|s| s.view == *view);
        keys.set_bool("hasWordHighlights", has);
    }
}

pub(crate) fn register_word_highlight_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 3] = [
        (
            "editor.action.wordHighlight.next",
            "Go to Next Symbol Highlight",
            |wb, _, cx| wb.word_highlight_step(1, cx),
        ),
        (
            "editor.action.wordHighlight.prev",
            "Go to Previous Symbol Highlight",
            |wb, _, cx| wb.word_highlight_step(-1, cx),
        ),
        (
            "editor.action.wordHighlight.trigger",
            "Trigger Symbol Highlight",
            |wb, window, cx| wb.trigger_word_highlight(window, cx),
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
