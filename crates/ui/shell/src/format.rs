//! Format Document (shift+alt+F), Format Selection (cmd+K cmd+F) and `editor.formatOnSave`
//! through the document's server. A document formatter formats the document, else a range
//! formatter over all of it; Format Selection asks for each selection (an empty one is its
//! line). The edits apply as one undo step, made minimal first so the cursor keeps its
//! place; a reply for text (or, from a command, a cursor) that changed since is dropped.
use crate::{documents::DocId, documents::update_workbench, workbench::Workbench};
use futures::future::{BoxFuture, Either};
use gpui::{Context, PromptLevel, Window};
use nv_lsp::RequestError;
use nv_lsp::lsp::{
    self, DocumentFormattingParams, DocumentRangeFormattingParams, FormattingOptions, OneOf,
    TextDocumentIdentifier, TextEdit,
    request::{Formatting, RangeFormatting},
};
use std::time::Duration;

/// How long a save waits for the formatter before it writes the text as it is
/// (`files.participants.timeout`, 60000 ms in VS Code).
pub const FORMAT_ON_SAVE_TIMEOUT: Duration = Duration::from_secs(60);

type Edits = Result<Vec<TextEdit>, RequestError>;

/// What a formatting reply was asked about: it applies only to that text (and cursor).
#[derive(Clone, Copy, Debug)]
struct FormatOrigin {
    doc: DocId,
    version: u64,
    head: Option<usize>,
}

fn enabled<T>(p: &Option<OneOf<bool, T>>) -> bool {
    match p {
        Some(OneOf::Left(b)) => *b,
        Some(OneOf::Right(_)) => true,
        None => false,
    }
}

impl Workbench {
    /// The formatting request for document `id`: the whole of it (`ranges` none), or each
    /// of `ranges`. None without a server that formats it.
    fn format_request(
        &self,
        id: DocId,
        ranges: Option<Vec<lsp::Range>>,
        cx: &gpui::App,
    ) -> Option<(u64, BoxFuture<'static, Edits>)> {
        let doc = self.doc(id).filter(|d| !d.loading)?;
        let path = doc.path.clone()?;
        let server = self.server_for(id)?;
        let caps = server.capabilities;
        let editor = doc.primary_view().read(cx).editor();
        let text_document = TextDocumentIdentifier {
            uri: nv_lsp::path_to_uri(&path),
        };
        let options = FormattingOptions {
            tab_size: editor.options.tab_size,
            insert_spaces: editor.options.insert_spaces,
            ..Default::default()
        };
        let range_request = |range: lsp::Range| {
            server
                .server
                .request::<RangeFormatting>(DocumentRangeFormattingParams {
                    text_document: text_document.clone(),
                    range,
                    options: options.clone(),
                    work_done_progress_params: Default::default(),
                })
        };
        let whole = lsp::Range::new(
            lsp::Position::new(0, 0),
            nv_lsp::to_position(&editor.rope(), editor.rope().len_bytes()),
        );
        let request: BoxFuture<'static, Edits> = match ranges {
            None if enabled(&caps.document_formatting_provider) => {
                let r = server
                    .server
                    .request::<Formatting>(DocumentFormattingParams {
                        text_document: text_document.clone(),
                        options: options.clone(),
                        work_done_progress_params: Default::default(),
                    });
                Box::pin(async move { r.await.map(Option::unwrap_or_default) })
            }
            None if enabled(&caps.document_range_formatting_provider) => {
                let r = range_request(whole);
                Box::pin(async move { r.await.map(Option::unwrap_or_default) })
            }
            Some(ranges) if enabled(&caps.document_range_formatting_provider) => {
                let requests: Vec<_> = ranges.into_iter().map(range_request).collect();
                let rope = editor.rope().clone();
                Box::pin(async move {
                    let mut per_range = Vec::new();
                    for r in requests {
                        per_range.push(r.await?.unwrap_or_default());
                    }
                    // Edits of one range that touch another's: VS Code applies none.
                    if nv_lsp::format::edits_intersect(&rope, &per_range) {
                        tracing::warn!("range formatting returned overlapping edits");
                        return Ok(Vec::new());
                    }
                    Ok(per_range.into_iter().flatten().collect())
                })
            }
            _ => return None,
        };
        Some((editor.version(), request))
    }

    /// `editor.action.formatDocument`; without a formatter, `formatDocument.none`.
    pub fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.format_active(false, window, cx) {
            self.format_document_none(window, cx);
        }
    }

    /// `editor.action.formatSelection`.
    pub fn format_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.format_active(true, window, cx);
    }

    /// Whether a formatter was asked.
    fn format_active(
        &mut self,
        selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(doc) = self.active_document() else {
            return true;
        };
        let id = doc.id;
        let editor = doc.cursor_view().read(cx).editor();
        let head = editor.selections().primary().head;
        let ranges = selection.then(|| {
            let selections: Vec<_> = editor
                .selections()
                .ranges()
                .iter()
                .map(|s| s.range())
                .collect();
            nv_lsp::format::selection_ranges(&editor.rope(), &selections)
        });
        let Some((version, request)) = self.format_request(id, ranges, cx) else {
            return false;
        };
        let origin = FormatOrigin {
            doc: id,
            version,
            head: Some(head),
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.apply_format(origin, reply, cx);
            })
            .await;
        })
        .detach();
        true
    }

    /// `FormattingEdit.execute`: the edits, minimal, between undo stops.
    fn apply_format(&mut self, origin: FormatOrigin, reply: Edits, cx: &mut Context<Self>) {
        let edits = match reply {
            Ok(edits) => edits,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "formatting failed");
                    self.show_error(err.to_string());
                    cx.notify();
                }
                return;
            }
        };
        let Some(doc) = self.doc(origin.doc) else {
            return;
        };
        let view = doc.primary_view().clone();
        view.update(cx, |v, cx| {
            let editor = v.editor();
            if editor.version() != origin.version
                || origin
                    .head
                    .is_some_and(|h| editor.selections().primary().head != h)
            {
                return;
            }
            let edits = nv_lsp::format::minimal_edits(
                &editor.rope(),
                nv_lsp::text_edits(&editor.rope(), &edits),
            );
            if edits.is_empty() {
                return;
            }
            v.update_editor(cx, |e| {
                e.push_undo_stop();
                if let Err(err) = e.apply_edits(&edits) {
                    tracing::warn!(%err, "formatting edits not applied");
                }
                e.push_undo_stop();
            });
        });
    }

    /// A shorter wait than [`FORMAT_ON_SAVE_TIMEOUT`], for tests.
    #[doc(hidden)]
    pub fn set_format_on_save_timeout(&mut self, limit: Duration) {
        self.format_on_save_timeout = limit;
    }

    /// `editor.action.formatDocument.none`: no formatter for the active editor's language.
    pub fn format_document_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        // VS Code waits for the provider: the message is for a language that has none.
        if self.server_starting(doc.id) {
            let id = doc.id;
            if let Some(lsp) = &mut self.lsp {
                lsp.format_when_ready = Some(id);
            }
            return;
        }
        let language = doc.primary_view().read(cx).editor().language().id;
        let message = format!("There is no formatter for '{language}' files installed.");
        // VS Code offers `Install Formatter...` (an extension search); there are no
        // extensions here.
        let answer = window.prompt(PromptLevel::Info, &message, None, &["OK"], cx);
        cx.spawn(async move |_, _| {
            let _ = answer.await;
        })
        .detach();
    }

    /// `FormatOnSaveParticipant`: with `editor.formatOnSave` on for the document's
    /// language, the save waits (at most [`FORMAT_ON_SAVE_TIMEOUT`]) for the formatter's
    /// edits and applies them before writing. An auto save after a delay does not format.
    pub(crate) fn format_on_save(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Task<()>> {
        let doc = self.doc(id)?;
        let language = doc.primary_view().read(cx).editor().language().id;
        if !self.settings.for_language(language).editor.format_on_save {
            return None;
        }
        let (version, request) = self.format_request(id, None, cx)?;
        let limit = self.format_on_save_timeout;
        let origin = FormatOrigin {
            doc: id,
            version,
            head: None,
        };
        Some(cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().timer(limit);
            let reply = match futures::future::select(request, Box::pin(timer)).await {
                Either::Left((reply, _)) => reply,
                Either::Right(_) => {
                    tracing::warn!("format on save timed out");
                    return;
                }
            };
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.apply_format(origin, reply, cx)
            })
            .await;
        }))
    }
}

pub(crate) fn register_format_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 3] = [
        (
            "editor.action.formatDocument",
            "Format Document",
            Workbench::format_document,
        ),
        (
            "editor.action.formatDocument.none",
            "Format Document",
            Workbench::format_document_none,
        ),
        (
            "editor.action.formatSelection",
            "Format Selection",
            Workbench::format_selection,
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
