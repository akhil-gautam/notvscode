//! Format Document (shift+alt+F), Format Selection (cmd+K cmd+F) and `editor.formatOnSave`
//! through the document's server. A document formatter formats the document, else a range
//! formatter over all of it; Format Selection asks for each selection (an empty one is its
//! line). The edits apply as one undo step, made minimal first so the cursor keeps its
//! place; a reply for text (or, from a command, a cursor) that changed since is dropped.
use crate::{
    documents::DocId,
    documents::update_workbench,
    pickers::{ItemsPick, PickAction, PickItem},
    quick_input::QuickKind,
    settings::Change,
    settings_commands::DirtyPolicy,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{Context, PromptLevel, Window};
use nv_lsp::RequestError;
use nv_lsp::lsp::{
    self, DocumentFormattingParams, DocumentRangeFormattingParams, FormattingOptions, OneOf,
    TextDocumentIdentifier, TextEdit,
    request::{Formatting, RangeFormatting},
};
use nv_settings::editor_model::Scope;

pub(crate) type Edits = Result<Vec<TextEdit>, RequestError>;

/// What a formatting reply was asked about: it applies only to that text (and cursor).
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatOrigin {
    pub(crate) doc: DocId,
    /// The view that asked; `None` (save, on-type) applies to the primary view. A reply for
    /// a view that has since closed is dropped.
    pub(crate) view: Option<gpui::EntityId>,
    /// `None`: the reply applies whatever the text has become (on-type formatting, which
    /// does its own check).
    pub(crate) version: Option<u64>,
    pub(crate) head: Option<usize>,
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
    /// of `ranges`. An extension's formatter goes before the server's: the user installed it.
    /// None without either.
    pub(crate) fn format_request(
        &self,
        id: DocId,
        ranges: Option<Vec<lsp::Range>>,
        cx: &gpui::App,
    ) -> Option<(u64, BoxFuture<'static, Edits>)> {
        self.format_request_by(id, ranges, None, cx)
    }

    /// [`Self::format_request`], of extension `by` if it says one.
    fn format_request_by(
        &self,
        id: DocId,
        ranges: Option<Vec<lsp::Range>>,
        by: Option<&str>,
        cx: &gpui::App,
    ) -> Option<(u64, BoxFuture<'static, Edits>)> {
        let doc = self.doc(id).filter(|d| !d.loading)?;
        if let Some(request) = self.exthost_format(id, ranges.as_deref(), by, cx) {
            let version = doc.primary_view().read(cx).editor().version();
            return Some((version, request));
        }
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
    /// With several extensions that could, the user says once which one it is.
    pub fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.editor_command_target(window, cx).map(|d| d.id)
            && self.default_formatter(doc, cx).is_none()
            && self.exthost_formatters(doc).len() > 1
        {
            self.pick_formatter(doc, true, window, cx);
            return;
        }
        if !self.format_active(false, None, window, cx) {
            self.format_document_none(window, cx);
        }
    }

    /// `editor.action.formatSelection`.
    pub fn format_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.format_active(true, None, window, cx);
    }

    /// Whether a formatter was asked.
    fn format_active(
        &mut self,
        selection: bool,
        by: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(doc) = self.editor_command_target(window, cx) else {
            return true;
        };
        let id = doc.id;
        let view = doc.cursor_view().clone();
        let view_id = view.entity_id();
        let editor = view.read(cx).editor();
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
        let Some((version, request)) = self.format_request_by(id, ranges, by, cx) else {
            return false;
        };
        let origin = FormatOrigin {
            doc: id,
            view: Some(view_id),
            version: Some(version),
            head: Some(head),
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.apply_format(origin, reply, false, cx);
            })
            .await;
        })
        .detach();
        true
    }

    /// What `editor.defaultFormatter` says for the language of a document.
    fn default_formatter(&self, id: DocId, cx: &gpui::App) -> Option<String> {
        let language = self.doc(id)?.primary_view().read(cx).editor().language().id;
        let key = "editor.defaultFormatter";
        let value = self.settings.value_for_language(language, key)?;
        value.as_str().map(str::to_string)
    }

    /// `editor.action.formatDocument.multiple`.
    pub fn format_document_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.editor_command_target(window, cx).map(|d| d.id) else {
            return;
        };
        match self.exthost_formatters(doc).is_empty() {
            true => self.format_document(window, cx),
            false => self.pick_formatter(doc, false, window, cx),
        }
    }

    /// Asks which extension is to format document `id`: this time, or from now on (`keep`).
    pub(crate) fn pick_formatter(
        &mut self,
        id: DocId,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let language = doc.primary_view().read(cx).editor().language().id;
        let now = self.default_formatter(id, cx);
        let all = cx.try_global::<crate::extensions::Extensions>();
        let title = |name: &str| {
            let id = nv_extensions::ExtensionId::parse(name);
            let there = id.and_then(|id| all?.find(&id));
            there.map_or(name.to_string(), |e| e.manifest.display_name.clone())
        };
        let mut items: Vec<PickItem> = Vec::new();
        for name in self.exthost_formatters(id) {
            let is_default = now.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(&name));
            let mut item = PickItem::new(
                title(&name),
                PickAction::Formatter {
                    extension: name,
                    keep,
                },
            );
            item.description = is_default.then(|| "(default)".to_string());
            items.push(item);
        }
        if !keep {
            let label = "Configure Default Formatter...";
            let mut item = PickItem::new(label, PickAction::ConfigureFormatter);
            item.separator = Some(String::new());
            items.push(item);
        }
        let placeholder = match keep {
            true => format!("Select a default formatter for '{language}' files"),
            false => "Select a formatter".to_string(),
        };
        let pick = QuickKind::Items(ItemsPick::new(items, Some(id), None));
        self.show_quick(&placeholder, pick, window, cx);
    }

    /// A formatter was picked: it formats document `id`, and with `keep` every file of that
    /// language from now on.
    pub(crate) fn formatter_picked(
        &mut self,
        id: DocId,
        extension: &str,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let language = doc.primary_view().read(cx).editor().language().id;
        if keep {
            let (block, key) = (format!("[{language}]"), "editor.defaultFormatter");
            // The language's block as the file has it: the rest of it stays.
            let block_in = |file: Option<std::path::PathBuf>| {
                let text = std::fs::read_to_string(file?).ok()?;
                let all: serde_json::Value =
                    serde_json::from_str(&nv_jsonc::strip_comments(&text)).ok()?;
                all.get(&block).cloned()
            };
            let folder = self.folder.as_deref();
            let here = block_in(folder.map(nv_settings::workspace_settings_path));
            let here = here.filter(|v| v.get(key).is_some());
            let (scope, was) = match here {
                Some(was) => (Scope::Workspace, Some(was)),
                None => {
                    let user = cx.try_global::<crate::settings::UserSettings>();
                    (Scope::User, block_in(user.and_then(|u| u.path.clone())))
                }
            };
            let mut block_now = was.and_then(|v| v.as_object().cloned()).unwrap_or_default();
            block_now.insert(key.to_string(), extension.into());
            let change = Change::Set(block, block_now.into());
            // What goes wrong is shown there; the file is formatted all the same.
            let _ = self.write_setting(scope, &change, DirtyPolicy::Refuse, window, cx);
        }
        self.format_active(false, Some(extension), window, cx);
    }

    /// `FormattingEdit.execute`: the edits, minimal, between undo stops.
    pub(crate) fn apply_format(
        &mut self,
        origin: FormatOrigin,
        reply: Edits,
        in_save: bool,
        cx: &mut Context<Self>,
    ) {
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
        let Some(view) = (match origin.view {
            Some(view_id) => doc.view_by_id(view_id).cloned(),
            None => Some(doc.primary_view().clone()),
        }) else {
            return;
        };
        view.update(cx, |v, cx| {
            let editor = v.editor();
            if origin.version.is_some_and(|v| v != editor.version())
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
                // A save's participants share one undo group; the save pushes its stops.
                if in_save {
                    if let Err(err) = e.apply_edits_joined(&edits) {
                        tracing::warn!(%err, "formatting edits not applied");
                    }
                    return;
                }
                e.push_undo_stop();
                if let Err(err) = e.apply_edits(&edits) {
                    tracing::warn!(%err, "formatting edits not applied");
                }
                e.push_undo_stop();
            });
        });
    }

    /// `editor.action.formatDocument.none`: no formatter for the active editor's language.
    pub fn format_document_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // From the Source Control input neither the message nor a deferred format
        // (`format_when_ready`) is for the document.
        let Some(doc) = self.editor_command_target(window, cx) else {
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
        if !cx.has_global::<crate::extensions::Extensions>() {
            let answer = window.prompt(PromptLevel::Info, &message, None, &["OK"], cx);
            cx.spawn(async move |_, _| {
                let _ = answer.await;
            })
            .detach();
            return;
        }
        let buttons = ["Install Formatter...", "Cancel"];
        let answer = window.prompt(PromptLevel::Info, &message, None, &buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let look = format!("category:formatters {language}");
                update_workbench(&this, cx, move |wb, window, cx| {
                    wb.search_extensions(&look, window, cx)
                })
                .await;
            }
        })
        .detach();
    }
}

pub(crate) fn register_format_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 4] = [
        (
            "editor.action.formatDocument",
            "Format Document",
            Workbench::format_document,
        ),
        (
            "editor.action.formatDocument.multiple",
            "Format Document With...",
            Workbench::format_document_with,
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
