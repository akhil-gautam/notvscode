//! `textDocument/documentSymbol`: the server's reply as the symbol tree the syntax outline
//! already builds ([`nv_syntax::Symbol`]), for the Outline view and the breadcrumbs. Ranges
//! are byte offsets of the text (like the syntax outline's).
use lsp_types::{
    DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse, SymbolInformation, SymbolTag,
    TextDocumentIdentifier, Uri,
};
use nv_syntax::{Symbol, SymbolKind};
use nv_text::Rope;
use std::ops::Range;

pub fn request_params(uri: Uri) -> DocumentSymbolParams {
    DocumentSymbolParams {
        text_document: TextDocumentIdentifier { uri },
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    }
}

/// [`symbols_from_response`] for the request's result, where `null` is no symbols.
pub fn symbols_from_result(resp: Option<DocumentSymbolResponse>, text: &Rope) -> Vec<Symbol> {
    resp.map_or_else(Vec::new, |r| symbols_from_response(r, text))
}

/// `DocumentSymbol[]` (nested) or `SymbolInformation[]` (flat, nested by containment of
/// ranges). A range that does not fit the text is clamped; a symbol with an empty name is
/// dropped (its children move up a level); the deprecated tag (or the legacy flag) sets
/// `deprecated`; a kind this client does not know is a property (vscode-languageclient's
/// `asSymbolKind`).
pub fn symbols_from_response(resp: DocumentSymbolResponse, text: &Rope) -> Vec<Symbol> {
    match resp {
        DocumentSymbolResponse::Nested(list) => nested(&list, text),
        DocumentSymbolResponse::Flat(list) => flat(&list, text),
    }
}

fn kind(k: lsp_types::SymbolKind) -> SymbolKind {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_u64())
        .and_then(|n| SymbolKind::from_lsp(u32::try_from(n).ok()?))
        .unwrap_or(SymbolKind::Property)
}

fn deprecated(tags: &Option<Vec<SymbolTag>>, legacy: Option<bool>) -> bool {
    legacy == Some(true)
        || tags
            .as_ref()
            .is_some_and(|t| t.contains(&SymbolTag::DEPRECATED))
}

fn nested(list: &[DocumentSymbol], text: &Rope) -> Vec<Symbol> {
    let mut out = Vec::new();
    for s in list {
        #[allow(deprecated)]
        let legacy = s.deprecated;
        let children = nested(s.children.as_deref().unwrap_or(&[]), text);
        if s.name.trim().is_empty() {
            out.extend(children);
            continue;
        }
        let range = crate::to_byte_range(text, &s.range);
        let mut selection = crate::to_byte_range(text, &s.selection_range);
        // The name lies inside the declaration.
        selection.start = selection.start.clamp(range.start, range.end);
        selection.end = selection.end.clamp(selection.start, range.end);
        out.push(Symbol {
            name: s.name.clone(),
            detail: s.detail.clone().filter(|d| !d.is_empty()),
            kind: kind(s.kind),
            range,
            selection_range: selection,
            children,
            deprecated: deprecated(&s.tags, legacy),
        });
    }
    out
}

/// Flat symbols nest by the containment of their ranges: in start order (a larger range
/// first when they start together) each symbol joins the innermost open symbol that holds it.
fn flat(list: &[SymbolInformation], text: &Rope) -> Vec<Symbol> {
    struct Item {
        range: Range<usize>,
        symbol: Symbol,
    }
    let mut items: Vec<Item> = list
        .iter()
        .filter(|s| !s.name.trim().is_empty())
        .map(|s| {
            #[allow(deprecated)]
            let legacy = s.deprecated;
            let range = crate::to_byte_range(text, &s.location.range);
            Item {
                symbol: Symbol {
                    name: s.name.clone(),
                    detail: None,
                    kind: kind(s.kind),
                    selection_range: range.clone(),
                    range: range.clone(),
                    children: Vec::new(),
                    deprecated: deprecated(&s.tags, legacy),
                },
                range,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    // The open symbols, outermost first; a finished one moves into its parent.
    let mut stack: Vec<Item> = Vec::new();
    let mut roots: Vec<Symbol> = Vec::new();
    fn close(stack: &mut Vec<Item>, roots: &mut Vec<Symbol>) {
        if let Some(done) = stack.pop() {
            match stack.last_mut() {
                Some(parent) => parent.symbol.children.push(done.symbol),
                None => roots.push(done.symbol),
            }
        }
    }
    for item in items {
        while stack.last().is_some_and(|top| {
            // `containsRange(parent, child) && !equalsRange(parent, child)`.
            !(top.range.start <= item.range.start
                && item.range.end <= top.range.end
                && top.range != item.range)
        }) {
            close(&mut stack, &mut roots);
        }
        stack.push(item);
    }
    while !stack.is_empty() {
        close(&mut stack, &mut roots);
    }
    roots
}
