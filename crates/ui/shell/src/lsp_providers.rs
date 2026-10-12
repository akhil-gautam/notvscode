//! The `editorHas*Provider` keys and the goto commands from what a server offers: its
//! static capabilities (the `initialize` answer) and what it registered at run time with
//! `client/registerCapability` (`nv_lsp::dynamic`).
use crate::definition::GotoKind;
use crate::documents::DocId;
use crate::lsp::{PROVIDER_KEYS, provider_keys};
use crate::workbench::Workbench;
use nv_lsp::lsp::{ServerCapabilities, Uri};

/// The registration methods behind each of [`PROVIDER_KEYS`], in that order.
pub const PROVIDER_METHODS: [&[&str]; 13] = [
    &["textDocument/codeAction"],
    &["textDocument/completion"],
    &["textDocument/definition"],
    &["textDocument/formatting", "textDocument/rangeFormatting"],
    &["textDocument/rangeFormatting"],
    &["textDocument/implementation"],
    &["textDocument/references"],
    &["textDocument/rename"],
    &["textDocument/signatureHelp"],
    &["textDocument/declaration"],
    &["textDocument/typeDefinition"],
    &["textDocument/inlayHint"],
    &["textDocument/codeLens"],
];

/// [`provider_keys`] with every key also on when `registered(method)` holds for one of its
/// methods.
pub fn provider_keys_with(
    caps: Option<&ServerCapabilities>,
    registered: impl Fn(&str) -> bool,
) -> [(&'static str, bool); 13] {
    let mut keys = provider_keys(caps);
    debug_assert_eq!(keys.len(), PROVIDER_KEYS.len());
    for (key, methods) in keys.iter_mut().zip(PROVIDER_METHODS) {
        key.1 = key.1 || methods.iter().any(|m| registered(m));
    }
    keys
}

impl GotoKind {
    /// The method a server registers for this kind.
    pub(crate) fn method(self) -> &'static str {
        match self {
            GotoKind::Definition => "textDocument/definition",
            GotoKind::Declaration => "textDocument/declaration",
            GotoKind::TypeDefinition => "textDocument/typeDefinition",
            GotoKind::Implementation => "textDocument/implementation",
            GotoKind::References => "textDocument/references",
        }
    }
}

impl Workbench {
    /// The URI and language id the hub knows a document by.
    pub(crate) fn lsp_identity(&self, id: DocId) -> Option<(Uri, String)> {
        let lsp = self.lsp.as_ref()?;
        let doc = lsp.hub.document(lsp.open.get(&id)?)?;
        Some((doc.uri.clone(), doc.language.clone()))
    }

    /// Whether the document's server answers `method` there: statically or by registration.
    pub(crate) fn server_registered(&self, id: DocId, method: &str) -> bool {
        let (Some(server), Some((uri, language))) = (self.server_for(id), self.lsp_identity(id))
        else {
            return false;
        };
        server.server.has_registration(method, &uri, &language)
    }

    /// Whether the document's server can answer a `kind` request.
    pub(crate) fn goto_supported(&self, kind: GotoKind, id: DocId) -> bool {
        let Some(server) = self.server_for(id) else {
            return false;
        };
        kind.supported(server.capabilities) || self.server_registered(id, kind.method())
    }
}
