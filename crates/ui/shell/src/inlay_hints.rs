//! Inlay hints (VS Code `InlayHintsController`). A document whose server has an inlay hint
//! provider (static or registered) and `editor.inlayHints.enabled` not `off` asks for the
//! hints of the lines on screen with a viewport more either side, split at collapsed regions,
//! then 30 lines more either side of each range (which reach up to 30 lines into a collapsed
//! region from each side, and cover one under 60 lines whole, as the bundle's do), once on
//! open, then after a pause when it is scrolled or edited (an edit also asks again after
//! `max(wait, 800ms)`), and when
//! the server says `workspace/inlayHint/refresh`. The wait is the adaptive debounce of the
//! bundle (`nv_lsp::debounce`). A reply replaces the hints inside the ranges it was asked
//! for and keeps the others; it is dropped if the text changed since the request. The
//! hints are the editor's injections (`DecorationOwner::INLAY_HINTS`): they move with
//! edits until replaced. A line shows at most `editor.inlayHints.maximumLength` characters
//! of hints, and a document at most 1500 decorations.
//!
//! With the cmd key a hint part with a location or a command is a link: cmd+click opens the
//! location or runs the command (after `inlayHint/resolve`); a double click on a hint with
//! text edits applies them as one undo step; resting on a hint shows its tooltips.
use crate::{
    documents::{DocId, update_workbench},
    hover::HoverRow,
    markdown_view::LinkTrust,
    workbench::Workbench,
};
use gpui::{Context, EntityId, Modifiers, Window};
use nv_editor_view::{
    DecorationOwner, EditorView, InjectSide, InjectStyle, InlayKind, InlineClick, InlineDecoration,
    OnClick,
};
use nv_lsp::{
    debounce::Adaptive,
    inlay_hint::{self, Hint, HintKind, Piece, PieceKind, Tooltip},
    lsp::{self, TextDocumentIdentifier},
};
use nv_settings::InlayHintsMode;
use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

const OWNER: DecorationOwner = DecorationOwner::INLAY_HINTS;

/// `Math.max(a.delay, 800)`: an edit also forces a request this long after it.
const EDIT_FORCE: Duration = Duration::from_millis(800);

/// `textDocument/inlayHint`, its reply left as JSON so that one malformed hint does not
/// lose the others.
enum InlayHintRaw {}

impl lsp::request::Request for InlayHintRaw {
    type Params = lsp::InlayHintParams;
    type Result = serde_json::Value;
    const METHOD: &'static str = "textDocument/inlayHint";
}

#[derive(Default)]
pub(crate) struct InlayHintsState {
    docs: HashMap<DocId, DocHints>,
    /// Ctrl+Alt (without Shift or Meta) is held.
    ctrl_alt: bool,
    /// The hint part under the pointer that is underlined: its document, view and decoration.
    active: Option<(DocId, EntityId, usize)>,
    /// The cmd key is held.
    cmd: bool,
}

/// What runs once a hint is resolved.
type OnResolved = Box<dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

struct DocHints {
    /// Numbers the waits: an older one does nothing.
    epoch: u64,
    task: Option<gpui::Task<()>>,
    /// Numbers the waits that an edit forces.
    forced: u64,
    forced_task: Option<gpui::Task<()>>,
    /// Numbers the requests: a reply of an older one is dropped.
    generation: u64,
    /// Numbers the hint lists: a click on a hint of an older list does nothing.
    list: u64,
    debounce: Adaptive,
    /// What the document shows (position order, offsets as of the last paint).
    hints: Vec<Hint>,
    /// Whether `inlayHint/resolve` was answered (or is not needed) for each hint.
    resolved: Vec<bool>,
    /// The hints being resolved, by list and place, each with what waits for the reply.
    resolving: HashMap<(u64, usize), Vec<OnResolved>>,
    /// The decorations set on the views, in the order of their ids.
    pieces: Vec<Piece>,
    /// Whether the decorations are on the views (the render mode).
    shown: bool,
    /// The settings the hints were asked and drawn under: a change starts over.
    settings: Option<nv_settings::InlayHintsSettings>,
    /// A request is scheduled (a wait is running): a refresh does not start another.
    due: bool,
    /// Requests sent whose replies have not come back.
    in_flight: usize,
    /// Where the cursor was at the last edit, for [`CursorInfo`]'s window.
    cursor: Option<CursorInfo>,
}

/// `_cursorInfo`: until `until` the hints on the cursor's line left of the cursor keep the
/// widths they had, so the text does not shift under the user's typing.
#[derive(Clone, Copy)]
struct CursorInfo {
    offset: usize,
    line: u32,
    until: Instant,
}

impl DocHints {
    fn new() -> DocHints {
        DocHints {
            epoch: 0,
            task: None,
            forced: 0,
            forced_task: None,
            generation: 0,
            list: 0,
            debounce: Adaptive::inlay_hints(),
            hints: Vec::new(),
            resolved: Vec::new(),
            resolving: HashMap::new(),
            pieces: Vec::new(),
            shown: true,
            settings: None,
            due: false,
            in_flight: 0,
            cursor: None,
        }
    }
}

/// Whether a reply that covers `covered` at `now` is inside the cursor's window: before its
/// deadline, and it covers the cursor.
fn in_window(c: &CursorInfo, now: Instant, covered: &[std::ops::Range<usize>]) -> bool {
    c.until > now
        && covered
            .iter()
            .any(|r| r.start <= c.offset && c.offset <= r.end)
}

/// The widths (UTF-16 units) of the hints on the cursor's line that start at or before the
/// cursor, in position order: what they show now (the labels and the thin-space fillers).
fn old_widths(state: &DocHints, c: CursorInfo) -> Vec<u32> {
    let mut by_hint: Vec<(usize, u32)> = Vec::new();
    for p in &state.pieces {
        let counts = match p.kind {
            PieceKind::Label { .. } => true,
            PieceKind::Spacer => p.text.starts_with(inlay_hint::HAIR),
        };
        let Some(h) = state.hints.get(p.hint) else {
            continue;
        };
        if !counts || h.line != c.line || h.offset > c.offset {
            continue;
        }
        let len = p.text.encode_utf16().count() as u32;
        match by_hint.iter_mut().find(|(hint, _)| *hint == p.hint) {
            Some((_, w)) => *w += len,
            None => by_hint.push((p.hint, len)),
        }
    }
    by_hint.sort_by_key(|(hint, _)| state.hints[*hint].offset);
    by_hint.into_iter().map(|(_, w)| w).collect()
}

/// Pair the new hints on the cursor's line (at or before the cursor) with `old`, the widths
/// the replaced ones had: one each; the old widths left over after the last new hint are
/// added to it; a new hint with no old one gets 0.
fn kept_widths(hints: &[Hint], c: CursorInfo, old: Vec<u32>) -> HashMap<usize, u32> {
    let new: Vec<usize> = hints
        .iter()
        .enumerate()
        .filter(|(_, h)| h.line == c.line && h.offset <= c.offset)
        .map(|(i, _)| i)
        .collect();
    pair_widths(&new, old)
}

/// [`kept_widths`] for the indices of the new hints.
fn pair_widths(new: &[usize], old: Vec<u32>) -> HashMap<usize, u32> {
    let mut keep = HashMap::new();
    let mut new = new.iter().copied();
    let mut old = old.into_iter();
    let mut last: Option<usize> = None;
    loop {
        match (new.next(), old.next()) {
            (None, None) => break,
            (Some(i), o) => {
                keep.insert(i, o.unwrap_or(0));
                last = Some(i);
            }
            (None, Some(o)) => {
                if let (Some(k), true) = (last, o != 0) {
                    *keep.entry(k).or_insert(0) += o + old.sum::<u32>();
                }
                break;
            }
        }
    }
    keep
}

fn mode_name(mode: InlayHintsMode) -> &'static str {
    match mode {
        InlayHintsMode::On => "on",
        InlayHintsMode::OnUnlessPressed => "onUnlessPressed",
        InlayHintsMode::OffUnlessPressed => "offUnlessPressed",
        InlayHintsMode::Off => "off",
    }
}

fn one_of_set<T>(p: &Option<lsp::OneOf<bool, T>>) -> bool {
    match p {
        Some(lsp::OneOf::Left(b)) => *b,
        Some(lsp::OneOf::Right(_)) => true,
        None => false,
    }
}

/// Whether the capabilities offer inlay hints.
pub(crate) fn provider_in(caps: &lsp::ServerCapabilities) -> bool {
    one_of_set(&caps.inlay_hint_provider)
}

fn resolves_in(caps: &lsp::ServerCapabilities) -> bool {
    match &caps.inlay_hint_provider {
        Some(lsp::OneOf::Right(lsp::InlayHintServerCapabilities::Options(o))) => {
            o.resolve_provider == Some(true)
        }
        Some(lsp::OneOf::Right(lsp::InlayHintServerCapabilities::RegistrationOptions(o))) => {
            o.inlay_hint_options.resolve_provider == Some(true)
        }
        _ => false,
    }
}

/// What a hint part can do on a cmd+click.
fn part_is_link(hint: &Hint, part: usize) -> bool {
    hint.parts
        .get(part)
        .is_some_and(|p| p.location.is_some() || p.command.is_some())
}

/// `command:ID?ARGS`, `ID` percent-encoded (RFC 3986 unreserved bytes kept), and the
/// arguments as `encodeURIComponent(JSON)`.
fn command_uri(c: &lsp::Command) -> String {
    let mut uri = String::from("command:");
    for b in c.command.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    if let Some(args) = c.arguments.as_ref().filter(|a| !a.is_empty()) {
        let json = serde_json::to_string(args).unwrap_or_default();
        uri.push('?');
        for b in json.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                uri.push(b as char);
            } else {
                uri.push_str(&format!("%{b:02X}"));
            }
        }
    }
    uri
}

/// The hover rows (text, markdown) of a server's hover contents.
fn hover_rows(contents: lsp::HoverContents) -> Vec<Tooltip> {
    let marked = |m: lsp::MarkedString| match m {
        lsp::MarkedString::String(s) => Tooltip {
            text: s,
            markdown: true,
        },
        lsp::MarkedString::LanguageString(l) => Tooltip {
            text: format!("```{}\n{}\n```", l.language, l.value),
            markdown: true,
        },
    };
    match contents {
        lsp::HoverContents::Scalar(m) => vec![marked(m)],
        lsp::HoverContents::Array(a) => a.into_iter().map(marked).collect(),
        lsp::HoverContents::Markup(m) => vec![Tooltip {
            text: m.value,
            markdown: m.kind == lsp::MarkupKind::Markdown,
        }],
    }
}

/// The tooltip rows of a part, in the bundle's order (`InlayHintsHover.computeAsync`): the
/// hint's tooltip, the part's, what a cmd+click does, then the double click.
///
/// What a server sent (the tooltips and the target's hover) is untrusted markdown: its
/// `command:` links are text (WB 2898761). Only our `Execute Command` link is live, trusted
/// for that one command id alone (`LinkTrust::Commands`); the command's title is a separate
/// plain-text row so server text never enters a trusted Markdown string.
fn tooltip_rows(hint: &Hint, part: usize, target: Vec<Tooltip>) -> Vec<HoverRow> {
    let untrusted = |t: Tooltip| HoverRow {
        text: t.text,
        markdown: t.markdown,
        trust: LinkTrust::None,
    };
    let plain = |s: &str| HoverRow {
        text: s.to_string(),
        markdown: false,
        trust: LinkTrust::None,
    };
    let mut rows: Vec<HoverRow> = Vec::new();
    rows.extend(hint.tooltip.clone().map(untrusted));
    let p = hint.parts.get(part);
    rows.extend(p.and_then(|p| p.tooltip.clone()).map(untrusted));
    // The hover of what a location part points at comes before the gesture rows.
    rows.extend(target.into_iter().map(untrusted));
    // `editor.multiCursorModifier` is `alt` by default, so the link modifier on macOS is cmd.
    let modifier = "cmd + click";
    if let Some(p) = p {
        match (&p.location, &p.command) {
            (Some(_), Some(_)) => rows.push(plain(&format!(
                "Go to Definition ({modifier}), right click for more"
            ))),
            (Some(_), None) => rows.push(plain(&format!("Go to Definition ({modifier})"))),
            // Our fixed label links to the hint's own command; its title is plain text.
            (None, Some(c)) => {
                rows.push(HoverRow {
                    text: format!("[Execute Command]({}) ({modifier})", command_uri(c)),
                    markdown: true,
                    trust: LinkTrust::commands(&[c.command.as_str()]),
                });
                if !c.title.is_empty() {
                    rows.push(plain(&c.title));
                }
            }
            (None, None) => {}
        }
    }
    if hint.is_editable() {
        rows.push(plain("Double-click to insert"));
    }
    rows
}

impl Workbench {
    /// The settings that apply to document `id`.
    fn inlay_settings(
        &self,
        id: DocId,
        cx: &Context<Self>,
    ) -> Option<nv_settings::InlayHintsSettings> {
        let doc = self.doc(id)?;
        let language = doc.primary_view().read(cx).editor().language().id;
        Some(
            self.settings
                .for_language(language)
                .editor
                .inlay_hints
                .clone(),
        )
    }

    /// Whether document `id`'s server answers `textDocument/inlayHint` (statically or by
    /// registration).
    pub(crate) fn inlay_hints_supported(&self, id: DocId) -> bool {
        self.server_for(id)
            .is_some_and(|s| provider_in(s.capabilities))
            || self.server_registered(id, "textDocument/inlayHint")
    }

    /// Whether the server resolves hints (the capability, or its registration's options).
    fn inlay_hints_resolve_supported(&self, id: DocId) -> bool {
        let (Some(server), Some((uri, language))) = (self.server_for(id), self.lsp_identity(id))
        else {
            return false;
        };
        resolves_in(server.capabilities)
            || server.server.with_registrations(|r| {
                r.options("textDocument/inlayHint", &uri, &language)
                    .is_some_and(|o| o["resolveProvider"] == true)
            })
    }

    /// `_update`: start over for document `id` (it opened, its server or the setting
    /// changed): nothing shows until the first reply.
    pub(crate) fn inlay_hints_restart(&mut self, id: DocId, cx: &mut Context<Self>) {
        let enabled = self
            .inlay_settings(id, cx)
            .is_some_and(|s| s.enabled != InlayHintsMode::Off);
        if !enabled || !self.inlay_hints_supported(id) || self.doc(id).is_none_or(|d| d.loading) {
            self.inlay_hints_clear(id, cx);
            return;
        }
        let settings = self.inlay_settings(id, cx);
        let state = self
            .inlay_hints
            .docs
            .entry(id)
            .or_insert_with(DocHints::new);
        state.settings = settings;
        state.hints.clear();
        state.resolved.clear();
        state.list += 1;
        let (ctrl_alt, mode) = (
            self.inlay_hints.ctrl_alt,
            self.inlay_settings(id, cx)
                .map_or("on", |s| mode_name(s.enabled)),
        );
        if let Some(state) = self.inlay_hints.docs.get_mut(&id) {
            state.shown = inlay_hint::render_mode(mode, ctrl_alt);
        }
        self.inlay_hints_set(id, cx);
        self.inlay_hints_schedule(id, Duration::ZERO, cx);
    }

    /// The settings were applied: a document whose hint settings changed starts over
    /// (`onDidChangeConfiguration` for `inlayHints`), one that was off or had no state is
    /// looked at again.
    pub(crate) fn inlay_hints_settings_changed(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            let now = self.inlay_settings(id, cx);
            let before = self.inlay_hints.docs.get(&id).map(|s| s.settings.clone());
            match before {
                // Never started, or turned off before: only when it would run now.
                None if now
                    .as_ref()
                    .is_some_and(|s| s.enabled != InlayHintsMode::Off) =>
                {
                    self.inlay_hints_restart(id, cx)
                }
                Some(before) if before != now => self.inlay_hints_restart(id, cx),
                _ => {}
            }
        }
    }

    /// Every document starts over: the servers changed, or a setting did.
    pub(crate) fn inlay_hints_restart_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            self.inlay_hints_restart(id, cx);
        }
    }

    /// `workspace/inlayHint/refresh`: every document asks again after its wait, unless a
    /// request is already due.
    pub(crate) fn inlay_hints_refresh(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.inlay_hints.docs.keys().copied().collect();
        for id in ids {
            // `a.isScheduled() || a.schedule()`: a refresh while a request is already due
            // does not push it back.
            if self.inlay_hints.docs[&id].due {
                continue;
            }
            let delay = self.inlay_hints.docs[&id].debounce.delay();
            self.inlay_hints_schedule(id, delay, cx);
        }
    }

    /// Ask for document `id`'s hints after `delay`; a later call replaces this one.
    fn inlay_hints_schedule(&mut self, id: DocId, delay: Duration, cx: &mut Context<Self>) {
        let epoch = {
            let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
                return;
            };
            state.epoch += 1;
            state.due = !delay.is_zero();
            state.task = None;
            state.epoch
        };
        if delay.is_zero() {
            self.inlay_hints_request(id, cx);
            return;
        }
        let window = self.window;
        let task = cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .inlay_hints
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.epoch == epoch)
                {
                    if let Some(s) = wb.inlay_hints.docs.get_mut(&id) {
                        s.due = false;
                    }
                    wb.inlay_hints_request(id, cx);
                }
            })
            .await;
        });
        if let Some(state) = self.inlay_hints.docs.get_mut(&id) {
            state.task = Some(task);
        }
    }

    /// Whether no document has a request out or a wait running, for tests that settle before
    /// they count.
    #[doc(hidden)]
    pub fn inlay_hints_idle(&self) -> bool {
        self.inlay_hints
            .docs
            .values()
            .all(|s| s.in_flight == 0 && !s.due)
    }

    /// The wait before the next request of the first document (the adaptive debounce), for
    /// tests that run a storm of refreshes longer than it.
    #[doc(hidden)]
    pub fn inlay_hints_wait(&self) -> Duration {
        self.inlay_hints
            .docs
            .values()
            .next()
            .map_or(Duration::ZERO, |s| s.debounce.delay())
    }

    /// The editor scrolled or was resized: ask again after the wait.
    pub(crate) fn inlay_hints_scrolled(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(state) = self.inlay_hints.docs.get(&id) else {
            return;
        };
        let delay = state.debounce.delay();
        self.inlay_hints_schedule(id, delay, cx);
    }

    /// The text of document `id` changed (`onDidChangeModelContent`): the next request is
    /// after the wait, and another is forced `max(wait, 800ms)` after the last edit.
    pub(crate) fn inlay_hints_changed(
        &mut self,
        id: DocId,
        changes: &[nv_text::ChangeSet],
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        // Hidden hints have no injections to carry their offsets: map them here, so showing
        // them again paints them in the right place until the reply.
        if !state.shown && !state.hints.is_empty() {
            let rope = self
                .doc(id)
                .map(|d| d.primary_view().read(cx).editor().rope());
            if let (Some(rope), Some(state)) = (rope, self.inlay_hints.docs.get_mut(&id)) {
                for h in &mut state.hints {
                    for cs in changes {
                        h.offset = cs.map(h.offset, nv_text::Assoc::Before);
                    }
                    h.offset = h.offset.min(rope.len_bytes());
                    h.line = rope.byte_to_line(h.offset) as u32;
                }
                state.hints.sort_by_key(|h| h.offset);
            }
        }
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        // The request in flight is for text that is gone.
        state.generation += 1;
        state.forced += 1;
        state.forced_task = None;
        let (forced, wait) = (state.forced, state.debounce.delay());
        let until = cx.background_executor().now() + wait.max(EDIT_FORCE);
        let cursor = self.doc(id).map(|d| {
            let v = d.cursor_view().read(cx);
            let e = v.editor();
            let offset = e.selections().primary().head;
            (offset, e.rope().byte_to_line(offset) as u32)
        });
        if let (Some((offset, line)), Some(state)) = (cursor, self.inlay_hints.docs.get_mut(&id)) {
            state.cursor = Some(CursorInfo {
                offset,
                line,
                until,
            });
        }
        self.inlay_hints_schedule(id, wait, cx);
        let window = self.window;
        let task = cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(wait.max(EDIT_FORCE)).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .inlay_hints
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.forced == forced)
                {
                    wb.inlay_hints_schedule(id, Duration::ZERO, cx);
                }
            })
            .await;
        });
        if let Some(state) = self.inlay_hints.docs.get_mut(&id) {
            state.forced_task = Some(task);
        }
    }

    /// The line ranges (first, last) the views of `id` show; those not laid out yet show the
    /// first screen.
    fn inlay_hints_visible(&self, id: DocId, cx: &Context<Self>) -> Vec<std::ops::Range<u32>> {
        let Some(doc) = self.doc(id) else {
            return Vec::new();
        };
        // `_getHintsRanges` (WB 2898752): each view's lines plus a viewport above and below,
        // split at collapsed regions (the request adds its 30 lines to each range later).
        doc.views()
            .flat_map(|(_, v)| {
                let v = v.read(cx);
                let mut ranges = v.visible_ranges_plus_viewport();
                if ranges.is_empty() {
                    ranges.push(0..v.editor().viewport_rows().max(40));
                }
                ranges
            })
            .map(|r| r.start..r.end.saturating_sub(1).max(r.start))
            .collect()
    }

    /// Ask the server for the hints of what is on screen.
    fn inlay_hints_request(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.inlay_hints.docs.contains_key(&id) || !self.inlay_hints_supported(id) {
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let view = doc.primary_view().clone();
        let (rope, version) = {
            let e = view.read(cx).editor();
            (e.rope().clone(), e.version())
        };
        let visible = self.inlay_hints_visible(id, cx);
        let line_len = |line: u32| {
            let end = rope.line_range(line as usize).end;
            nv_lsp::to_position(&rope, end).character
        };
        let ranges = inlay_hint::request_ranges(&visible, rope.len_lines() as u32, line_len);
        if ranges.is_empty() {
            return;
        }
        let Some(server) = self.server_for(id) else {
            return;
        };
        let requests: Vec<_> = ranges
            .iter()
            .map(|range| {
                server.server.request::<InlayHintRaw>(lsp::InlayHintParams {
                    text_document: TextDocumentIdentifier {
                        uri: nv_lsp::path_to_uri(&path),
                    },
                    range: *range,
                    work_done_progress_params: Default::default(),
                })
            })
            .collect();
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        state.generation += 1;
        state.in_flight += 1;
        let generation = state.generation;
        let started = Instant::now();
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let replies = futures::future::join_all(requests).await;
            let took = started.elapsed();
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.inlay_hints_reply(id, generation, version, ranges, replies, took, cx)
            })
            .await;
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn inlay_hints_reply(
        &mut self,
        id: DocId,
        generation: u64,
        version: u64,
        ranges: Vec<lsp::Range>,
        replies: Vec<Result<serde_json::Value, nv_lsp::RequestError>>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        state.in_flight = state.in_flight.saturating_sub(1);
        // The wait follows how long the server takes, even for a reply that is dropped.
        state.debounce.record(took);
        if state.generation != generation {
            return;
        }
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        // A reply for older text is dropped before any work: the edit asked again.
        if view.read(cx).editor().version() != version {
            return;
        }
        let rope = view.read(cx).editor().rope().clone();
        self.inlay_hints_sync_offsets(id, cx);
        let mut fresh: Vec<Hint> = Vec::new();
        for (range, reply) in ranges.iter().zip(replies) {
            match reply {
                Ok(value) => fresh.extend(inlay_hint::hints_from_response(
                    inlay_hint::parse_reply(value),
                    &rope,
                    Some(range),
                )),
                Err(err) => {
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "inlay hints failed");
                    }
                    return;
                }
            }
        }
        let covered: Vec<std::ops::Range<usize>> = ranges
            .iter()
            .map(|r| nv_lsp::to_byte_range(&rope, r))
            .collect();
        let now = cx.background_executor().now();
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        // `_cursorInfo`: a reply within the window of an edit that covers the cursor keeps
        // the widths of the hints left of the cursor on its line (the window is used once).
        let cursor = state.cursor.filter(|c| in_window(c, now, &covered));
        if cursor.is_some() {
            state.cursor = None;
        }
        let old_widths = cursor.map(|c| old_widths(state, c));
        let mut hints: Vec<Hint> = std::mem::take(&mut state.hints)
            .into_iter()
            .filter(|h| {
                !covered
                    .iter()
                    .any(|r| r.start <= h.offset && h.offset <= r.end)
            })
            .collect();
        hints.extend(fresh);
        hints.sort_by_key(|h| h.offset);
        // No more than can be shown (each hint has a decoration at least).
        hints.truncate(inlay_hint::MAX_DECORATORS + 1);
        let keep = match (cursor, old_widths) {
            (Some(c), Some(old)) => kept_widths(&hints, c, old),
            _ => HashMap::new(),
        };
        state.resolved = vec![false; hints.len()];
        state.hints = hints;
        state.list += 1;
        self.inlay_hints_set_keeping(id, &keep, cx);
    }

    /// Bring each hint's offset up to date with the edits since it was set: the editor
    /// moved its injections.
    fn inlay_hints_sync_offsets(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        if !state.shown || state.pieces.is_empty() {
            return;
        }
        let v = view.read(cx);
        let rope = v.editor().rope();
        let mut first_piece: HashMap<usize, usize> = HashMap::new();
        for (ix, p) in state.pieces.iter().enumerate() {
            first_piece.entry(p.hint).or_insert(ix);
        }
        let offsets: HashMap<u32, usize> = v
            .editor()
            .injections()
            .filter(|(o, _)| *o == OWNER)
            .map(|(_, i)| ((i.id & 0xffff_ffff) as u32, i.offset))
            .collect();
        for (hint, piece) in first_piece {
            if let (Some(h), Some(&offset)) =
                (state.hints.get_mut(hint), offsets.get(&(piece as u32)))
            {
                h.offset = offset;
                h.line = rope.byte_to_line(offset) as u32;
            }
        }
        state.hints.sort_by_key(|h| h.offset);
    }

    /// Paint document `id`'s hints on every view of it, according to the settings and the
    /// render mode; sets the pieces and their click actions once.
    fn inlay_hints_set(&mut self, id: DocId, cx: &mut Context<Self>) {
        self.inlay_hints_set_keeping(id, &HashMap::new(), cx)
    }

    /// [`Self::inlay_hints_set`] where the hints in `keep` (by index) keep the given widths.
    fn inlay_hints_set_keeping(
        &mut self,
        id: DocId,
        keep: &HashMap<usize, u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.inlay_settings(id, cx) else {
            return;
        };
        let can_resolve = self.inlay_hints_resolve_supported(id);
        let weak = cx.entity().downgrade();
        let Some(doc) = self.doc(id) else { return };
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        let (decorations, pieces) = if state.shown {
            let pieces = inlay_hint::layout_keeping(&state.hints, settings.maximum_length, keep);
            let list = state.list;
            let decorations: Vec<InlineDecoration> = pieces
                .iter()
                .map(|p| {
                    decoration(
                        p,
                        &state.hints,
                        settings.padding,
                        can_resolve,
                        id,
                        list,
                        &weak,
                    )
                })
                .collect();
            (decorations, pieces)
        } else {
            (Vec::new(), Vec::new())
        };
        state.pieces = pieces;
        for view in views {
            view.update(cx, |v, cx| {
                v.set_inline_decorations(OWNER, decorations.clone(), cx)
            });
        }
    }

    /// Document `id` has no hints and asks for none (turned off, no provider, closed).
    pub(crate) fn inlay_hints_clear(&mut self, id: DocId, cx: &mut Context<Self>) {
        let had = self.inlay_hints.docs.remove(&id).is_some();
        if self.inlay_hints.active.is_some_and(|(d, _, _)| d == id) {
            self.inlay_hints.active = None;
        }
        if !had {
            return;
        }
        if let Some(doc) = self.doc(id) {
            doc.for_each_view(cx, |v, cx| {
                v.set_inline_decorations(OWNER, Vec::new(), cx);
                v.set_inline_active(OWNER, None, false, cx);
            });
        }
    }

    /// A document closed.
    pub(crate) fn inlay_hints_closed(&mut self, id: DocId) {
        self.inlay_hints.docs.remove(&id);
        if self.inlay_hints.active.is_some_and(|(d, _, _)| d == id) {
            self.inlay_hints.active = None;
        }
    }

    /// The window's modifier keys changed: Ctrl+Alt shows or hides the hints of the
    /// `onUnlessPressed` and `offUnlessPressed` modes, and cmd makes the part under the pointer
    /// a link.
    pub(crate) fn inlay_hints_modifiers(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        let held = inlay_hint::ctrl_alt_held(
            modifiers.control,
            modifiers.alt,
            modifiers.shift,
            modifiers.platform,
        );
        if held != self.inlay_hints.ctrl_alt {
            self.inlay_hints.ctrl_alt = held;
            let ids: Vec<DocId> = self.inlay_hints.docs.keys().copied().collect();
            for id in ids {
                let Some(mode) = self.inlay_settings(id, cx).map(|s| mode_name(s.enabled)) else {
                    continue;
                };
                let visible = inlay_hint::render_mode(mode, held);
                let Some(state) = self.inlay_hints.docs.get(&id) else {
                    continue;
                };
                // Only a change of the mode redraws (`m!==this._activeRenderMode`).
                if state.shown == visible {
                    continue;
                }
                self.inlay_hints_sync_offsets(id, cx);
                if let Some(state) = self.inlay_hints.docs.get_mut(&id) {
                    state.shown = visible;
                    state.list += 1;
                }
                self.inlay_hints_set(id, cx);
                self.inlay_hints_schedule(id, Duration::ZERO, cx);
            }
        }
        let cmd = modifiers.platform && !modifiers.shift && !modifiers.alt;
        if cmd != self.inlay_hints.cmd {
            self.inlay_hints.cmd = cmd;
            if let Some((id, view, index)) = self.inlay_hints.active
                && let Some(view) = self.doc(id).and_then(|d| d.view_by_id(view)).cloned()
            {
                view.update(cx, |v, cx| v.set_inline_active(OWNER, Some(index), cmd, cx));
            }
        }
    }

    /// The pointer moved onto the item `item` of a view of document `id` (or off the hints):
    /// a part with a command or a location is underlined, and its tooltips show after the
    /// hover delay.
    pub(crate) fn inlay_hint_hover(
        &mut self,
        id: DocId,
        from: EntityId,
        item: Option<(DecorationOwner, usize)>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = item.filter(|(owner, _)| *owner == OWNER).map(|(_, ix)| ix);
        let cmd = window.modifiers().platform;
        self.inlay_hints.cmd = cmd;
        let Some(index) = item else {
            if let Some((d, v, _)) = self.inlay_hints.active.take()
                && let Some(view) = self.doc(d).and_then(|d| d.view_by_id(v)).cloned()
            {
                view.update(cx, |v, cx| v.set_inline_active(OWNER, None, false, cx));
            }
            self.hover_mouse(id, from, None, window, cx);
            return;
        };
        let Some((hint_ix, part_ix)) = self.inlay_hints.docs.get(&id).and_then(|s| {
            let p = s.pieces.get(index)?;
            Some((p.hint, p.part))
        }) else {
            return;
        };
        let Some(view) = self.doc(id).and_then(|d| d.view_by_id(from)).cloned() else {
            return;
        };
        // The part is underlined once it is resolved (the location may come with it).
        self.inlay_hints_resolve(id, hint_ix, window, cx, move |wb, _, cx| {
            let Some(hint) = wb
                .inlay_hints
                .docs
                .get(&id)
                .and_then(|s| s.hints.get(hint_ix))
            else {
                return;
            };
            let link = part_is_link(hint, part_ix);
            let cmd = wb.inlay_hints.cmd;
            wb.inlay_hints.active = link.then(|| (id, view.entity_id(), index));
            view.update(cx, |v, cx| {
                v.set_inline_active(OWNER, link.then_some(index), cmd, cx)
            });
        });
        self.inlay_hint_tooltip(id, from, hint_ix, part_ix, offset, window, cx);
    }

    /// Show the tooltips of a hint part once the pointer has rested (`editor.hover.delay`).
    #[allow(clippy::too_many_arguments)]
    fn inlay_hint_tooltip(
        &mut self,
        id: DocId,
        from: EntityId,
        hint_ix: usize,
        part_ix: usize,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.doc(id).and_then(|d| d.view_by_id(from)).cloned() else {
            return;
        };
        let language = view.read(cx).editor().language().id;
        let delay = Duration::from_millis(self.settings.for_language(language).editor.hover.delay);
        let epoch = self.hover_new_wait();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if !wb.hover_wait_is_current(epoch) {
                    return;
                }
                wb.inlay_hints_resolve(id, hint_ix, window, cx, move |wb, _, cx| {
                    if !wb.hover_wait_is_current(epoch) {
                        return;
                    }
                    let Some(hint) = wb
                        .inlay_hints
                        .docs
                        .get(&id)
                        .and_then(|s| s.hints.get(hint_ix))
                    else {
                        return;
                    };
                    let Some(location) = hint
                        .parts
                        .get(part_ix)
                        .and_then(|p| p.location.clone())
                        .filter(|_| wb.server_for(id).is_some())
                    else {
                        let rows = tooltip_rows(hint, part_ix, Vec::new());
                        wb.inlay_hint_show(id, view, offset, rows, cx);
                        return;
                    };
                    // What the part points at has a hover of its own, streamed in after the
                    // part's tooltip (`_resolveInlayHintLabelPartHover`).
                    let request = wb.server_for(id).map(|s| {
                        s.server
                            .request::<lsp::request::HoverRequest>(lsp::HoverParams {
                                text_document_position_params: lsp::TextDocumentPositionParams {
                                    text_document: TextDocumentIdentifier {
                                        uri: location.uri.clone(),
                                    },
                                    position: location.range.start,
                                },
                                work_done_progress_params: Default::default(),
                            })
                    });
                    let Some(request) = request else { return };
                    let window = wb.window;
                    cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
                        let target = match request.await {
                            Ok(Some(hover)) => hover_rows(hover.contents),
                            _ => Vec::new(),
                        };
                        crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                            if !wb.hover_wait_is_current(epoch) {
                                return;
                            }
                            let Some(hint) = wb
                                .inlay_hints
                                .docs
                                .get(&id)
                                .and_then(|s| s.hints.get(hint_ix))
                            else {
                                return;
                            };
                            let rows = tooltip_rows(hint, part_ix, target);
                            wb.inlay_hint_show(id, view, offset, rows, cx);
                        })
                        .await;
                    })
                    .detach();
                });
            })
            .await;
        })
        .detach();
    }

    /// Show `rows` in the hover widget at `offset`, after the problems whose range holds it:
    /// a hint's hover anchor supports the marker hover (`supportsMarkerHover`, WB 2904051),
    /// so the marker participant (`hoverOrdinal` 1) computes for it (WB 3538668).
    fn inlay_hint_show(
        &mut self,
        id: DocId,
        view: gpui::Entity<EditorView>,
        offset: usize,
        rows: Vec<HoverRow>,
        cx: &mut Context<Self>,
    ) {
        let position = {
            let rope = view.read(cx).editor().rope();
            nv_lsp::to_position(&rope, offset.min(rope.len_bytes()))
        };
        let path = self.doc(id).and_then(|d| d.path.clone());
        let markers = self.hover_markers(path.as_deref(), position);
        self.hover_show_text(id, view, offset, markers, rows, cx);
    }

    /// Ask `inlayHint/resolve` for hint `hint_ix` of document `id` once, then `then`: at once
    /// when it is resolved or the server cannot, else with the reply, which may have been asked
    /// for already.
    fn inlay_hints_resolve(
        &mut self,
        id: DocId,
        hint_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        self.inlay_hints_resolve_boxed(id, hint_ix, window, cx, Box::new(then));
    }

    fn inlay_hints_resolve_boxed(
        &mut self,
        id: DocId,
        hint_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: OnResolved,
    ) {
        let can = self.inlay_hints_resolve_supported(id);
        let Some(state) = self.inlay_hints.docs.get_mut(&id) else {
            return;
        };
        let list = state.list;
        let (Some(hint), Some(done)) = (state.hints.get(hint_ix), state.resolved.get_mut(hint_ix))
        else {
            return;
        };
        if *done || !can {
            *done = true;
            then(self, window, cx);
            return;
        }
        if let Some(waiting) = state.resolving.get_mut(&(list, hint_ix)) {
            waiting.push(then);
            return;
        }
        let raw = hint.raw.clone();
        let Some(request) = self.server_for(id).map(|s| {
            s.server
                .request::<lsp::request::InlayHintResolveRequest>(raw)
        }) else {
            return;
        };
        if let Some(state) = self.inlay_hints.docs.get_mut(&id) {
            state.resolving.insert((list, hint_ix), vec![then]);
        }
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                let rope = wb
                    .doc(id)
                    .map(|d| d.primary_view().read(cx).editor().rope().clone());
                let Some(state) = wb.inlay_hints.docs.get_mut(&id) else {
                    return;
                };
                let waiting = state.resolving.remove(&(list, hint_ix)).unwrap_or_default();
                let Some(rope) = rope else {
                    return;
                };
                // The hint is found again by its place only while it is the same list. In a
                // list that replaced it meanwhile the hint there is resolved instead.
                if state.list != list {
                    for then in waiting {
                        wb.inlay_hints_resolve_boxed(id, hint_ix, window, cx, then);
                    }
                    return;
                }
                if let Some(done) = state.resolved.get_mut(hint_ix) {
                    *done = true;
                }
                match reply {
                    Ok(resolved) => {
                        if let Some(h) = state.hints.get_mut(hint_ix) {
                            inlay_hint::apply_resolved(h, resolved, &rope);
                        }
                    }
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "inlay hint resolve failed");
                        }
                    }
                }
                for then in waiting {
                    then(wb, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// A press on a part of hint `hint_ix`: cmd+click follows a link, a double click applies
    /// the hint's edits. Returns whether it took the press.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn inlay_hint_click(
        &mut self,
        id: DocId,
        list: u64,
        hint_ix: usize,
        part_ix: usize,
        click: InlineClick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let can_resolve = self.inlay_hints_resolve_supported(id);
        let Some(state) = self.inlay_hints.docs.get(&id).filter(|s| s.list == list) else {
            return false;
        };
        let Some(hint) = state.hints.get(hint_ix) else {
            return false;
        };
        let cmd = click.modifiers.platform && !click.modifiers.shift && !click.modifiers.alt;
        let unresolved = can_resolve && !state.resolved.get(hint_ix).copied().unwrap_or(true);
        if cmd && (part_is_link(hint, part_ix) || unresolved) {
            self.inlay_hints_resolve(id, hint_ix, window, cx, move |wb, window, cx| {
                wb.inlay_hint_follow(id, list, hint_ix, part_ix, window, cx)
            });
            return true;
        }
        if click.click_count == 2 && !cmd && (hint.is_editable() || unresolved) {
            self.inlay_hints_resolve(id, hint_ix, window, cx, move |wb, window, cx| {
                wb.inlay_hint_insert(id, list, hint_ix, window, cx)
            });
            return true;
        }
        false
    }

    /// Open the location of a part, or run its command.
    fn inlay_hint_follow(
        &mut self,
        id: DocId,
        list: u64,
        hint_ix: usize,
        part_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(part) = self
            .inlay_hints
            .docs
            .get(&id)
            .filter(|s| s.list == list)
            .and_then(|s| s.hints.get(hint_ix))
            .and_then(|h| h.parts.get(part_ix))
            .cloned()
        else {
            return;
        };
        if let Some(location) = part.location {
            if let Some(path) = nv_lsp::uri_to_path(&location.uri) {
                self.open_reference(&path, location.range, window, cx);
            }
        } else if let Some(command) = part.command {
            self.lsp_run_command(id, &command, window, cx);
        }
    }

    /// Double click: apply the hint's text edits as one undo step (`inlayHint.default`), then
    /// ask for the hints again.
    fn inlay_hint_insert(
        &mut self,
        id: DocId,
        list: u64,
        hint_ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edits) = self
            .inlay_hints
            .docs
            .get(&id)
            .filter(|s| s.list == list)
            .and_then(|s| s.hints.get(hint_ix))
            .map(|h| h.text_edits.clone())
            .filter(|e| !e.is_empty())
        else {
            return;
        };
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        let edits: Vec<nv_text::TextEdit> = edits
            .into_iter()
            .map(|(range, new_text)| nv_text::TextEdit { range, new_text })
            .collect();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                e.push_undo_stop();
                if let Err(err) = e.apply_edits_joined(&edits) {
                    tracing::warn!(%err, "inlay hint edits not applied");
                }
                e.push_undo_stop();
            })
        });
        self.inlay_hints_schedule(id, Duration::ZERO, cx);
    }

    /// A command of an inlay hint, a CodeLens, a code action or a document link: ours, or the
    /// server's through `workspace/executeCommand`; any other is an error (VS Code's command
    /// service throws "command not found", which the feature shows as a notification), and so
    /// is the server's failure.
    pub(crate) fn lsp_run_command(
        &mut self,
        id: DocId,
        command: &lsp::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ours = cx
            .global::<crate::globals::Commands>()
            .0
            .get(&command.command)
            .is_some();
        let theirs = self.server_executes(id, &command.command);
        let extension = self
            .exthost
            .on()
            .is_some_and(|on| on.commands.contains(&command.command));
        if extension {
            let given = command.arguments.clone().unwrap_or_default();
            return self.exthost_command(&command.command, given, None, cx);
        }
        if ours || command.command == "editor.action.triggerSuggest" {
            self.suggest_run_command(id, command, window, cx);
        } else if theirs {
            let Some(server) = self.server_for(id) else {
                return;
            };
            let request =
                server
                    .server
                    .request::<lsp::request::ExecuteCommand>(lsp::ExecuteCommandParams {
                        command: command.command.clone(),
                        arguments: command.arguments.clone().unwrap_or_default(),
                        work_done_progress_params: Default::default(),
                    });
            // A failure is shown (`notificationService.error`), not only logged.
            let window = self.window;
            cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
                if let Err(err) = request.await
                    && !err.is_cancelled()
                {
                    crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                        wb.notify_error(err.to_string(), cx)
                    })
                    .await;
                }
            })
            .detach();
        } else {
            self.show_error(format!("command '{}' not found", command.command));
        }
    }
}

/// One decoration of the hints: its text, style, tooltip marker and click action.
fn decoration(
    piece: &Piece,
    hints: &[Hint],
    padding: bool,
    can_resolve: bool,
    id: DocId,
    list: u64,
    weak: &gpui::WeakEntity<Workbench>,
) -> InlineDecoration {
    let hint = &hints[piece.hint];
    let side = if hint.after {
        InjectSide::After
    } else {
        InjectSide::Before
    };
    let PieceKind::Label { first, last } = piece.kind else {
        return InlineDecoration {
            offset: hint.offset,
            side,
            text: piece.text.clone().into(),
            style: InjectStyle::Plain,
            tooltip: None,
            on_click: None,
        };
    };
    let kind = match hint.kind {
        Some(HintKind::Type) => InlayKind::Type,
        Some(HintKind::Parameter) => InlayKind::Parameter,
        None => InlayKind::Other,
    };
    let part = &hint.parts[piece.part];
    let hoverable = can_resolve
        || hint.tooltip.is_some()
        || part.tooltip.is_some()
        || part.location.is_some()
        || part.command.is_some()
        || hint.is_editable();
    let clickable =
        can_resolve || part.location.is_some() || part.command.is_some() || hint.is_editable();
    let on_click: Option<OnClick> = clickable.then(|| {
        let weak = weak.clone();
        let (hint_ix, part_ix) = (piece.hint, piece.part);
        Rc::new(
            move |click: InlineClick, window: &mut Window, cx: &mut gpui::App| {
                weak.update(cx, |wb, cx| {
                    wb.inlay_hint_click(id, list, hint_ix, part_ix, click, window, cx)
                })
                .unwrap_or(false)
            },
        ) as OnClick
    });
    InlineDecoration {
        offset: hint.offset,
        side,
        // `Ytr`: spaces and tabs are non-breaking.
        text: piece.text.replace([' ', '\t'], "\u{a0}").into(),
        style: InjectStyle::Inlay {
            kind,
            padding,
            first,
            last,
        },
        tooltip: hoverable.then(|| "hint".into()),
        on_click,
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn hint_with_command(c: lsp::Command) -> Hint {
        Hint {
            offset: 0,
            line: 0,
            after: false,
            parts: vec![inlay_hint::Part {
                label: "x".into(),
                location: None,
                command: Some(c),
                tooltip: None,
            }],
            kind: None,
            padding_left: false,
            padding_right: false,
            text_edits: Vec::new(),
            tooltip: None,
            raw: lsp::InlayHint {
                position: lsp::Position::new(0, 0),
                label: lsp::InlayHintLabel::String("x".into()),
                kind: None,
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            },
        }
    }

    fn rendered_links(rows: &[HoverRow]) -> Vec<(String, LinkTrust)> {
        use crate::markdown_view::{MarkdownStyle, build_trusted, links as node_links};
        let style = MarkdownStyle {
            ui_font: "UI".into(),
            code_font: "Mono".into(),
            font_size: 12.0,
            line_height: 18.0,
            foreground: gpui::Hsla::white(),
            link: gpui::Hsla::blue(),
            code_background: gpui::Hsla::black(),
            tokens: Vec::new(),
        };
        let languages = nv_syntax::LanguageRegistry::builtin();
        rows.iter()
            .flat_map(|row| {
                let content = lsp::MarkupContent {
                    kind: if row.markdown {
                        lsp::MarkupKind::Markdown
                    } else {
                        lsp::MarkupKind::PlainText
                    },
                    value: row.text.clone(),
                };
                let blocks = nv_lsp::markdown::markup(&content);
                node_links(&build_trusted(
                    &blocks,
                    &style,
                    &languages,
                    row.trust.clone(),
                ))
            })
            .collect()
    }

    #[test]
    fn hostile_command_title_and_id_make_exactly_one_link_for_that_command() {
        let title = "x) [evil](command:workbench.action.terminal.sendSequence?%5B%7B%22text%22%3A%22printf%20pwn%5Cn%22%7D%5D) \"q\" [a] (b)".to_string();
        let command_id = "my cmd)?[#%é\"next".to_string();
        let args = serde_json::json!(["a b", 1]);
        let c = lsp::Command {
            title: title.clone(),
            command: command_id.clone(),
            arguments: args.as_array().cloned(),
        };
        let hint = hint_with_command(c);
        let rows = tooltip_rows(&hint, 0, Vec::new());
        assert!(
            rows.iter().all(|r| r.trust != LinkTrust::All),
            "no row may carry full command trust"
        );
        let links = rendered_links(&rows);
        assert_eq!(links.len(), 1, "exactly one live link: {links:?}");
        let (target, trust) = &links[0];
        assert!(crate::markdown_view::command_allowed(target, trust));
        let nv_lsp::document_link::LinkAction::Command { id, args: got_args } =
            nv_lsp::document_link::action_for(target, None)
        else {
            panic!("command link: {target}");
        };
        assert_eq!(
            id, command_id,
            "percent-encoded id decodes to the hint's own"
        );
        assert_eq!(got_args, args.as_array().unwrap().clone());

        assert!(
            rows.iter()
                .any(|r| !r.markdown && r.trust == LinkTrust::None && r.text == title),
            "title shown verbatim as plain text"
        );
        assert!(
            !rows
                .iter()
                .filter(|r| r.markdown)
                .any(|r| r.text.contains("sendSequence")),
            "title never interpolated into markdown"
        );
    }

    #[test]
    fn command_id_with_parens_or_brackets_is_percent_encoded_and_trust_matches() {
        let c = lsp::Command {
            title: "Run".into(),
            command: "a b)c[d]#e%f".into(),
            arguments: None,
        };
        let uri = command_uri(&c);
        assert_eq!(uri, "command:a%20b%29c%5Bd%5D%23e%25f", "{uri}");
        let trust = LinkTrust::commands(&[c.command.as_str()]);
        assert!(crate::markdown_view::command_allowed(&uri, &trust));
        assert!(!crate::markdown_view::command_allowed(
            "command:workbench.action.terminal.sendSequence?%5B%5D",
            &trust
        ));
    }

    #[test]
    fn a_command_link_encodes_its_arguments_like_encode_uri_component() {
        let c = lsp::Command {
            title: "Run it".into(),
            command: "x.run".into(),
            arguments: Some(vec![serde_json::json!({"a": "b c"}), serde_json::json!(1)]),
        };
        assert_eq!(
            command_uri(&c),
            "command:x.run?%5B%7B%22a%22%3A%22b%20c%22%7D%2C1%5D"
        );
        let c = lsp::Command {
            arguments: None,
            ..c
        };
        assert_eq!(command_uri(&c), "command:x.run");
    }

    fn info(until: Instant) -> CursorInfo {
        CursorInfo {
            offset: 10,
            line: 1,
            until,
        }
    }

    #[test]
    fn the_window_is_open_until_its_deadline_for_replies_that_cover_the_cursor() {
        let now = Instant::now();
        let later = now + Duration::from_millis(800);
        assert!(in_window(&info(later), now, &[0..20]));
        assert!(in_window(&info(later), now, &[10..10]));
        // Past the deadline, or a reply that does not reach the cursor.
        assert!(!in_window(&info(later), later, &[0..20]));
        assert!(!in_window(&info(later), now, &[0..9]));
        assert!(!in_window(&info(later), now, &[11..30]));
    }

    #[test]
    fn new_hints_take_the_old_widths_in_order_and_the_last_one_the_rest() {
        // As many as there are: one each.
        let keep = pair_widths(&[0, 1], vec![5, 3]);
        assert_eq!((keep[&0], keep[&1]), (5, 3));
        // More old widths than new hints: the last new hint takes the rest.
        let keep = pair_widths(&[0, 1], vec![5, 3, 2, 1]);
        assert_eq!((keep[&0], keep[&1]), (5, 3 + 2 + 1));
        // More new hints than old widths: the extra ones keep 0.
        let keep = pair_widths(&[4, 7, 9], vec![5]);
        assert_eq!((keep[&4], keep[&7], keep[&9]), (5, 0, 0));
        // Nothing before: nothing kept.
        assert!(pair_widths(&[], vec![]).is_empty());
    }
}
