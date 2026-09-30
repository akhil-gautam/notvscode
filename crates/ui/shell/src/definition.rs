//! Go to Definition, Declaration, Type Definition and Implementations (F12, cmd+F12 and
//! cmd+click; VS Code `SymbolNavigationAction`): the server's first location opens, pinned,
//! with the cursor at its start; with none, the editor says so above the cursor. With cmd
//! held, the word under the pointer is underlined as a link when it has a definition.
use crate::{documents::DocId, documents::update_workbench, workbench::Workbench};
use futures::future::BoxFuture;
use gpui::{Context, Window};
use nv_lsp::lsp::{
    self, GotoDefinitionParams, GotoDefinitionResponse, ServerCapabilities, TextDocumentIdentifier,
    TextDocumentPositionParams,
    request::{GotoDeclaration, GotoDefinition, GotoImplementation, GotoTypeDefinition},
};
use nv_lsp::{LanguageServer, ReferencesModel, RequestError};
use std::ops::Range;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GotoKind {
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
}

type Reply = Result<Option<GotoDefinitionResponse>, RequestError>;

impl GotoKind {
    fn supported(self, c: &ServerCapabilities) -> bool {
        use lsp::{
            DeclarationCapability as Declaration, ImplementationProviderCapability as Impl, OneOf,
            TypeDefinitionProviderCapability as TypeDef,
        };
        match self {
            GotoKind::Definition => match &c.definition_provider {
                Some(OneOf::Left(b)) => *b,
                Some(OneOf::Right(_)) => true,
                None => false,
            },
            GotoKind::Declaration => match &c.declaration_provider {
                Some(Declaration::Simple(b)) => *b,
                Some(_) => true,
                None => false,
            },
            GotoKind::TypeDefinition => match &c.type_definition_provider {
                Some(TypeDef::Simple(b)) => *b,
                Some(_) => true,
                None => false,
            },
            GotoKind::Implementation => match &c.implementation_provider {
                Some(Impl::Simple(b)) => *b,
                Some(_) => true,
                None => false,
            },
        }
    }

    /// `_getNoResultFoundMessage`.
    fn no_result(self, word: Option<&str>) -> String {
        let (with, without) = match self {
            GotoKind::Definition => ("No definition found for '{0}'", "No definition found"),
            GotoKind::Declaration => ("No declaration found for '{0}'", "No declaration found"),
            GotoKind::TypeDefinition => (
                "No type definition found for '{0}'",
                "No type definition found",
            ),
            GotoKind::Implementation => (
                "No implementation found for '{0}'",
                "No implementation found",
            ),
        };
        match word {
            Some(w) => with.replace("{0}", w),
            None => without.to_string(),
        }
    }

    fn request(
        self,
        server: &LanguageServer,
        params: GotoDefinitionParams,
    ) -> BoxFuture<'static, Reply> {
        match self {
            GotoKind::Definition => Box::pin(server.request::<GotoDefinition>(params)),
            GotoKind::Declaration => Box::pin(server.request::<GotoDeclaration>(params)),
            GotoKind::TypeDefinition => Box::pin(server.request::<GotoTypeDefinition>(params)),
            GotoKind::Implementation => Box::pin(server.request::<GotoImplementation>(params)),
        }
    }
}

/// The word at `offset` (VS Code `getWordAtPosition`: containing it, or ending there).
pub(crate) fn word_at(editor: &nv_editor::Editor, offset: usize) -> Option<Range<usize>> {
    let rope = editor.rope();
    let row = rope.byte_to_line(offset);
    let start = rope.line_to_byte(row);
    let w = nv_editor::words::word_at(
        &rope.line_text(row),
        offset - start,
        &editor.options.word_separators,
    )?;
    Some(start + w.start..start + w.end)
}

/// What a location request was asked about; a reply for an editor whose text or cursor
/// has changed since is dropped (VS Code's `EditorStateCancellationTokenSource`).
#[derive(Clone, Debug)]
struct Origin {
    doc: DocId,
    offset: usize,
    version: u64,
    head: usize,
}

impl Workbench {
    /// The request for `kind` at `offset` in document `id`, if its server answers it.
    fn location_request(
        &self,
        kind: GotoKind,
        id: DocId,
        offset: usize,
        cx: &gpui::App,
    ) -> Option<(Origin, BoxFuture<'static, Reply>)> {
        let doc = self.doc(id).filter(|d| !d.loading)?;
        let path = doc.path.clone()?;
        let server = self.server_for(id)?;
        if !kind.supported(server.capabilities) {
            return None;
        }
        let editor = doc.view.read(cx).editor();
        let params = GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                position: nv_lsp::to_position(editor.rope(), offset),
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let origin = Origin {
            doc: id,
            offset,
            version: editor.version(),
            head: editor.selections().primary().head,
        };
        Some((origin, kind.request(server.server, params)))
    }

    fn origin_current(&self, origin: &Origin, cx: &gpui::App) -> bool {
        self.doc(origin.doc).is_some_and(|d| {
            let editor = d.view.read(cx).editor();
            editor.version() == origin.version && editor.selections().primary().head == origin.head
        })
    }

    /// `editor.action.revealDefinition` and its siblings, at the cursor.
    pub fn goto_location(&mut self, kind: GotoKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let id = doc.id;
        let head = doc.view.read(cx).editor().selections().primary().head;
        self.goto_location_at(kind, id, head, false, window, cx);
    }

    /// Go to `kind`'s location for `offset` in `id`; `mute` leaves out the no-result message
    /// (a cmd+click).
    fn goto_location_at(
        &mut self,
        kind: GotoKind,
        id: DocId,
        offset: usize,
        mute: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((origin, request)) = self.location_request(kind, id, offset, cx) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.on_locations(kind, origin, reply, mute, window, cx)
            })
            .await;
        })
        .detach();
    }

    fn on_locations(
        &mut self,
        kind: GotoKind,
        origin: Origin,
        reply: Reply,
        mute: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.origin_current(&origin, cx) {
            return;
        }
        let response = match reply {
            Ok(response) => response,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, ?kind, "location request failed");
                    self.show_error(err.to_string());
                    cx.notify();
                }
                return;
            }
        };
        let model = ReferencesModel::from_response(response);
        let Some(first) = model.first_reference().cloned() else {
            if !mute && let Some(doc) = self.doc(origin.doc) {
                let view = doc.view.clone();
                view.update(cx, |v, cx| {
                    let word = word_at(v.editor(), origin.offset)
                        .map(|w| v.editor().rope().slice(w).into_owned());
                    v.show_message(kind.no_result(word.as_deref()), origin.head, cx);
                });
            }
            return;
        };
        self.open_reference(&first.path, first.range, window, cx);
    }

    /// `_openReference`: the file, pinned, with the cursor at the range's start.
    pub(crate) fn open_reference(
        &mut self,
        path: &Path,
        range: lsp::Range,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = lsp::Range::new(range.start, range.start);
        self.reveal_lsp_range(path.to_path_buf(), start, true, window, cx);
    }

    /// With cmd held the pointer is over `offset` (or left the text): the word there is a
    /// link when it has a definition.
    pub(crate) fn link_hover(
        &mut self,
        id: DocId,
        offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link_request += 1;
        let Some(offset) = offset else { return };
        let Some(doc) = self.doc(id) else { return };
        let view = doc.view.clone();
        let word = word_at(view.read(cx).editor(), offset);
        let Some(word) = word else {
            view.update(cx, |v, cx| v.set_link(None, cx));
            return;
        };
        if view.read(cx).link() == Some(&word) {
            return;
        }
        let Some((origin, request)) = self.location_request(GotoKind::Definition, id, offset, cx)
        else {
            return;
        };
        let seq = self.link_request;
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                if wb.link_request != seq || !wb.origin_current(&origin, cx) {
                    return;
                }
                let response = reply.ok().flatten();
                // A link's `originSelectionRange` is what is underlined, else the word.
                let origin_range = match &response {
                    Some(GotoDefinitionResponse::Link(links)) => {
                        links.first().and_then(|l| l.origin_selection_range)
                    }
                    _ => None,
                };
                if ReferencesModel::from_response(response).is_empty() {
                    return;
                }
                let Some(doc) = wb.doc(origin.doc) else {
                    return;
                };
                doc.view.update(cx, |v, cx| {
                    let range = origin_range
                        .map(|r| nv_lsp::to_byte_range(v.editor().rope(), &r))
                        .unwrap_or(word);
                    v.set_link(Some(range), cx);
                });
            })
            .await;
        })
        .detach();
    }

    /// A cmd+click: Go to Definition there, without the no-result message.
    pub(crate) fn link_click(
        &mut self,
        id: DocId,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link_request += 1;
        if let Some(doc) = self.doc(id) {
            doc.view.update(cx, |v, cx| v.set_link(None, cx));
        }
        self.goto_location_at(GotoKind::Definition, id, offset, true, window, cx);
    }
}

pub(crate) fn register_definition_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    let commands = [
        (
            "editor.action.revealDefinition",
            "Go to Definition",
            GotoKind::Definition,
        ),
        (
            "editor.action.revealDeclaration",
            "Go to Declaration",
            GotoKind::Declaration,
        ),
        (
            "editor.action.goToTypeDefinition",
            "Go to Type Definition",
            GotoKind::TypeDefinition,
        ),
        (
            "editor.action.goToImplementation",
            "Go to Implementations",
            GotoKind::Implementation,
        ),
    ];
    for (id, title, kind) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.goto_location(kind, window, cx)
                })
            }),
        )
        .expect("unique");
    }
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("leaveEditorMessage"),
            title: "Leave Editor Message",
            category: None,
        },
        std::rc::Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                if let Some(view) = wb.active_view() {
                    view.update(cx, |v, cx| v.close_message(cx));
                }
            })
        }),
    )
    .expect("unique");
}
