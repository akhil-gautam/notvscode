//! The `editorHas*Provider` keys and the goto commands from what a server offers: its
//! static capabilities (the `initialize` answer) and what it registered at run time with
//! `client/registerCapability` (`nv_lsp::dynamic`).
use crate::definition::GotoKind;
use crate::documents::DocId;
use crate::lsp::{one_of, provider_keys};
use crate::workbench::Workbench;
use nv_lsp::lsp::{
    CodeActionProviderCapability as CodeAction, DeclarationCapability as Declaration,
    ImplementationProviderCapability as Implementation, ServerCapabilities,
    TypeDefinitionProviderCapability as TypeDefinition, Uri,
};

/// One `editorHas*Provider` key: whether a server's static capabilities (the `initialize`
/// answer) turn it on, and the registration methods that turn it on at run time.
pub struct Provider {
    pub key: &'static str,
    pub methods: &'static [&'static str],
    pub has: fn(&ServerCapabilities) -> bool,
}

/// Every `editorHas*Provider` key with what turns it on: one table, so a key cannot pair
/// with another key's methods (final review R-9).
pub const PROVIDERS: [Provider; 13] = [
    Provider {
        key: "editorHasCodeActionsProvider",
        methods: &["textDocument/codeAction"],
        has: |c| match &c.code_action_provider {
            Some(CodeAction::Simple(b)) => *b,
            Some(CodeAction::Options(_)) => true,
            None => false,
        },
    },
    Provider {
        key: "editorHasCompletionItemProvider",
        methods: &["textDocument/completion"],
        has: |c| c.completion_provider.is_some(),
    },
    Provider {
        key: "editorHasDefinitionProvider",
        methods: &["textDocument/definition"],
        has: |c| one_of(&c.definition_provider),
    },
    // VS Code: a document or a range formatter formats the document.
    Provider {
        key: "editorHasDocumentFormattingProvider",
        methods: &["textDocument/formatting", "textDocument/rangeFormatting"],
        has: |c| {
            one_of(&c.document_formatting_provider) || one_of(&c.document_range_formatting_provider)
        },
    },
    Provider {
        key: "editorHasDocumentSelectionFormattingProvider",
        methods: &["textDocument/rangeFormatting"],
        has: |c| one_of(&c.document_range_formatting_provider),
    },
    Provider {
        key: "editorHasImplementationProvider",
        methods: &["textDocument/implementation"],
        has: |c| match &c.implementation_provider {
            Some(Implementation::Simple(b)) => *b,
            Some(_) => true,
            None => false,
        },
    },
    Provider {
        key: "editorHasReferenceProvider",
        methods: &["textDocument/references"],
        has: |c| one_of(&c.references_provider),
    },
    Provider {
        key: "editorHasRenameProvider",
        methods: &["textDocument/rename"],
        has: |c| one_of(&c.rename_provider),
    },
    Provider {
        key: "editorHasSignatureHelpProvider",
        methods: &["textDocument/signatureHelp"],
        has: |c| c.signature_help_provider.is_some(),
    },
    Provider {
        key: "editorHasDeclarationProvider",
        methods: &["textDocument/declaration"],
        has: |c| match &c.declaration_provider {
            Some(Declaration::Simple(b)) => *b,
            Some(_) => true,
            None => false,
        },
    },
    Provider {
        key: "editorHasTypeDefinitionProvider",
        methods: &["textDocument/typeDefinition"],
        has: |c| match &c.type_definition_provider {
            Some(TypeDefinition::Simple(b)) => *b,
            Some(_) => true,
            None => false,
        },
    },
    Provider {
        key: "editorHasInlayHintsProvider",
        methods: &["textDocument/inlayHint"],
        has: crate::inlay_hints::provider_in,
    },
    Provider {
        key: "editorHasCodeLensProvider",
        methods: &["textDocument/codeLens"],
        has: |c| c.code_lens_provider.is_some(),
    },
];

/// [`provider_keys`] with every key also on when `registered(method)` holds for one of its
/// methods.
pub fn provider_keys_with(
    caps: Option<&ServerCapabilities>,
    registered: impl Fn(&str) -> bool,
) -> [(&'static str, bool); 13] {
    let mut keys = provider_keys(caps);
    for (key, p) in keys.iter_mut().zip(&PROVIDERS) {
        key.1 = key.1 || p.methods.iter().any(|m| registered(m));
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
