//! Go to Symbol in Workspace (VS Code `SymbolsQuickAccessProvider`, `#` in quick access,
//! Cmd+T). 200ms after typing pauses, every ready server with a `workspaceSymbolProvider`
//! is asked `workspace/symbol` for the first word; the answers are scored on the symbol
//! names (the other words on `container • path`), sorted by score, name and kind, and
//! accepting one opens its file with the cursor at the symbol's start.
use crate::{
    folder,
    quick_input::{QuickKind, byte_ranges},
    quick_open::{AccessMode, AccessRow},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{Context, WeakEntity};
use nv_icons::Icon;
use nv_lsp::lsp::{
    self, OneOf, SymbolTag, WorkspaceSymbolParams, WorkspaceSymbolResponse,
    request::{WorkspaceSymbolRequest, WorkspaceSymbolResolve},
};
use nv_palette::{Glyph, QuickPickItem};
use nv_syntax::SymbolKind;
use nv_workspace::fuzzy;
use std::{
    cmp::Ordering,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

/// `noSymbolResults`.
pub const NO_WORKSPACE_SYMBOLS: &str = "No matching workspace symbols";

/// `TYPING_SEARCH_DELAY`: the servers are asked once typing pauses this long.
const TYPING_DELAY: Duration = Duration::from_millis(200);

/// A symbol a server found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub kind: SymbolKind,
    pub container: Option<String>,
    pub path: PathBuf,
    /// `None` for a `WorkspaceLocation` (a file without a range).
    pub range: Option<lsp::Range>,
    pub deprecated: bool,
    /// The server and its symbol, to ask `workspaceSymbol/resolve` for the range.
    pub resolve: Option<(nv_lsp::ServerId, Box<lsp::WorkspaceSymbol>)>,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub found: Found,
    pub score: Option<u32>,
    pub label_highlights: Vec<Range<usize>>,
    /// `container • path`, or the path.
    pub description: String,
    pub description_highlights: Vec<Range<usize>>,
}

/// The word the servers are asked for: the first of several, else the whole query.
pub fn server_query(query: &str) -> String {
    let query = query.trim();
    let prepared = fuzzy::prepare_query(query);
    if prepared.values.len() > 1 {
        query
            .split(' ')
            .find(|w| !w.is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        query.to_string()
    }
}

/// `doGetSymbolPicks` and `compareSymbols`: score, filter and sort what the servers found.
/// `path_label` is a file's description (relative to the folder).
pub fn rank(found: Vec<Found>, query: &str, path_label: impl Fn(&Path) -> String) -> Vec<Pick> {
    let query = query.trim();
    let prepared = fuzzy::prepare_query(query);
    let several = prepared.values.len() > 1;
    let symbol_piece = if several {
        prepared.values[0].clone()
    } else {
        prepared.piece.clone()
    };
    let container_pieces = if several {
        &prepared.values[1..]
    } else {
        &[][..]
    };
    let mut picks = Vec::new();
    for found in found {
        let mut score = None;
        let mut label_highlights = Vec::new();
        let mut skip_container = false;
        if !symbol_piece.normalized.is_empty() {
            // The whole query may match the name ("change log"): then the container
            // query is not applied.
            if several && let Some((s, hl)) = fuzzy::score_label(&found.name, &prepared.piece) {
                score = Some(s);
                label_highlights = hl;
                skip_container = true;
            }
            if score.is_none() {
                let Some((s, hl)) = fuzzy::score_label(&found.name, &symbol_piece) else {
                    continue;
                };
                score = Some(s);
                label_highlights = hl;
            }
        }
        let path = path_label(&found.path);
        let description = match &found.container {
            Some(c) if !c.is_empty() => format!("{c} \u{2022} {path}"),
            _ => path,
        };
        let mut description_highlights = Vec::new();
        if !skip_container && !container_pieces.is_empty() {
            let mut total = 0;
            let mut matched = true;
            for piece in container_pieces {
                match fuzzy::score_label(&description, piece) {
                    Some((s, hl)) => {
                        total += s;
                        description_highlights.extend(hl);
                    }
                    None => {
                        matched = false;
                        break;
                    }
                }
            }
            if !matched {
                continue;
            }
            score = score.map(|s| s + total);
        }
        let (label_highlights, description_highlights) = if found.deprecated {
            (Vec::new(), Vec::new())
        } else {
            (
                byte_ranges(&found.name, &label_highlights),
                byte_ranges(&description, &description_highlights),
            )
        };
        picks.push(Pick {
            found,
            score,
            label_highlights,
            description,
            description_highlights,
        });
    }
    picks.sort_by(compare);
    picks
}

fn compare(a: &Pick, b: &Pick) -> Ordering {
    if let (Some(x), Some(y)) = (a.score, b.score)
        && x != y
    {
        return y.cmp(&x);
    }
    a.found
        .name
        .to_lowercase()
        .cmp(&b.found.name.to_lowercase())
        .then_with(|| a.found.kind.codicon().cmp(b.found.kind.codicon()))
}

/// LSP's symbol kinds by value (1 first); its numbers are private.
const LSP_KINDS: [lsp::SymbolKind; 26] = {
    use lsp::SymbolKind as K;
    [
        K::FILE,
        K::MODULE,
        K::NAMESPACE,
        K::PACKAGE,
        K::CLASS,
        K::METHOD,
        K::PROPERTY,
        K::FIELD,
        K::CONSTRUCTOR,
        K::ENUM,
        K::INTERFACE,
        K::FUNCTION,
        K::VARIABLE,
        K::CONSTANT,
        K::STRING,
        K::NUMBER,
        K::BOOLEAN,
        K::ARRAY,
        K::OBJECT,
        K::KEY,
        K::NULL,
        K::ENUM_MEMBER,
        K::STRUCT,
        K::EVENT,
        K::OPERATOR,
        K::TYPE_PARAMETER,
    ]
};

fn found_of(response: WorkspaceSymbolResponse, server: nv_lsp::ServerId) -> Vec<Found> {
    let kind = |k: lsp::SymbolKind| {
        LSP_KINDS
            .iter()
            .position(|l| *l == k)
            .and_then(|i| SymbolKind::from_lsp(i as u32 + 1))
            .unwrap_or(SymbolKind::Property)
    };
    let deprecated = |tags: &Option<Vec<SymbolTag>>| {
        tags.as_ref()
            .is_some_and(|t| t.contains(&SymbolTag::DEPRECATED))
    };
    match response {
        WorkspaceSymbolResponse::Flat(symbols) => symbols
            .into_iter()
            .filter_map(|s| {
                #[allow(deprecated)]
                let old_deprecated = s.deprecated == Some(true);
                Some(Found {
                    path: nv_lsp::uri_to_path(&s.location.uri)?,
                    range: Some(s.location.range),
                    deprecated: old_deprecated || deprecated(&s.tags),
                    kind: kind(s.kind),
                    container: s.container_name,
                    name: s.name,
                    resolve: None,
                })
            })
            .collect(),
        WorkspaceSymbolResponse::Nested(symbols) => symbols
            .into_iter()
            .filter_map(|s| {
                let (uri, range) = match &s.location {
                    OneOf::Left(l) => (l.uri.clone(), Some(l.range)),
                    OneOf::Right(w) => (w.uri.clone(), None),
                };
                Some(Found {
                    path: nv_lsp::uri_to_path(&uri)?,
                    range,
                    deprecated: deprecated(&s.tags),
                    kind: kind(s.kind),
                    container: s.container_name.clone(),
                    name: s.name.clone(),
                    resolve: range.is_none().then(|| (server, Box::new(s))),
                })
            })
            .collect(),
    }
}

#[derive(Default)]
pub(crate) struct WorkspaceSymbolState {
    /// Numbers the searches: an older one's answer does nothing.
    epoch: u64,
    /// The last answer's rows, shown until the next one arrives.
    items: Vec<QuickPickItem>,
    rows: Vec<AccessRow>,
    /// The search in flight: dropping it cancels its requests at the servers.
    task: Option<gpui::Task<()>>,
    /// The resolve of an accepted range-less symbol.
    resolving: Option<gpui::Task<()>>,
}

impl Workbench {
    /// The `#` provider's rows for `query`: the last answer's while the servers are asked.
    /// Coming from another provider starts from an empty list.
    pub(crate) fn workspace_symbol_items(
        &mut self,
        query: &str,
        switched: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
        if switched {
            self.workspace_symbols.items.clear();
            self.workspace_symbols.rows.clear();
        }
        self.workspace_symbols_search(query.to_string(), cx);
        let s = &self.workspace_symbols;
        let active = (!s.items.is_empty()).then_some(0);
        (s.items.clone(), s.rows.clone(), active)
    }

    fn workspace_symbols_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.workspace_symbols.epoch += 1;
        let epoch = self.workspace_symbols.epoch;
        let window = self.window;
        self.workspace_symbols.task =
            Some(cx.spawn(async move |this: WeakEntity<Workbench>, cx| {
                cx.background_executor().timer(TYPING_DELAY).await;
                let Some(Some(requests)) =
                    crate::documents::update_workbench_app(&this, window, cx, |wb, _| {
                        (wb.workspace_symbols.epoch == epoch)
                            .then(|| wb.workspace_symbol_requests(&query))
                    })
                    .await
                else {
                    return;
                };
                let mut found = Vec::new();
                for (server, reply) in futures::future::join_all(requests).await {
                    match reply {
                        Ok(Some(response)) => found.extend(found_of(response, server)),
                        Ok(None) => {}
                        Err(err) => {
                            if !err.is_cancelled() {
                                tracing::warn!(%err, "workspace symbols failed");
                            }
                        }
                    }
                }
                crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                    wb.workspace_symbols_show(epoch, found, &query, cx)
                })
                .await;
            }));
    }

    /// The picker closed: its search, if still out, is cancelled.
    pub(crate) fn workspace_symbols_closed(&mut self) {
        self.workspace_symbols.epoch += 1;
        self.workspace_symbols.task = None;
    }

    /// Open a symbol the server found without a range, at the range
    /// `workspaceSymbol/resolve` gives it (else at the top of its file).
    pub(crate) fn workspace_symbol_open(
        &mut self,
        path: PathBuf,
        server: nv_lsp::ServerId,
        symbol: lsp::WorkspaceSymbol,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let request = self.lsp.as_ref().and_then(|l| {
            l.hub
                .servers()
                .into_iter()
                .find(|s| s.server.id() == server)
                .filter(|s| {
                    matches!(
                        &s.capabilities.workspace_symbol_provider,
                        Some(OneOf::Right(o)) if o.resolve_provider == Some(true)
                    )
                })
                .map(|s| s.server.request::<WorkspaceSymbolResolve>(symbol))
        });
        let Some(request) = request else {
            self.open_path(path, window, cx);
            return;
        };
        self.workspace_symbols.resolving = Some(cx.spawn_in(window, async move |this, cx| {
            let range = match request.await {
                Ok(resolved) => match resolved.location {
                    OneOf::Left(l) => Some(l.range),
                    OneOf::Right(_) => None,
                },
                Err(err) => {
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "workspace symbol resolve failed");
                    }
                    None
                }
            };
            crate::documents::update_workbench(&this, cx, |wb, window, cx| match range {
                // `Range.collapseToStart`.
                Some(r) => {
                    let at = lsp::Range::new(r.start, r.start);
                    wb.reveal_lsp_range(path, at, true, window, cx);
                }
                None => wb.open_path(path, window, cx),
            })
            .await;
        }));
    }

    /// `workspace/symbol` to every ready server that has a provider.
    fn workspace_symbol_requests(
        &self,
        query: &str,
    ) -> Vec<
        impl std::future::Future<
            Output = (
                nv_lsp::ServerId,
                Result<Option<WorkspaceSymbolResponse>, nv_lsp::RequestError>,
            ),
        > + use<>,
    > {
        let Some(lsp) = &self.lsp else {
            return Vec::new();
        };
        let query = server_query(query);
        lsp.hub
            .servers()
            .into_iter()
            .filter(|s| {
                s.capabilities
                    .workspace_symbol_provider
                    .as_ref()
                    .is_some_and(|p| !matches!(p, OneOf::Left(false)))
            })
            .map(|s| {
                let id = s.server.id();
                let request = s
                    .server
                    .request::<WorkspaceSymbolRequest>(WorkspaceSymbolParams {
                        query: query.clone(),
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                    });
                async move { (id, request.await) }
            })
            .collect()
    }

    fn workspace_symbols_show(
        &mut self,
        epoch: u64,
        found: Vec<Found>,
        query: &str,
        cx: &mut Context<Self>,
    ) {
        if self.workspace_symbols.epoch != epoch {
            return;
        }
        let Some(q) = &self.quick else { return };
        let picker = q.picker.clone();
        if !matches!(&q.kind, QuickKind::Access(a) if a.mode == AccessMode::WorkspaceSymbols) {
            return;
        }
        let folder = self.folder.clone();
        let label = |path: &Path| match folder.as_ref().and_then(|f| path.strip_prefix(f).ok()) {
            Some(rel) => rel.display().to_string(),
            None => folder::tildify(path),
        };
        let theme = cx.global::<crate::globals::ThemeGlobal>().0.clone();
        let picks = rank(found, query, label);
        let mut items = Vec::new();
        let mut rows = Vec::new();
        for p in picks {
            let icon = Icon::by_name(p.found.kind.codicon()).map(|i| Glyph {
                font_family: nv_icons::FONT_FAMILY.into(),
                character: i.glyph(),
                size: 16.,
                color: Some(color(&theme, p.found.kind.color_key())),
                keeps_color: false,
            });
            items.push(QuickPickItem {
                label: p.found.name.clone(),
                label_highlights: p.label_highlights,
                description: Some(p.description),
                description_highlights: p.description_highlights,
                icon,
                strikethrough: p.found.deprecated,
                ..QuickPickItem::default()
            });
            rows.push(AccessRow::Symbol {
                path: p.found.path,
                range: p.found.range,
                resolve: p.found.resolve,
            });
        }
        if items.is_empty() {
            items.push(QuickPickItem::new(NO_WORKSPACE_SYMBOLS));
            rows.push(AccessRow::None);
        }
        self.workspace_symbols.items = items.clone();
        self.workspace_symbols.rows = rows.clone();
        if let Some(QuickKind::Access(a)) = self.quick.as_mut().map(|q| &mut q.kind) {
            a.rows = rows;
        }
        picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
    }
}
