//! Expand and Shrink Selection (VS Code `SmartSelectController`). The first Expand with a
//! given selection asks the document's server for the ranges around each cursor, in one
//! `textDocument/selectionRange` request for all of them, merges them with the editor's own
//! (subword, word, blank line, whole text; `nv_editor::smart_select`), and walks each
//! selection outwards through its chain; Shrink walks back. The walk is kept only while the
//! selections are the ones it set; any other selection starts over. A reply for text or
//! selections that have changed since is dropped.
use crate::{documents::DocId, workbench::Workbench};
use gpui::{Context, Window};
use nv_editor::smart_select::{Options, Walker, chain_for_language};
use nv_lsp::{
    lsp::{self, TextDocumentIdentifier},
    selection_range,
};
use nv_text::{SelRange, Selections};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct SmartSelectState {
    run: Option<Run>,
    /// Numbers the commands: a reply of an older one does nothing.
    epoch: u64,
}

struct Run {
    doc: DocId,
    walkers: Vec<Walker>,
    /// The selections the walk set last.
    selections: Vec<Range<usize>>,
}

pub(crate) fn provider_in(caps: &lsp::ServerCapabilities) -> bool {
    !matches!(
        caps.selection_range_provider,
        None | Some(lsp::SelectionRangeProviderCapability::Simple(false))
    )
}

impl Workbench {
    fn smart_select_supported(&self, id: DocId) -> bool {
        self.server_for(id)
            .is_some_and(|s| provider_in(s.capabilities))
            || self.server_registered(id, "textDocument/selectionRange")
    }

    pub(crate) fn smart_select_closed(&mut self, id: DocId) {
        if self.smart_select.run.as_ref().is_some_and(|r| r.doc == id) {
            self.smart_select.run = None;
        }
    }

    /// `editor.action.smartSelect.expand` (`forward`) and `.shrink`.
    pub fn smart_select_run(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.editor_command_target(window, cx) else {
            return;
        };
        let id = doc.id;
        let view = doc.cursor_view().clone();
        let (current, heads, version) = {
            let e = view.read(cx).editor();
            let ranges = e.selections().ranges();
            (
                ranges.iter().map(|r| r.range()).collect::<Vec<_>>(),
                ranges.iter().map(|r| r.head).collect::<Vec<_>>(),
                e.version(),
            )
        };
        self.smart_select.epoch += 1;
        let epoch = self.smart_select.epoch;
        if let Some(run) = self
            .smart_select
            .run
            .as_mut()
            .filter(|r| r.doc == id && r.selections == current)
        {
            for w in &mut run.walkers {
                w.step(forward);
            }
            self.smart_select_apply(id, cx);
            return;
        }
        self.smart_select.run = None;
        let request = (self.smart_select_supported(id) && self.lsp_identity(id).is_some())
            .then(|| {
                let path = self.doc(id)?.path.clone()?;
                let server = self.server_for(id)?;
                Some(
                    server
                        .server
                        .request::<lsp::request::SelectionRangeRequest>(
                            lsp::SelectionRangeParams {
                                text_document: TextDocumentIdentifier {
                                    uri: nv_lsp::path_to_uri(&path),
                                },
                                positions: {
                                    let rope = view.read(cx).editor().rope();
                                    heads
                                        .iter()
                                        .map(|h| nv_lsp::to_position(&rope, *h))
                                        .collect()
                                },
                                work_done_progress_params: Default::default(),
                                partial_result_params: Default::default(),
                            },
                        ),
                )
            })
            .flatten();
        let Some(request) = request else {
            self.smart_select_start(id, forward, current, heads, None, cx);
            return;
        };
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let reply = request.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb.smart_select.epoch != epoch {
                    return;
                }
                let Some(view) = wb.doc(id).map(|d| d.cursor_view().clone()) else {
                    return;
                };
                // Selections or text that changed meanwhile: nothing is selected.
                let (now, v) = {
                    let e = view.read(cx).editor();
                    (
                        e.selections()
                            .ranges()
                            .iter()
                            .map(|r| r.range())
                            .collect::<Vec<_>>(),
                        e.version(),
                    )
                };
                if v != version || now != current {
                    return;
                }
                let reply = match reply {
                    Ok(r) => r,
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "selection ranges failed");
                        }
                        None
                    }
                };
                wb.smart_select_start(id, forward, current, heads, reply, cx);
            })
            .await;
        })
        .detach();
    }

    /// Build the walk for the selections `current` (cursors at `heads`) from the server's
    /// `reply` (if any) and take its first step.
    fn smart_select_start(
        &mut self,
        id: DocId,
        forward: bool,
        current: Vec<Range<usize>>,
        heads: Vec<usize>,
        reply: Option<Vec<lsp::SelectionRange>>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let language = view.read(cx).editor().language().id;
        let editor_settings = &self.settings.for_language(language).editor;
        let options = Options {
            select_subwords: editor_settings.smart_select.select_subwords,
            select_leading_and_trailing_whitespace: editor_settings
                .smart_select
                .select_leading_and_trailing_whitespace,
        };
        let rope = view.read(cx).editor().rope();
        let from_server = selection_range::chains(reply, &heads, &rope);
        // `C5o`: with no selection-range provider registered, the bracket provider takes their place.
        let brackets: Vec<Vec<Range<usize>>> = if !self.smart_select_supported(id) {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| heads.iter().map(|h| e.bracket_ranges(*h)).collect())
            })
        } else {
            Vec::new()
        };
        let walkers: Vec<Walker> = current
            .iter()
            .zip(&heads)
            .enumerate()
            .map(|(i, (selection, head))| {
                let server = from_server
                    .as_ref()
                    .and_then(|c| c.get(i))
                    .or_else(|| brackets.get(i))
                    .map_or(&[][..], Vec::as_slice);
                let ranges = chain_for_language(&rope, *head, server, language, options);
                Walker::new(selection.clone(), ranges)
            })
            .collect();
        let mut run = Run {
            doc: id,
            walkers,
            selections: current,
        };
        for w in &mut run.walkers {
            w.step(forward);
        }
        self.smart_select.run = Some(run);
        self.smart_select_apply(id, cx);
    }

    /// Select what the walk is at.
    fn smart_select_apply(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return;
        };
        let Some(run) = self.smart_select.run.as_mut() else {
            return;
        };
        let ranges: Vec<Range<usize>> = run.walkers.iter().map(|w| w.current()).collect();
        let primary = view.read(cx).editor().selections().primary_index();
        let selections = Selections::from_ranges(
            ranges
                .iter()
                .map(|r| SelRange::new(r.start, r.end))
                .collect(),
            primary,
        );
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| ed.set_selections(selections))
        });
        // What the editor holds now (it may have merged ranges) is what the walk must see
        // unchanged to carry on.
        run.selections = view
            .read(cx)
            .editor()
            .selections()
            .ranges()
            .iter()
            .map(|r| r.range())
            .collect();
    }
}

pub(crate) fn register_smart_select_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    for (id, title, forward) in [
        ("editor.action.smartSelect.expand", "Expand Selection", true),
        (
            "editor.action.smartSelect.shrink",
            "Shrink Selection",
            false,
        ),
        ("editor.action.smartSelect.grow", "Expand Selection", true),
    ] {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.smart_select_run(forward, window, cx)
                })
            }),
        )
        .expect("unique");
    }
}
