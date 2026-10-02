//! Go to Definition, Declaration, Type Definition, Implementations and References (F12,
//! cmd+F12, shift+F12, cmd+click; VS Code `SymbolNavigationAction`): one location opens,
//! pinned, with the cursor at its start; several open the peek (`editor.gotoLocation.*`
//! defaults to `peek`), as the Peek commands always do; with none, the editor says so above
//! the cursor. When the only definition is the word itself, Go to References runs instead
//! (`alternativeDefinitionCommand`). With cmd held, the word under the pointer is underlined
//! as a link when it has a definition.
use crate::{documents::DocId, documents::update_workbench, workbench::Workbench};
use futures::future::BoxFuture;
use gpui::{Context, Window};
use nv_lsp::lsp::{
    self, GotoDefinitionParams, GotoDefinitionResponse, ReferenceContext, ReferenceParams,
    ServerCapabilities, TextDocumentIdentifier, TextDocumentPositionParams,
    request::{
        GotoDeclaration, GotoDefinition, GotoImplementation, GotoTypeDefinition, References,
    },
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
    References,
}

type Reply = Result<Option<GotoDefinitionResponse>, RequestError>;

impl GotoKind {
    pub(crate) fn supported(self, c: &ServerCapabilities) -> bool {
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
            GotoKind::References => match &c.references_provider {
                Some(OneOf::Left(b)) => *b,
                Some(OneOf::Right(_)) => true,
                None => false,
            },
        }
    }

    /// The peek's title (`ReferencesModel` title).
    fn title(self) -> &'static str {
        match self {
            GotoKind::Definition => "Definitions",
            GotoKind::Declaration => "Declarations",
            GotoKind::TypeDefinition => "Type Definitions",
            GotoKind::Implementation => "Implementations",
            GotoKind::References => "References",
        }
    }

    /// `editor.gotoLocation.alternative*Command`: what runs when the only location is the
    /// word itself (Go to References for definitions, declarations and type definitions).
    fn alternative(self) -> Option<GotoKind> {
        match self {
            GotoKind::Definition | GotoKind::Declaration | GotoKind::TypeDefinition => {
                Some(GotoKind::References)
            }
            GotoKind::Implementation | GotoKind::References => None,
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
            GotoKind::References => ("No references found for '{0}'", "No references found"),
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
            GotoKind::References => {
                // `getReferencesAtPosition(compact)`: two locations with the declaration and
                // one without means the one without. Only then is the second request sent.
                let position = params.text_document_position_params.clone();
                let again = server.request_later::<References>();
                let all = server.request::<References>(references_params(position.clone(), true));
                Box::pin(async move {
                    let all = all.await?;
                    let locations = match all {
                        Some(all) if all.len() == 2 => {
                            match again(references_params(position, false)).await {
                                Ok(Some(one)) if one.len() == 1 => one,
                                _ => all,
                            }
                        }
                        other => other.unwrap_or_default(),
                    };
                    Ok(Some(GotoDefinitionResponse::Array(locations)))
                })
            }
        }
    }
}

fn references_params(
    position: TextDocumentPositionParams,
    include_declaration: bool,
) -> ReferenceParams {
    ReferenceParams {
        text_document_position: position,
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
        context: ReferenceContext {
            include_declaration,
        },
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

/// How a location request's reply is shown.
#[derive(Clone, Copy, Debug, Default)]
struct Nav {
    /// Always in the peek (the Peek commands).
    peek: bool,
    /// No message without results (a cmd+click).
    mute: bool,
    /// This is the alternative command already (it does not run its own).
    alternative: bool,
}

/// What a location request was asked about; a reply for an editor whose text or cursor
/// has changed since is dropped (VS Code's `EditorStateCancellationTokenSource`).
#[derive(Clone, Debug)]
struct Origin {
    doc: DocId,
    path: std::path::PathBuf,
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
        let editor = doc.cursor_view().read(cx).editor();
        let params = GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                position: nv_lsp::to_position(&editor.rope(), offset),
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let origin = Origin {
            doc: id,
            path,
            offset,
            version: editor.version(),
            head: editor.selections().primary().head,
        };
        Some((origin, kind.request(server.server, params)))
    }

    fn origin_current(&self, origin: &Origin, cx: &gpui::App) -> bool {
        self.doc(origin.doc).is_some_and(|d| {
            let editor = d.cursor_view().read(cx).editor();
            editor.version() == origin.version && editor.selections().primary().head == origin.head
        })
    }

    /// `editor.action.revealDefinition` and its siblings, at the cursor.
    pub fn goto_location(&mut self, kind: GotoKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let id = doc.id;
        let head = doc
            .cursor_view()
            .read(cx)
            .editor()
            .selections()
            .primary()
            .head;
        self.goto_location_at(kind, id, head, Nav::default(), window, cx);
    }

    /// The Peek commands: the locations always open in the peek.
    pub fn peek_location(&mut self, kind: GotoKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let id = doc.id;
        let head = doc
            .cursor_view()
            .read(cx)
            .editor()
            .selections()
            .primary()
            .head;
        let nav = Nav {
            peek: true,
            ..Nav::default()
        };
        self.goto_location_at(kind, id, head, nav, window, cx);
    }

    /// Go to `kind`'s location for `offset` in `id`.
    fn goto_location_at(
        &mut self,
        kind: GotoKind,
        id: DocId,
        offset: usize,
        nav: Nav,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((origin, request)) = self.location_request(kind, id, offset, cx) else {
            // No provider (the server is starting, or has none): VS Code disables the
            // command, so it does nothing and says nothing.
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.on_locations(kind, origin, reply, nav, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// The editor's "No definition found" message for the word at `offset`.
    fn show_no_result(&self, kind: GotoKind, id: DocId, offset: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        view.update(cx, |v, cx| {
            let word = word_at(v.editor(), offset).map(|w| v.editor().rope().slice(w).into_owned());
            let head = v.editor().selections().primary().head;
            v.show_message(kind.no_result(word.as_deref()), head, cx);
        });
    }

    fn on_locations(
        &mut self,
        kind: GotoKind,
        origin: Origin,
        reply: Reply,
        nav: Nav,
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
            if !nav.mute {
                self.show_no_result(kind, origin.doc, origin.offset, cx);
            }
            return;
        };
        let position = self
            .doc(origin.doc)
            .map(|d| nv_lsp::to_position(&d.cursor_view().read(cx).editor().rope(), origin.head));
        let at_origin = position.is_some_and(|p| model.reference_at(&origin.path, p).is_some());
        if model.references.len() == 1
            && at_origin
            && !nav.alternative
            && let Some(alternative) = kind.alternative()
        {
            // The registered Go to References action: no peek, nothing muted.
            let nav = Nav {
                alternative: true,
                ..Nav::default()
            };
            self.goto_location_at(alternative, origin.doc, origin.offset, nav, window, cx);
            return;
        }
        if nav.peek || model.references.len() > 1 {
            let head = origin.head;
            self.peek_locations(origin.doc, head..head, model, kind.title(), window, cx);
            return;
        }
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
        let Some(offset) = offset else {
            self.link_request += 1;
            self.link_task = None;
            self.link_word = None;
            return;
        };
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let word = word_at(view.read(cx).editor(), offset);
        let Some(word) = word else {
            self.link_request += 1;
            self.link_task = None;
            self.link_word = None;
            view.update(cx, |v, cx| v.set_link(None, cx));
            return;
        };
        // VS Code asks once per word under the pointer (`currentWordAtPosition`, which holds
        // the word's text), whatever the answer was.
        let text = view
            .read(cx)
            .editor()
            .rope()
            .slice(word.clone())
            .into_owned();
        if self
            .link_word
            .as_ref()
            .is_some_and(|(d, w, t)| (*d, w, t) == (id, &word, &text))
        {
            return;
        }
        self.link_request += 1;
        self.link_task = None;
        self.link_word = Some((id, word.clone(), text));
        // No answer for the new word, from whatever cause, removes the old word's link.
        let Some((origin, request)) = self.location_request(GotoKind::Definition, id, offset, cx)
        else {
            view.update(cx, |v, cx| v.set_link(None, cx));
            return;
        };
        let seq = self.link_request;
        self.link_task = Some(cx.spawn_in(window, async move |this, cx| {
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
                let Some(doc) = wb.doc(origin.doc) else {
                    return;
                };
                let none = ReferencesModel::from_response(response).is_empty();
                doc.cursor_view().update(cx, |v, cx| {
                    if none {
                        v.set_link(None, cx);
                        return;
                    }
                    let range = origin_range
                        .map(|r| nv_lsp::to_byte_range(&v.editor().rope(), &r))
                        .unwrap_or(word);
                    v.set_link(Some(range), cx);
                });
            })
            .await;
        }));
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
        self.link_task = None;
        self.link_word = None;
        if let Some(doc) = self.doc(id) {
            doc.cursor_view().update(cx, |v, cx| v.set_link(None, cx));
        }
        let nav = Nav {
            mute: true,
            ..Nav::default()
        };
        self.goto_location_at(GotoKind::Definition, id, offset, nav, window, cx);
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
            false,
        ),
        (
            "editor.action.peekDefinition",
            "Peek Definition",
            GotoKind::Definition,
            true,
        ),
        (
            "editor.action.revealDeclaration",
            "Go to Declaration",
            GotoKind::Declaration,
            false,
        ),
        (
            "editor.action.peekDeclaration",
            "Peek Declaration",
            GotoKind::Declaration,
            true,
        ),
        (
            "editor.action.goToTypeDefinition",
            "Go to Type Definition",
            GotoKind::TypeDefinition,
            false,
        ),
        (
            "editor.action.peekTypeDefinition",
            "Peek Type Definition",
            GotoKind::TypeDefinition,
            true,
        ),
        (
            "editor.action.goToImplementation",
            "Go to Implementations",
            GotoKind::Implementation,
            false,
        ),
        (
            "editor.action.peekImplementation",
            "Peek Implementations",
            GotoKind::Implementation,
            true,
        ),
        (
            "editor.action.goToReferences",
            "Go to References",
            GotoKind::References,
            false,
        ),
        (
            "editor.action.referenceSearch.trigger",
            "Peek References",
            GotoKind::References,
            true,
        ),
    ];
    for (id, title, kind, peek) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    if peek {
                        wb.peek_location(kind, window, cx)
                    } else {
                        wb.goto_location(kind, window, cx)
                    }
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
