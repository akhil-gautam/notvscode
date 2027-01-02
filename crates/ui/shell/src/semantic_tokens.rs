//! Semantic tokens (VS Code `ModelSemanticColoring`). A document's server's
//! `textDocument/semanticTokens/full` colors it over the syntax highlight once the server
//! is ready, and again 300ms after the last edit; with `full.delta` the later requests
//! send the previous result id and splice the edits into the previous tokens. One request
//! per document is in flight: a change during it asks again when it answers. The tokens
//! move with edits meanwhile. Each token's style is the theme's `semanticTokenColors`
//! (or the default TextMate scopes) for its type, modifiers and language, when
//! `editor.semanticHighlighting.enabled` (or the theme, by default) turns them on.
use crate::{documents::DocId, globals::ThemeGlobal, workbench::Workbench};
use gpui::{Context, WeakEntity};
use nv_editor_view::SemanticPaint;
use nv_lsp::lsp::{
    self, SemanticTokensDeltaParams, SemanticTokensFullDeltaResult, SemanticTokensFullOptions,
    SemanticTokensLegend, SemanticTokensParams, SemanticTokensResult,
    SemanticTokensServerCapabilities, TextDocumentIdentifier,
    request::{SemanticTokensFullDeltaRequest, SemanticTokensFullRequest},
};
use std::{collections::HashMap, time::Duration};

/// `REQUEST_MIN_DELAY`: an edit asks again once typing pauses this long.
const EDIT_DELAY: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(crate) struct SemanticTokensState {
    docs: HashMap<DocId, DocTokens>,
}

#[derive(Default)]
struct DocTokens {
    /// Numbers the waits after edits: an older one does nothing.
    epoch: u64,
    task: Option<gpui::Task<()>>,
    requesting: bool,
    /// Asked for while a request was in flight: ask again when it answers.
    again: bool,
    /// The server's last result, for deltas.
    result_id: Option<String>,
    data: Vec<lsp::SemanticToken>,
    /// The (type, modifier bits) each style number of the painted tokens stands for.
    keys: Vec<(u32, u32)>,
}

enum Reply {
    Full(Option<String>, Vec<lsp::SemanticToken>),
    Delta(Option<String>, Vec<lsp::SemanticTokensEdit>),
}

/// The provider's legend, and whether it answers deltas.
fn provider(caps: &lsp::ServerCapabilities) -> Option<(&SemanticTokensLegend, bool)> {
    let options = match caps.semantic_tokens_provider.as_ref()? {
        SemanticTokensServerCapabilities::SemanticTokensOptions(o) => o,
        SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(o) => {
            &o.semantic_tokens_options
        }
    };
    let delta = match &options.full {
        Some(SemanticTokensFullOptions::Delta { delta }) => delta.unwrap_or(false),
        Some(SemanticTokensFullOptions::Bool(true)) => false,
        _ => return None,
    };
    Some((&options.legend, delta))
}

/// A token's paint: the theme's style for its legend type and modifier names.
fn paint(
    theme: &nv_theme::Theme,
    legend: &SemanticTokensLegend,
    (ty, mods): (u32, u32),
    language: &str,
) -> SemanticPaint {
    let Some(ty) = legend.token_types.get(ty as usize) else {
        return SemanticPaint::default();
    };
    let modifiers: Vec<&str> = legend
        .token_modifiers
        .iter()
        .enumerate()
        .filter(|(i, _)| *i < 32 && mods & (1 << i) != 0)
        .map(|(_, m)| m.as_str())
        .collect();
    let style = theme.semantic_style(ty.as_str(), &modifiers, language);
    SemanticPaint {
        color: style.foreground.map(nv_editor_view::style::hsla),
        bold: style.bold,
        italic: style.italic,
        underline: style.underline,
        strikethrough: style.strikethrough,
    }
}

impl Workbench {
    /// Whether document `id` shows semantic tokens (`editor.semanticHighlighting.enabled`,
    /// or the theme's `semanticHighlighting`).
    fn semantic_tokens_enabled(&self, id: DocId, cx: &Context<Self>) -> bool {
        let Some(doc) = self.doc(id) else {
            return false;
        };
        let language = doc.primary_view().read(cx).editor().language().id;
        let theme = &cx.global::<ThemeGlobal>().0;
        self.settings
            .for_language(language)
            .editor
            .semantic_highlighting
            .enabled(theme.semantic_highlighting())
    }

    /// Ask document `id`'s server for its tokens now (it opened, or its server is ready
    /// or asked for a refresh).
    pub(crate) fn semantic_tokens_request(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.semantic_tokens_enabled(id, cx) {
            self.semantic_tokens_clear(id, cx);
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let view = doc.primary_view().clone();
        let state = self.semantic_tokens.docs.entry(id).or_default();
        if state.requesting {
            state.again = true;
            return;
        }
        let previous = state.result_id.clone();
        let Some(server) = self.server_for(id) else {
            return;
        };
        let Some((_, delta)) = provider(server.capabilities) else {
            return;
        };
        let text_document = TextDocumentIdentifier {
            uri: nv_lsp::path_to_uri(&path),
        };
        let reply = match previous.filter(|_| delta) {
            Some(previous_result_id) => {
                let request = server.server.request::<SemanticTokensFullDeltaRequest>(
                    SemanticTokensDeltaParams {
                        text_document,
                        previous_result_id,
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                    },
                );
                futures::FutureExt::boxed(async move {
                    request.await.map(|r| match r {
                        Some(SemanticTokensFullDeltaResult::Tokens(t)) => {
                            Some(Reply::Full(t.result_id, t.data))
                        }
                        Some(SemanticTokensFullDeltaResult::TokensDelta(d)) => {
                            Some(Reply::Delta(d.result_id, d.edits))
                        }
                        Some(SemanticTokensFullDeltaResult::PartialTokensDelta { edits }) => {
                            Some(Reply::Delta(None, edits))
                        }
                        None => None,
                    })
                })
            }
            None => {
                let request =
                    server
                        .server
                        .request::<SemanticTokensFullRequest>(SemanticTokensParams {
                            text_document,
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                        });
                futures::FutureExt::boxed(async move {
                    request.await.map(|r| match r {
                        Some(SemanticTokensResult::Tokens(t)) => {
                            Some(Reply::Full(t.result_id, t.data))
                        }
                        Some(SemanticTokensResult::Partial(p)) => Some(Reply::Full(None, p.data)),
                        None => None,
                    })
                })
            }
        };
        if let Some(state) = self.semantic_tokens.docs.get_mut(&id) {
            state.requesting = true;
            state.again = false;
        }
        let version = view.read(cx).editor().version();
        let window = self.window;
        cx.spawn(async move |this: WeakEntity<Workbench>, cx| {
            let reply = reply.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                let reply = match reply {
                    Ok(r) => r,
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "semantic tokens failed");
                        }
                        None
                    }
                };
                wb.semantic_tokens_reply(id, version, reply, cx);
            })
            .await;
        })
        .detach();
    }

    fn semantic_tokens_reply(
        &mut self,
        id: DocId,
        version: u64,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.semantic_tokens.docs.get_mut(&id) else {
            return;
        };
        state.requesting = false;
        let mut again = std::mem::take(&mut state.again);
        // The painted tokens stay while a failed delta waits for the full answer.
        let mut repaint = true;
        match reply {
            Some(Reply::Full(result_id, data)) => {
                state.result_id = result_id;
                state.data = data;
            }
            Some(Reply::Delta(result_id, edits)) => {
                match nv_lsp::semantic_tokens::apply_edits(&state.data, &edits) {
                    Some(data) => {
                        state.result_id = result_id;
                        state.data = data;
                    }
                    None => {
                        // A delta that does not fit: ask for all of them.
                        state.result_id = None;
                        state.data.clear();
                        again = true;
                        repaint = false;
                    }
                }
            }
            // No answer (or a failure): the painted tokens stay.
            None => {}
        }
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        // Tokens of an older text would land in the wrong places: the edit since then
        // asks again (its wait is running, or it came while this request ran).
        if repaint && view.read(cx).editor().version() == version {
            self.semantic_tokens_paint(id, cx);
        }
        if again {
            self.semantic_tokens_request(id, cx);
        }
    }

    /// Turn the last result into the editor's tokens and their paints.
    fn semantic_tokens_paint(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.primary_view().clone();
        // Every view of the document paints the tokens.
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        let Some(path) = doc.path.clone() else { return };
        let Some(legend) = self
            .server_for(id)
            .and_then(|s| provider(s.capabilities).map(|(l, _)| l.clone()))
        else {
            return;
        };
        let Some(state) = self.semantic_tokens.docs.get_mut(&id) else {
            return;
        };
        let (rope, language) = {
            let v = view.read(cx);
            (
                v.editor().rope().clone(),
                crate::lsp::language_id(&path, v.editor(), cx),
            )
        };
        let theme = cx.global::<ThemeGlobal>().0.clone();
        let decoded = nv_lsp::semantic_tokens::decode(&state.data);
        let mut keys: Vec<(u32, u32)> = Vec::new();
        let mut palette: Vec<SemanticPaint> = Vec::new();
        let mut styles: HashMap<(u32, u32), Option<u32>> = HashMap::new();
        let mut tokens = Vec::new();
        for (range, ty, mods) in nv_lsp::semantic_tokens::byte_ranges(&rope, &decoded) {
            let style = *styles.entry((ty, mods)).or_insert_with(|| {
                let p = paint(&theme, &legend, (ty, mods), &language);
                // A token the theme does not style keeps its syntax highlight.
                (p != SemanticPaint::default()).then(|| {
                    keys.push((ty, mods));
                    palette.push(p);
                    palette.len() as u32 - 1
                })
            });
            if let Some(style) = style {
                tokens.push(nv_editor::SemanticToken { range, style });
            }
        }
        state.keys = keys;
        // The token array is shared by the document's splits: store it once and give the
        // other views only their paint palette (no per-view token copies).
        let mut tokens = Some(tokens);
        for view in views {
            view.update(cx, |v, cx| match tokens.take() {
                Some(t) => v.set_semantic_tokens(t, palette.clone(), cx),
                None => v.set_semantic_palette(palette.clone(), cx),
            });
        }
    }

    /// A document's text changed: ask again once typing pauses.
    pub(crate) fn semantic_tokens_changed(&mut self, id: DocId, cx: &mut Context<Self>) {
        let epoch = {
            let Some(state) = self.semantic_tokens.docs.get_mut(&id) else {
                return;
            };
            state.epoch += 1;
            state.task = None;
            state.epoch
        };
        let window = self.window;
        let task = cx.spawn(async move |this: WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(EDIT_DELAY).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .semantic_tokens
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.epoch == epoch)
                {
                    wb.semantic_tokens_request(id, cx);
                }
            })
            .await;
        });
        if let Some(state) = self.semantic_tokens.docs.get_mut(&id) {
            state.task = Some(task);
        }
    }

    /// The servers changed (one became ready, restarted or stopped), or one asked for a
    /// refresh: every open document asks again, from scratch unless `keep_results`.
    pub(crate) fn semantic_tokens_refresh(&mut self, keep_results: bool, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            if !keep_results && let Some(state) = self.semantic_tokens.docs.get_mut(&id) {
                state.result_id = None;
            }
            if self.server_for(id).is_some() {
                self.semantic_tokens_request(id, cx);
            } else {
                self.semantic_tokens_clear(id, cx);
            }
        }
    }

    /// The theme or settings changed: repaint the tokens (or drop them, or ask for them).
    pub(crate) fn semantic_tokens_restyle(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            if !self.semantic_tokens_enabled(id, cx) {
                self.semantic_tokens_clear(id, cx);
                continue;
            }
            let Some(state) = self.semantic_tokens.docs.get(&id) else {
                self.semantic_tokens_request(id, cx);
                continue;
            };
            let keys = state.keys.clone();
            let (Some(doc), Some(legend)) = (
                self.doc(id),
                self.server_for(id)
                    .and_then(|s| provider(s.capabilities).map(|(l, _)| l.clone())),
            ) else {
                continue;
            };
            let view = doc.primary_view().clone();
            let language = match &doc.path {
                Some(p) => crate::lsp::language_id(p, view.read(cx).editor(), cx),
                None => continue,
            };
            let theme = cx.global::<ThemeGlobal>().0.clone();
            let palette: Vec<SemanticPaint> = keys
                .iter()
                .map(|k| paint(&theme, &legend, *k, &language))
                .collect();
            // The tokens stay where the edits moved them; only their paints change. One
            // shared array: move it into the slot once and restyle the views' palettes.
            let tokens = doc
                .primary_view()
                .read(cx)
                .editor()
                .semantic_tokens()
                .to_vec();
            let mut tokens = Some(tokens);
            doc.for_each_view(cx, |v, cx| match tokens.take() {
                Some(t) => v.set_semantic_tokens(t, palette.clone(), cx),
                None => v.set_semantic_palette(palette.clone(), cx),
            });
        }
    }

    /// Forget document `id`'s tokens and unpaint them.
    pub(crate) fn semantic_tokens_clear(&mut self, id: DocId, cx: &mut Context<Self>) {
        if self.semantic_tokens.docs.remove(&id).is_none() {
            return;
        }
        if let Some(doc) = self.doc(id) {
            let mut cleared = false;
            doc.for_each_view(cx, |v, cx| {
                if !cleared {
                    cleared = true;
                    v.set_semantic_tokens(Vec::new(), Vec::new(), cx);
                } else {
                    v.set_semantic_palette(Vec::new(), cx);
                }
            });
        }
    }

    /// A document closed.
    pub(crate) fn semantic_tokens_closed(&mut self, id: DocId) {
        self.semantic_tokens.docs.remove(&id);
    }
}
