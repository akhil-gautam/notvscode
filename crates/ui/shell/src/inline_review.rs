//! Inline review of agent edits in the editor (P7E-T20, AM-7E-C2-1 R2):
//! - Per-hunk view zones (`add_zone_widget_silent` so the viewport never jumps, T20-03) with
//!   Keep / Undo actions and removed lines in `diffEditor.removedLineBackground`.
//! - Inserted line decorations preserving quick-diff `marks` (T20-04).
//! - Editor-scoped `chatEdits.*` context keys (T20-02) gating Cmd+Y / Cmd+N / Alt+F5 /
//!   Shift+Cmd+Y / Shift+Cmd+N / Alt+Cmd+Y / Shift+Alt+F7.
//! - Commands `chatEditor.action.{acceptHunk,undoHunk,navigateNext,navigatePrevious,accept,
//!   reject,acceptAllEdits,toggleDiff}` with VS Code 1.143.0 titles, per-file accept/reject
//!   (T20-01), nearest-hunk Keep/Undo (T19-03), and busy guards (T20-05).
//!
//! Explicitly deferred (T20-06, T20-08): `chatEditor.action.showAccessibleDiffView`,
//! `chatEditor.action.reviewChanges`, the floating `chat-editor-overlay-widget` toolbar, and
//! inline zones for parked (background) chats. `chat.editing.revealNextChangeOnResolve` is
//! treated as always on (default `true`, T19-04).
use crate::{
    chat::{holds, same_file},
    code_actions::ReasonTip,
    diff_editor::{Change, Side},
    documents::Document,
    globals::{AppHandler, ThemeExt},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    App, AppContext, Context, Entity, EntityId, Global, Hsla, MouseButton, Pixels, Render,
    SharedString, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use nv_agent_host::ReviewDecision;
use nv_agent_panel::{AgentPanel, AgentPanelEvent, ChatId, codicon};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_editor::ZoneId;
use nv_editor_view::{
    EditorView,
    plan::{Decorations, LineKind},
};
use nv_keymap::ContextKeys;
use nv_review::{
    FileReview, ReviewSet,
    inline::{self, InlineHunk},
};
use nv_text::{SelRange, Selections};
use nv_workspace::OpenMode;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

/// The zone's button row height; a hunk zone is `REMOVED_HEADER_ROWS + removed.len()` rows tall.
pub const REMOVED_HEADER_ROWS: f32 = 1.0;

/// VS Code 1.143.0 nls 14633 / 14634 (`acceptHunk`, 1.141.0: 13553 / 13554).
pub const KEEP_HUNK_TITLE: &str = "Keep this Change";
pub const KEEP_HUNK_SHORT: &str = "Keep";

/// VS Code 1.143.0 nls 14646 / 14647 (`undoHunk`, 1.141.0: 13566 / 13567).
pub const UNDO_HUNK_TITLE: &str = "Undo this Change";
pub const UNDO_HUNK_SHORT: &str = "Undo";

/// Cheap signature identifying the inputs to inline-review layout for one editor view (T20-07).
#[derive(Clone, PartialEq, Eq)]
struct ViewSig {
    path: PathBuf,
    review_sig: Option<(ChatId, u64)>,
    doc_version: u64,
}

struct ViewState {
    view: WeakEntity<EditorView>,
    sig: ViewSig,
    hunks: Vec<InlineHunk>,
    zones: Vec<ZoneId>,
    has_review_lines: bool,
}

/// Per-workbench inline review state (stored via [`InlineReviewStates`] so `Workbench` needs no
/// new field).
#[derive(Default)]
pub struct State {
    scheduled: bool,
    views: HashMap<EntityId, ViewState>,
    layout_calls: usize,
    last_tooltip: Option<String>,
    _subs: Vec<Subscription>,
}

/// Count of `nv_review::inline::layout` calls executed by `refresh` for `wb` (T20-07).
#[doc(hidden)]
pub fn layout_count_for_workbench(wb: &Entity<Workbench>, cx: &App) -> usize {
    state_for(wb.entity_id(), cx).map_or(0, |s| s.borrow().layout_calls)
}

/// Last hover tooltip text built by an inline-review `HunkZone` button for `wb` (for tests).
#[doc(hidden)]
pub fn last_tooltip_for_workbench(wb: &Entity<Workbench>, cx: &App) -> Option<String> {
    state_for(wb.entity_id(), cx).and_then(|s| s.borrow().last_tooltip.clone())
}

#[derive(Default)]
struct InlineReviewStates(HashMap<EntityId, Rc<RefCell<State>>>);
impl Global for InlineReviewStates {}

fn state_for(wb_id: EntityId, cx: &App) -> Option<Rc<RefCell<State>>> {
    cx.try_global::<InlineReviewStates>()?
        .0
        .get(&wb_id)
        .cloned()
}

fn review_file<'a>(review: &'a ReviewSet, path: &Path) -> Option<&'a FileReview> {
    review.pending().find(|f| same_file(&f.path, path))
}

fn doc_live_text(wb: &Workbench, path: &Path, cx: &App) -> Option<String> {
    wb.documents
        .iter()
        .find(|d| holds(d, path) && d.diff.is_none() && d.pane.is_none())
        .map(|d| d.primary_view().read(cx).editor().text())
}

/// Attach inline review reconciliation to a workbench and its [`AgentPanel`].
pub fn attach(
    wb: &Entity<Workbench>,
    panel: &Entity<AgentPanel>,
    window: &mut Window,
    cx: &mut App,
) {
    let wb_id = wb.entity_id();
    let state = Rc::new(RefCell::new(State::default()));
    if cx.try_global::<InlineReviewStates>().is_none() {
        cx.set_global(InlineReviewStates::default());
    }
    cx.global_mut::<InlineReviewStates>()
        .0
        .insert(wb_id, state.clone());

    let wb_weak = wb.downgrade();
    let panel_obs = cx.observe(panel, move |_, cx| {
        if let Some(wb) = wb_weak.upgrade() {
            refresh_soon(&wb, cx);
        }
    });

    let wb_weak = wb.downgrade();
    let panel_sub = cx.subscribe(panel, move |_, ev: &AgentPanelEvent, cx| {
        if matches!(ev, AgentPanelEvent::ContextChanged)
            && let Some(wb) = wb_weak.upgrade()
        {
            refresh_soon(&wb, cx);
        }
    });

    let wb_obs = cx.observe(wb, |wb, cx| {
        refresh_soon(&wb, cx);
    });

    let release = cx.observe_release(wb, move |_, cx| {
        if cx.has_global::<InlineReviewStates>() {
            cx.global_mut::<InlineReviewStates>().0.remove(&wb_id);
        }
    });

    state.borrow_mut()._subs = vec![panel_obs, panel_sub, wb_obs, release];

    let panel_clone = panel.clone();
    wb.update(cx, |wb, cx| {
        refresh(wb, &panel_clone, &state, window, cx);
    });
}

/// Debounced refresh: coalesces multiple workbench/panel notifications into one flush (T20-07).
pub fn refresh_soon(wb: &Entity<Workbench>, cx: &mut App) {
    let wb_id = wb.entity_id();
    let Some(state) = state_for(wb_id, cx) else {
        return;
    };
    {
        let mut s = state.borrow_mut();
        if s.scheduled {
            return;
        }
        s.scheduled = true;
    }
    let wb_weak = wb.downgrade();
    let win_handle = wb.read(cx).window;
    cx.defer(move |cx| {
        state.borrow_mut().scheduled = false;
        let Some(wb) = wb_weak.upgrade() else {
            return;
        };
        let panel = wb.read(cx).agent_panel.clone();
        let _ = win_handle.update(cx, |_, window, cx| {
            wb.update(cx, |wb, cx| {
                refresh(wb, &panel, &state, window, cx);
            });
        });
    });
}

/// Run an immediate refresh for `wb` (used by tests checking idempotence).
pub fn refresh_for_workbench(wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>) {
    let Some(state) = state_for(cx.entity_id(), cx) else {
        return;
    };
    let panel = wb.agent_panel.clone();
    refresh(wb, &panel, &state, window, cx);
}

/// Reconcile inline review zones and line decorations for every open editor view in `wb`.
/// Checks the cheap signature `(path, (chat_id, review.generation()), doc_version)` before
/// reading review contents, cloning text, or diffing; never clones `ReviewSet` (T20-07).
pub fn refresh(
    wb: &mut Workbench,
    panel: &Entity<AgentPanel>,
    state: &Rc<RefCell<State>>,
    _window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let wb_weak = cx.entity().downgrade();
    let panel_weak = panel.downgrade();
    let review_sig = {
        let p = panel.read(cx);
        p.session()
            .map(|s| (p.current_chat_id(), s.review().generation()))
    };

    // Collect every non-diff, non-pane open editor view and its path + doc version.
    let mut open_views: Vec<(EntityId, Entity<EditorView>, PathBuf, u64)> = Vec::new();
    for doc in &wb.documents {
        if doc.loading || doc.diff.is_some() || doc.pane.is_some() {
            continue;
        }
        let Some(path) = doc.path.clone() else {
            continue;
        };
        for (_, view) in doc.views() {
            let version = view.read(cx).editor().version();
            open_views.push((view.entity_id(), view.clone(), path.clone(), version));
        }
    }

    let seen_ids: HashSet<EntityId> = open_views.iter().map(|(id, _, _, _)| *id).collect();
    let mut s = state.borrow_mut();

    // Drop closed views from state.
    s.views.retain(|id, _| seen_ids.contains(id));

    for (view_id, view, path, doc_version) in open_views {
        let sig = ViewSig {
            path: path.clone(),
            review_sig,
            doc_version,
        };
        // Fast path (T20-07): unchanged cheap signature -> no ReviewSet read, no text clone,
        // no RowMap/Myers diffing!
        if let Some(existing) = s.views.get(&view_id)
            && existing.sig == sig
        {
            continue;
        }

        let (review_path, hunks) = {
            let p = panel.read(cx);
            match p
                .session()
                .and_then(|sess| review_file(sess.review(), &path))
            {
                Some(f) => {
                    let live_bytes = view.read(cx).editor().rope().len_bytes();
                    let hunks = if inline::exceeds_inline_limit(f, Some(live_bytes)) {
                        Vec::new()
                    } else {
                        s.layout_calls += 1;
                        let live = view.read(cx).editor().text();
                        inline::layout(f, Some(&live))
                    };
                    (Some(f.path.clone()), hunks)
                }
                None => (None, Vec::new()),
            }
        };

        let existing = s.views.get_mut(&view_id);
        let unchanged_hunks = existing.as_ref().is_some_and(|e| e.hunks == hunks);

        if unchanged_hunks {
            if let Some(e) = existing {
                e.sig = sig;
            }
            continue;
        }

        // Tear down prior zones on this view.
        let prev_zones = existing
            .as_ref()
            .map(|e| e.zones.clone())
            .unwrap_or_default();
        let had_lines = existing.as_ref().is_some_and(|e| e.has_review_lines);

        if !prev_zones.is_empty() {
            view.update(cx, |v, cx| {
                for id in prev_zones {
                    v.remove_zone_widget(id, cx);
                }
            });
        }

        let mut new_zones = Vec::with_capacity(hunks.len());
        if !hunks.is_empty() {
            let review_path = review_path.unwrap_or_else(|| path.clone());
            let (font_family, font_size, line_height, removed_bg, fg) = {
                let style = view.read(cx).style();
                (
                    style.font_family.clone(),
                    style.font_size,
                    style.line_height,
                    style.diff.removed_line,
                    style.foreground,
                )
            };
            for h in &hunks {
                let rows = REMOVED_HEADER_ROWS + h.removed.len() as f32;
                let zone_view = cx.new(|_| HunkZone {
                    path: review_path.clone(),
                    hunk_index: h.index,
                    removed: h.removed.clone(),
                    panel: panel_weak.clone(),
                    wb: wb_weak.clone(),
                    font_family: font_family.clone(),
                    font_size,
                    line_height,
                    removed_bg,
                    fg,
                });
                let id = view.update(cx, |v, cx| {
                    let rope = v.editor().rope();
                    let max_row = rope.len_lines().saturating_sub(1);
                    let offset = rope.line_to_byte(h.anchor.min(max_row));
                    // T20-03 (R2): never scroll the viewport when adding inline review zones.
                    v.add_zone_widget_silent(offset, rows, zone_view.into(), None, cx)
                });
                new_zones.push(id);
            }
        }

        let has_review_lines = !hunks.is_empty();
        if has_review_lines || had_lines {
            view.update(cx, |v, cx| {
                let dec = review_decorations(&hunks, v.decorations());
                v.set_decorations(dec, cx);
            });
        }

        s.views.insert(
            view_id,
            ViewState {
                view: view.downgrade(),
                sig,
                hunks,
                zones: new_zones,
                has_review_lines,
            },
        );
    }

    // Clear zones on any views whose documents disappeared or turned into non-text panes.
    s.views.retain(|_, vs| vs.view.upgrade().is_some());
}

/// `base` with `lines` replaced by `(added rows, LineKind::Inserted)` for every hunk;
/// `marks`, `text`, `numbers` and `signs` are untouched (I3, T20-04).
pub fn review_decorations(hunks: &[InlineHunk], base: &Decorations) -> Decorations {
    let lines = hunks
        .iter()
        .filter(|h| !h.added.is_empty())
        .map(|h| (h.added.start as u32..h.added.end as u32, LineKind::Inserted))
        .collect();
    Decorations {
        lines,
        ..base.clone()
    }
}

/// Write the editor-scoped `chatEdits.*` context keys for the focused editor (T20-02, R2).
pub(crate) fn write_context(
    wb: &Workbench,
    doc: &Document,
    focused: &Entity<EditorView>,
    ctx: &mut ContextKeys,
    cx: &App,
) {
    let panel = wb.agent_panel.read(cx);
    let busy = panel.is_busy();
    ctx.set_bool("chatEdits.isRequestInProgress", busy);

    let file = (!doc.loading && doc.diff.is_none() && doc.pane.is_none())
        .then_some(doc.path.as_deref())
        .flatten()
        .and_then(|path| panel.session().and_then(|s| review_file(s.review(), path)));

    let Some(file) = file else {
        ctx.set_bool("chatEdits.hasEditorModifications", false);
        ctx.set_bool("chatEdits.cursorInChangeRange", false);
        ctx.set_bool("chatEdits.isCurrentlyBeingModified", false);
        return;
    };

    let view = focused.read(cx);
    let ed = view.editor();
    let doc_version = ed.version();
    let cursor_row = ed.rope().byte_to_line(ed.selections().primary().head);
    let review_sig = panel
        .session()
        .map(|s| (panel.current_chat_id(), s.review().generation()));

    // Use cached hunks when fresh to avoid re-diffing on cursor moves / keystrokes.
    let hunks = cx
        .try_global::<InlineReviewStates>()
        .and_then(|m| {
            m.0.values().find_map(|st| {
                let st = st.borrow();
                let vs = st.views.get(&focused.entity_id())?;
                (vs.sig.doc_version == doc_version && vs.sig.review_sig == review_sig)
                    .then(|| vs.hunks.clone())
            })
        })
        .unwrap_or_else(|| {
            if inline::exceeds_inline_limit(file, Some(ed.rope().len_bytes())) {
                Vec::new()
            } else {
                inline::layout(file, Some(&ed.text()))
            }
        });

    let in_range = inline::hunk_at(&hunks, cursor_row).is_some();
    ctx.set_bool("chatEdits.hasEditorModifications", true);
    ctx.set_bool("chatEdits.cursorInChangeRange", in_range);
    ctx.set_bool("chatEdits.isCurrentlyBeingModified", busy);
}

// ---- HunkZone view ----------------------------------------------------------------------

struct HunkZone {
    path: PathBuf,
    hunk_index: usize,
    removed: Vec<String>,
    panel: WeakEntity<AgentPanel>,
    wb: WeakEntity<Workbench>,
    font_family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
    removed_bg: Hsla,
    fg: Hsla,
}

impl Render for HunkZone {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let hover = color(theme, "toolbar.hoverBackground");
        let fg = self.fg;
        let index = self.hunk_index;
        let lh = self.line_height;
        let removed_bg = self.removed_bg;

        let keep_wb = self.wb.clone();
        let keep_panel = self.panel.clone();
        let keep_path = self.path.clone();

        let undo_wb = self.wb.clone();
        let undo_panel = self.panel.clone();
        let undo_path = self.path.clone();

        let tip_wb = self.wb.clone();
        let button =
            |id_prefix: &'static str, glyph: char, label: &'static str, tip: &'static str| {
                let selector = format!("{id_prefix}-{index}");
                let wb_for_tip = tip_wb.clone();
                div()
                    .id((id_prefix, index))
                    .debug_selector(move || selector.clone())
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .px(px(6.0))
                    .h(lh)
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(fg)
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .tooltip(move |_, cx| {
                        if let Some(st) = state_for(wb_for_tip.entity_id(), cx) {
                            st.borrow_mut().last_tooltip = Some(tip.to_string());
                        }
                        cx.new(|_| ReasonTip(tip.into())).into()
                    })
                    .child(codicon::glyph(glyph, px(12.0), fg))
                    .child(label)
            };

        let header = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.0))
            .pr(px(8.0))
            .h(lh * REMOVED_HEADER_ROWS)
            .child(
                button(
                    "inline-hunk-keep",
                    codicon::CHECK,
                    KEEP_HUNK_SHORT,
                    KEEP_HUNK_TITLE,
                )
                .on_click(move |_, window, cx| {
                    if let (Some(wb), Some(panel)) = (keep_wb.upgrade(), keep_panel.upgrade()) {
                        resolve_hunk(
                            &wb,
                            &panel,
                            keep_path.clone(),
                            index,
                            true,
                            None,
                            window,
                            cx,
                        );
                    }
                }),
            )
            .child(
                button(
                    "inline-hunk-undo",
                    codicon::DISCARD,
                    UNDO_HUNK_SHORT,
                    UNDO_HUNK_TITLE,
                )
                .on_click(move |_, window, cx| {
                    if let (Some(wb), Some(panel)) = (undo_wb.upgrade(), undo_panel.upgrade()) {
                        resolve_hunk(
                            &wb,
                            &panel,
                            undo_path.clone(),
                            index,
                            false,
                            None,
                            window,
                            cx,
                        );
                    }
                }),
            );

        let mut root = div().w_full().flex().flex_col().child(header);
        for line in &self.removed {
            root = root.child(
                div()
                    .w_full()
                    .h(lh)
                    .bg(removed_bg)
                    .font_family(self.font_family.clone())
                    .text_size(self.font_size)
                    .line_height(lh)
                    .text_color(fg)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(line.clone()),
            );
        }
        root
    }
}

// ---- navigation & decision helpers ------------------------------------------------------

fn set_editor_cursor_row(view: &Entity<EditorView>, row: usize, cx: &mut App) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let max_row = ed.rope().len_lines().saturating_sub(1);
            let at = ed.rope().line_to_byte(row.min(max_row));
            ed.set_selections(Selections::single(SelRange::cursor(at)));
            ed.reveal_primary();
        });
    });
}

/// Open `path` in `wb` and place the cursor on 0-based `row`.
fn open_at_row(wb: &Entity<Workbench>, path: &Path, row: usize, window: &mut Window, cx: &mut App) {
    let target = path.to_path_buf();
    wb.update(cx, |wb, cx| wb.open_path(target.clone(), window, cx));
    let view = wb
        .read(cx)
        .documents
        .iter()
        .find(|d| holds(d, &target))
        .map(|d| d.cursor_view().clone());
    if let Some(view) = view {
        set_editor_cursor_row(&view, row, cx);
        return;
    }
    // File is loading asynchronously: reveal once loaded.
    let slot: Rc<RefCell<Option<Subscription>>> = Rc::default();
    let held = slot.clone();
    let error_key =
        crate::workbench::MessageSource::Open(crate::documents::absolute_clean(target.clone()))
            .key();
    let sub = cx.observe(wb, move |wb, cx| {
        let found = wb
            .read(cx)
            .documents
            .iter()
            .find(|d| holds(d, &target))
            .map(|d| d.cursor_view().clone());
        let failed = wb.read(cx).has_open_error_key(&error_key);
        if let Some(view) = &found {
            set_editor_cursor_row(view, row, cx);
        }
        if found.is_some() || failed {
            held.borrow_mut().take();
        }
    });
    *slot.borrow_mut() = Some(sub);
}

fn next_other_pending(
    review: &ReviewSet,
    from: &Path,
    wb: &Workbench,
    cx: &App,
) -> Option<(PathBuf, usize)> {
    let pending: Vec<&FileReview> = review.pending().collect();
    let idx = pending.iter().position(|f| same_file(&f.path, from))?;
    let n = pending.len();
    for step in 1..n {
        let f = pending[(idx + step) % n];
        let live = doc_live_text(wb, &f.path, cx);
        let hunks = inline::layout(f, live.as_deref());
        if let Some(first) = hunks.first() {
            return Some((f.path.clone(), first.cursor_row(true)));
        }
    }
    None
}

/// Resolve a single hunk (`keep` = true -> `KeepHunk`, false -> `UndoHunk`) and advance cursor
/// to the next remaining hunk in the file (wrapping) or jump to the next pending file when none
/// remain (T19-03, T19-04, T20-05).
#[allow(clippy::too_many_arguments)]
fn resolve_hunk(
    wb: &Entity<Workbench>,
    panel: &Entity<AgentPanel>,
    path: PathBuf,
    hunk_index: usize,
    keep: bool,
    from_row: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    if panel.read(cx).is_busy() {
        return;
    }
    // Capture the next pending file BEFORE resolving so `[x, a, b]` jumps from `a` to `b`.
    let next_file = panel
        .read(cx)
        .session()
        .and_then(|s| next_other_pending(s.review(), &path, wb.read(cx), cx));

    let decision = if keep {
        ReviewDecision::KeepHunk(path.clone(), hunk_index)
    } else {
        ReviewDecision::UndoHunk(path.clone(), hunk_index)
    };
    panel.update(cx, |p, cx| p.review(decision, cx));

    // Advance cursor to next hunk in the same file, or jump to next pending file if settled.
    let remaining_row = panel.read(cx).session().and_then(|s| {
        let f = review_file(s.review(), &path)?;
        let live = doc_live_text(wb.read(cx), &f.path, cx);
        let hunks = inline::layout(f, live.as_deref());
        if hunks.is_empty() {
            return None;
        }
        let target_idx = from_row
            .and_then(|r| inline::next_in_file(&hunks, r))
            .unwrap_or(hunks[0].index);
        hunks
            .iter()
            .find(|h| h.index == target_idx)
            .map(|h| h.cursor_row(true))
    });

    if let Some(row) = remaining_row {
        if let Some(view) = wb.read(cx).active_view() {
            set_editor_cursor_row(&view, row, cx);
        }
    } else if let Some((next_path, next_row)) = next_file {
        open_at_row(wb, &next_path, next_row, window, cx);
    }

    refresh_soon(wb, cx);
}

fn active_editor_path_and_row(wb: &Workbench, cx: &App) -> Option<(PathBuf, usize, String)> {
    let doc = wb.active_document()?;
    if doc.loading || doc.diff.is_some() || doc.pane.is_some() {
        return None;
    }
    let path = doc.path.clone()?;
    let view = doc.cursor_view().read(cx);
    let ed = view.editor();
    let row = ed.rope().byte_to_line(ed.selections().primary().head);
    Some((path, row, ed.text()))
}

fn run_hunk_command(keep: bool, cx: &mut App) {
    Workbench::update_active(cx, move |wb, window, cx| {
        let wb_entity = cx.entity();
        let panel = wb.agent_panel.clone();
        window.defer(cx, move |window, cx| {
            if panel.read(cx).is_busy() {
                return;
            }
            let Some((path, row, live)) = active_editor_path_and_row(wb_entity.read(cx), cx) else {
                return;
            };
            let target = panel.read(cx).session().and_then(|s| {
                let f = review_file(s.review(), &path)?;
                let hunks = inline::layout(f, Some(&live));
                // T19-03: nearest hunk above or below cursor.
                let idx = inline::nearest(&hunks, row)?;
                Some((f.path.clone(), idx))
            });
            if let Some((review_path, idx)) = target {
                resolve_hunk(
                    &wb_entity,
                    &panel,
                    review_path,
                    idx,
                    keep,
                    Some(row),
                    window,
                    cx,
                );
            }
        });
    });
}

fn run_file_command(keep: bool, cx: &mut App) {
    // T20-01 (R2): accept = KeepFile(active), reject = UndoFile(active) without confirmation,
    // then jump to the next pending file (T19-04).
    Workbench::update_active(cx, move |wb, window, cx| {
        let wb_entity = cx.entity();
        let panel = wb.agent_panel.clone();
        window.defer(cx, move |window, cx| {
            if panel.read(cx).is_busy() {
                return;
            }
            let Some((path, _, _)) = active_editor_path_and_row(wb_entity.read(cx), cx) else {
                return;
            };
            let target = panel.read(cx).session().and_then(|s| {
                let f = review_file(s.review(), &path)?;
                let next_file = next_other_pending(s.review(), &f.path, wb_entity.read(cx), cx);
                Some((f.path.clone(), next_file))
            });
            let Some((review_path, next_file)) = target else {
                return;
            };
            let decision = if keep {
                ReviewDecision::KeepFile(review_path)
            } else {
                ReviewDecision::UndoFile(review_path)
            };
            panel.update(cx, |p, cx| p.review(decision, cx));
            if let Some((next_path, next_row)) = next_file {
                open_at_row(&wb_entity, &next_path, next_row, window, cx);
            }
            refresh_soon(&wb_entity, cx);
        });
    });
}

fn run_navigate_command(forward: bool, cx: &mut App) {
    Workbench::update_active(cx, move |wb, window, cx| {
        let wb_entity = cx.entity();
        let panel = wb.agent_panel.clone();
        window.defer(cx, move |window, cx| {
            let active = active_editor_path_and_row(wb_entity.read(cx), cx);
            let from = active
                .as_ref()
                .map(|(p, _, _)| p.as_path())
                .unwrap_or(Path::new(""));
            let row = active.as_ref().map_or(0, |(_, r, _)| *r);

            let target = panel.read(cx).session().and_then(|s| {
                let review = s.review();
                let from_review_path = review_file(review, from)
                    .map(|f| f.path.as_path())
                    .unwrap_or(from);
                let wb_ref = wb_entity.read(cx);
                let lives = |p: &Path| doc_live_text(wb_ref, p, cx);
                let (dest_path, hunk_idx) =
                    inline::navigate(review, from_review_path, row, &lives, forward)?;
                let f = review_file(review, &dest_path)?;
                let live = lives(&f.path);
                let hunks = inline::layout(f, live.as_deref());
                let hunk = hunks.iter().find(|h| h.index == hunk_idx)?;
                Some((f.path.clone(), hunk.cursor_row(forward)))
            });

            if let Some((dest_path, dest_row)) = target {
                open_at_row(&wb_entity, &dest_path, dest_row, window, cx);
            }
        });
    });
}

fn run_toggle_diff(cx: &mut App) {
    Workbench::update_active(cx, move |wb, window, cx| {
        // If already in a diff editor for a chat review, switch back to the file editor.
        if let Some(diff_file) = wb
            .active_document()
            .and_then(|d| d.diff.as_ref().map(|diff| diff.change.file.clone()))
        {
            wb.open_path(diff_file, window, cx);
            return;
        }
        let Some(doc) = wb.active_document() else {
            return;
        };
        if doc.loading || doc.pane.is_some() {
            return;
        }
        let Some(path) = doc.path.clone() else {
            return;
        };
        let doc_id = doc.id;
        let panel = wb.agent_panel.clone();
        let baseline = panel.read(cx).session().and_then(|s| {
            let f = review_file(s.review(), &path)?;
            Some(f.baseline.clone())
        });
        let Some(baseline) = baseline else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let change = Change {
            file: path.clone(),
            head_path: path,
            original: baseline.map(Side::Text),
            modified: Side::Doc(doc_id),
            title: format!("{name} (Chat Edits)"),
        };
        wb.open_change(change, OpenMode::Pinned, window, cx);
    });
}

fn meta(id: &'static str, title: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some("Chat"),
    }
}

/// Register the eight inline-review commands (VS Code 1.143.0 titles, T20-10).
pub fn register(reg: &mut Registry<AppHandler>) {
    reg.register(
        meta("chatEditor.action.acceptHunk", KEEP_HUNK_TITLE),
        Rc::new(|_, _, cx| run_hunk_command(true, cx)),
    )
    .expect("unique");
    reg.register(
        meta("chatEditor.action.undoHunk", UNDO_HUNK_TITLE),
        Rc::new(|_, _, cx| run_hunk_command(false, cx)),
    )
    .expect("unique");
    reg.register(
        meta("chatEditor.action.navigateNext", "Go to Next Chat Edit"),
        Rc::new(|_, _, cx| run_navigate_command(true, cx)),
    )
    .expect("unique");
    reg.register(
        meta(
            "chatEditor.action.navigatePrevious",
            "Go to Previous Chat Edit",
        ),
        Rc::new(|_, _, cx| run_navigate_command(false, cx)),
    )
    .expect("unique");
    reg.register(
        meta("chatEditor.action.acceptAllEdits", "Keep All Chat Edits"),
        Rc::new(|_, _, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                let wb_entity = cx.entity();
                let panel = wb.agent_panel.clone();
                window.defer(cx, move |_, cx| {
                    if panel.read(cx).is_busy() {
                        return;
                    }
                    panel.update(cx, |p, cx| p.review(ReviewDecision::KeepAll, cx));
                    refresh_soon(&wb_entity, cx);
                });
            });
        }),
    )
    .expect("unique");
    reg.register(
        meta("chatEditor.action.accept", "Keep Chat Edits"),
        Rc::new(|_, _, cx| run_file_command(true, cx)),
    )
    .expect("unique");
    reg.register(
        meta("chatEditor.action.reject", "Undo Chat Edits"),
        Rc::new(|_, _, cx| run_file_command(false, cx)),
    )
    .expect("unique");
    reg.register(
        meta(
            "chatEditor.action.toggleDiff",
            "Toggle Diff Editor for Chat Edits",
        ),
        Rc::new(|_, _, cx| run_toggle_diff(cx)),
    )
    .expect("unique");
}
