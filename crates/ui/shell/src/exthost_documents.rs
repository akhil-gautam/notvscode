//! The documents extensions open themselves: files nobody has in a tab, texts an extension
//! makes up (`TextDocumentContentProvider`) and new ones without a file. Such a text is known
//! to extensions only, until one of them shows it; then it becomes a document of the window.
use crate::{
    documents::DocId,
    exthost::{Known, document, eol},
    settings::Change,
    settings_commands::DirtyPolicy,
    workbench::Workbench,
};
use gpui::{Context, PathPromptOptions, Window};
use nv_editor::{Editor, EditorOptions};
use nv_exthost::{Arg, Reply, Responder, dto};
use nv_settings::editor_model::Scope;
use nv_text::{Buffer, Rope};
use nv_workspace::OpenMode;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf};

/// How many texts extensions can have open that nobody sees; then the oldest closes.
const LOOSE: usize = 64;
/// A file an extension opens can be this big (`$tryOpenDocument` fails over 50 MB).
const BIGGEST: u64 = 50 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Texts {
    /// Who makes up the texts of a scheme.
    providers: HashMap<String, i64>,
    /// Open for extensions only, oldest first.
    loose: Vec<Known>,
    /// Documents of the window that have neither a file nor a number: their address.
    made: HashMap<DocId, Value>,
    /// Who waits for the editor of a document, and what it wants selected there.
    waiting: Vec<(DocId, Option<Value>, Responder)>,
}

/// A document's address as extensions write it.
pub(crate) fn untitled_uri(name: &str) -> Value {
    json!({
        "$mid": 1, "scheme": "untitled", "authority": "", "path": name, "query": "",
        "fragment": "",
    })
}

/// Whether two addresses are the same.
pub(crate) fn same(a: &Value, b: &Value) -> bool {
    let part = |v: &Value, name: &str| v[name].as_str().unwrap_or_default().to_string();
    let same = |name: &str| part(a, name) == part(b, name);
    ["scheme", "authority", "path", "query", "fragment"]
        .into_iter()
        .all(same)
}

fn error(why: &str) -> Reply {
    Reply::Error(Some(json!({
        "$isError": true, "name": "Error", "message": why, "stack": "",
    })))
}

/// The name of the document at `uri`.
fn name_of(uri: &Value) -> String {
    let path = uri["path"].as_str().unwrap_or_default();
    path.rsplit('/').next().unwrap_or_default().to_string()
}

impl Workbench {
    /// The address and the path of a document extensions are told of.
    pub(crate) fn exthost_uri_of(&self, id: DocId) -> Option<(Value, PathBuf)> {
        if let Some(path) = self.lsp.as_ref().and_then(|l| l.open.get(&id)) {
            return Some((dto::file_uri(path), path.clone()));
        }
        let doc = self.doc(id)?;
        if let Some(n) = doc.untitled.filter(|_| doc.path.is_none()) {
            let name = format!("Untitled-{n}");
            return Some((untitled_uri(&name), PathBuf::from(name)));
        }
        let uri = self.exthost.on()?.texts.made.get(&id)?;
        Some((uri.clone(), PathBuf::from(name_of(uri))))
    }

    /// The document of the window at `uri`.
    fn exthost_doc_at(&self, uri: &Value) -> Option<DocId> {
        if let Some(path) = dto::file_of(uri) {
            return self.doc_for_any_path(&path);
        }
        let of = |id: &DocId| self.exthost_uri_of(*id).is_some_and(|(u, _)| same(&u, uri));
        self.documents.iter().map(|d| d.id).find(of)
    }

    /// The text an extension had open already, which a tab shows from now on.
    pub(crate) fn exthost_take_loose(&mut self, uri: &Value) -> Option<Known> {
        let loose = &mut self.exthost.on_mut()?.texts.loose;
        let at = loose.iter().position(|k| same(&k.uri, uri))?;
        Some(loose.remove(at))
    }

    /// Documents without a file do not go through the language servers' bookkeeping: what is
    /// new, changed or gone among them is seen here.
    pub(crate) fn exthost_sync_others(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.exthost.on() else {
            return;
        };
        let there = |id: &DocId| self.documents.iter().any(|d| d.id == *id);
        let gone: Vec<DocId> = on.known.keys().filter(|id| !there(id)).copied().collect();
        let (mut new, mut edited) = (Vec::new(), Vec::new());
        for doc in &self.documents {
            let ours = doc.untitled.is_some() || on.texts.made.contains_key(&doc.id);
            if !ours || doc.loading || doc.path.is_some() {
                continue;
            }
            let rope = doc.primary_view().read(cx).editor().rope();
            match on.known.get(&doc.id) {
                None => new.push(doc.id),
                Some(known) => {
                    if known.text.len_bytes() != rope.len_bytes() || known.text != rope {
                        edited.push((doc.id, rope));
                    }
                }
            }
        }
        for id in gone {
            self.exthost_closed(id);
            if let Some(on) = self.exthost.on_mut() {
                on.texts.made.remove(&id);
                on.texts.waiting.retain(|(of, ..)| *of != id);
            }
        }
        for id in new {
            self.exthost_add(id, cx);
        }
        for (id, rope) in edited {
            let dirty = self.doc(id).is_some_and(|d| d.is_dirty(cx));
            if let Some(on) = self.exthost.on_mut()
                && let Some(known) = on.known.get_mut(&id)
            {
                let change = replace(known, &rope, dirty);
                on.tell("ExtHostDocuments", "$acceptModelChanged", change);
            }
        }
    }

    /// Who waits for an editor that is on screen now gets its id.
    pub(crate) fn exthost_answer_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        if on.texts.waiting.is_empty() {
            return;
        }
        let mut select = Vec::new();
        let waiting = std::mem::take(&mut on.texts.waiting);
        for (id, selection, to) in waiting {
            let editor = on.known.get(&id).and_then(|known| {
                let mut shown = on.shown.iter();
                shown.find(|e| same(&e.uri, &known.uri))
            });
            match editor {
                Some(editor) => {
                    to.reply(Reply::Json(json!(editor.id)));
                    select.extend(selection.map(|s| (id, s)));
                }
                None => on.texts.waiting.push((id, selection, to)),
            }
        }
        for (id, selection) in select {
            self.exthost_select(id, &selection, cx);
        }
    }

    /// Selects an `IRange` and shows it.
    fn exthost_select(&mut self, id: DocId, range: &Value, cx: &mut Context<Self>) {
        let (Some(range), Some(doc)) = (dto::range_of(range), self.doc(id)) else {
            return;
        };
        doc.cursor_view().clone().update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let bytes = nv_lsp::to_byte_range(&e.rope(), &range);
                e.select_and_reveal(bytes);
            })
        });
    }

    /// The document an editor of the host's shows.
    pub(crate) fn exthost_doc_of_editor(&self, editor: &Value) -> Option<DocId> {
        let on = self.exthost.on()?;
        let shown = on.shown.iter().find(|e| *editor == *e.id)?;
        let mut known = on.known.iter();
        known
            .find(|(_, k)| same(&k.uri, &shown.uri))
            .map(|(id, _)| *id)
    }

    /// Takes a call about documents, editors, settings, links or the clipboard; gives back
    /// `to` when it is none of them.
    pub(crate) fn exthost_document(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Responder> {
        let arg = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| arg(n).as_str().unwrap_or_default();
        match (actor, method) {
            ("MainThreadDocumentContentProviders", "$registerTextContentProvider") => {
                let scheme = text(1).to_string();
                if let (Some(on), Some(handle)) = (self.exthost.on_mut(), arg(0).as_i64()) {
                    on.texts.providers.insert(scheme, handle);
                }
            }
            ("MainThreadDocumentContentProviders", "$unregisterTextContentProvider") => {
                if let Some(on) = self.exthost.on_mut() {
                    on.texts.providers.retain(|_, h| arg(0) != *h);
                }
            }
            ("MainThreadDocumentContentProviders", "$onVirtualDocumentChange") => {
                self.exthost_made_changed(arg(0), text(1), window, cx);
                to.reply(Reply::Empty);
            }
            ("MainThreadDocuments", "$tryCreateDocument") => {
                let options = arg(0);
                let language = options["language"].as_str().unwrap_or("plaintext");
                let content = options["content"].as_str().unwrap_or_default();
                let uri = untitled_uri(&format!("Untitled-{}", self.next_untitled_number()));
                self.exthost_add_loose(uri.clone(), language, content);
                to.reply(Reply::Json(uri));
            }
            ("MainThreadDocuments", "$tryOpenDocument") => {
                self.exthost_open_document(arg(0).clone(), to, cx);
            }
            ("MainThreadTextEditors", "$tryShowTextDocument") => {
                self.exthost_show_document(arg(0), arg(1), to, window, cx);
            }
            ("MainThreadTextEditors", "$tryApplyEdits") => {
                let done = self.exthost_apply_edits(arg(0), arg(1), arg(2), cx);
                to.reply(Reply::Json(json!(done)));
            }
            ("MainThreadTextEditors", "$trySetSelections") => {
                if let Some(id) = self.exthost_doc_of_editor(arg(0)) {
                    let s = &arg(1)[0];
                    let line = |a: &str| s[a].as_u64().unwrap_or(1);
                    let a = (
                        line("selectionStartLineNumber"),
                        line("selectionStartColumn"),
                    );
                    let b = (line("positionLineNumber"), line("positionColumn"));
                    let (from, till) = (a.min(b), a.max(b));
                    let range = json!({
                        "startLineNumber": from.0, "startColumn": from.1,
                        "endLineNumber": till.0, "endColumn": till.1,
                    });
                    self.exthost_select(id, &range, cx);
                }
                to.reply(Reply::Empty);
            }
            ("MainThreadTextEditors", "$tryRevealRange") => {
                if let (Some(id), Some(range)) =
                    (self.exthost_doc_of_editor(arg(0)), dto::range_of(arg(1)))
                    && let Some(doc) = self.doc(id)
                {
                    doc.cursor_view().clone().update(cx, |v, cx| {
                        v.update_editor(cx, |e| {
                            let bytes = nv_lsp::to_byte_range(&e.rope(), &range);
                            e.reveal_range_center_if_outside(bytes);
                        })
                    });
                }
                to.reply(Reply::Empty);
            }
            ("MainThreadWindow", "$openUri") => {
                let scheme = arg(0)["scheme"].as_str().unwrap_or_default();
                let done = match scheme {
                    "http" | "https" | "mailto" => {
                        let whole = text(1).to_string();
                        cx.open_url(&if whole.is_empty() {
                            written(arg(0))
                        } else {
                            whole
                        });
                        true
                    }
                    "file" => dto::file_of(arg(0)).is_some_and(|path| {
                        if path.is_file() {
                            self.open_path(path, window, cx);
                        } else {
                            cx.reveal_path(&path);
                        }
                        true
                    }),
                    _ => false,
                };
                to.reply(Reply::Json(json!(done)));
            }
            ("MainThreadClipboard", "$writeText") => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text(0).to_string()));
                to.reply(Reply::Empty);
            }
            ("MainThreadClipboard", "$readText") => {
                let there = cx.read_from_clipboard().and_then(|c| c.text());
                to.reply(Reply::Json(json!(there.unwrap_or_default())));
            }
            ("MainThreadConfiguration", "$updateConfigurationOption") => {
                let change = Change::Set(text(1).to_string(), arg(2).clone());
                let change = if arg(2).is_null() {
                    Change::Remove(text(1).to_string())
                } else {
                    change
                };
                to.reply(self.exthost_write_setting(arg(0), &change, arg(3), window, cx));
            }
            ("MainThreadConfiguration", "$removeConfigurationOption") => {
                let change = Change::Remove(text(1).to_string());
                to.reply(self.exthost_write_setting(arg(0), &change, arg(2), window, cx));
            }
            ("MainThreadDiaglogs", "$showOpenDialog") => {
                let options = arg(0);
                let folders = options["canSelectFolders"] == true;
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: options["canSelectFiles"] != false && !folders
                        || options["canSelectFiles"] == true,
                    directories: folders,
                    multiple: options["canSelectMany"] == true,
                    prompt: options["openLabel"].as_str().map(|l| l.to_string().into()),
                });
                cx.background_executor()
                    .spawn(async move {
                        let Ok(Ok(Some(paths))) = rx.await else {
                            return to.reply(Reply::Empty);
                        };
                        let all: Vec<Value> = paths.iter().map(|p| dto::file_uri(p)).collect();
                        to.reply(Reply::Json(json!(all)));
                    })
                    .detach();
            }
            ("MainThreadDiaglogs", "$showSaveDialog") => {
                let wanted = dto::file_of(&arg(0)["defaultUri"]);
                let parent = wanted.as_ref().and_then(|p| p.parent());
                let dir = parent.map(PathBuf::from).or_else(|| self.folder.clone());
                let name = wanted.as_ref().and_then(|p| p.file_name());
                let name = name.map(|n| n.to_string_lossy().into_owned());
                let rx = cx.prompt_for_new_path(&dir.unwrap_or_default(), name.as_deref());
                cx.background_executor()
                    .spawn(async move {
                        match rx.await {
                            Ok(Ok(Some(path))) => to.reply(Reply::Json(dto::file_uri(&path))),
                            _ => to.reply(Reply::Empty),
                        }
                    })
                    .detach();
            }
            _ => return Some(to),
        }
        None
    }

    fn next_untitled_number(&self) -> u32 {
        let loose = self.exthost.on().map(|on| &on.texts.loose);
        let taken = |n: u32| {
            let uri = untitled_uri(&format!("Untitled-{n}"));
            self.documents.iter().any(|d| d.untitled == Some(n))
                || loose.is_some_and(|l| l.iter().any(|k| same(&k.uri, &uri)))
        };
        (1..).find(|n| !taken(*n)).unwrap_or(1)
    }

    /// Opens a text for extensions alone.
    fn exthost_add_loose(&mut self, uri: Value, language: &str, text: &str) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let known = Known {
            path: PathBuf::from(name_of(&uri)),
            uri,
            language: language.to_string(),
            version: 1,
            text: Rope::from_str(text),
            dirty: false,
        };
        let mut delta = json!({"addedDocuments": [document(&known)]});
        on.texts.loose.push(known);
        if on.texts.loose.len() > LOOSE {
            delta["removedDocuments"] = json!([on.texts.loose.remove(0).uri]);
        }
        let method = "$acceptDocumentsAndEditorsDelta";
        on.tell("ExtHostDocumentsAndEditors", method, vec![delta]);
        // What starts with the language of a text an extension made starts for this one too.
        let event = json!(format!("onLanguage:{language}"));
        let args = vec![event, json!(0)];
        on.tell("ExtHostExtensionService", "$activateByEvent", args);
    }

    /// `workspace.openTextDocument`: the answer comes after the host knows of the document.
    fn exthost_open_document(&mut self, uri: Value, to: Responder, cx: &mut Context<Self>) {
        let Some(on) = self.exthost.on() else {
            return;
        };
        let open = |k: &Known| same(&k.uri, &uri);
        if on.known.values().any(open) || on.texts.loose.iter().any(open) {
            return to.reply(Reply::Json(uri));
        }
        let scheme = uri["scheme"].as_str().unwrap_or_default();
        let (run, window) = (self.exthost.run(), self.window);
        let text: futures::future::BoxFuture<'static, Result<String, String>> = if let Some(path) =
            dto::file_of(&uri)
        {
            let read = move || {
                let about = |e: std::io::Error| format!("cannot open {}: {e}", path.display());
                if std::fs::metadata(&path).map_err(about)?.len() > BIGGEST {
                    return Err("Files above 50MB cannot be synchronized with extensions.".into());
                }
                let bytes = std::fs::read(&path).map_err(about)?;
                let text = String::from_utf8_lossy(&bytes);
                Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
            };
            Box::pin(cx.background_executor().spawn(async move { read() }))
        } else if let Some(handle) = on.texts.providers.get(scheme) {
            let args = vec![Arg::Json(json!(handle)), Arg::Json(uri.clone())];
            let who = "ExtHostDocumentContentProviders";
            let call = on.host.call(who, "$provideTextDocumentContent", args);
            let none = format!("cannot open {}", written(&uri));
            Box::pin(async move {
                match call.await {
                    Ok(Reply::Json(Value::String(text))) => Ok(text),
                    Ok(_) => Err(none),
                    Err(e) => Err(e.to_string()),
                }
            })
        } else if scheme == "untitled" {
            Box::pin(async { Ok(String::new()) })
        } else {
            let why = format!("cannot open {}: nobody provides it", written(&uri));
            return to.reply(error(&why));
        };
        cx.spawn(async move |this, cx| {
            let text = text.await;
            let add = move |wb: &mut Workbench, _: &mut Context<Workbench>| {
                if wb.exthost.run() != run {
                    return;
                }
                let text = match text {
                    Ok(text) => text,
                    Err(why) => return to.reply(error(&why)),
                };
                let known = wb.exthost.on().is_some_and(|on| {
                    let open = |k: &Known| same(&k.uri, &uri);
                    on.known.values().any(open) || on.texts.loose.iter().any(open)
                });
                if !known {
                    let name = name_of(&uri);
                    let language = nv_icon_theme::languages().language_for_path(name.as_ref());
                    let language = language.unwrap_or("plaintext").to_string();
                    wb.exthost_add_loose(uri.clone(), &language, &text);
                }
                to.reply(Reply::Json(uri));
            };
            crate::documents::update_workbench_app(&this, window, cx, add).await;
        })
        .detach();
    }

    /// `window.showTextDocument`.
    fn exthost_show_document(
        &mut self,
        uri: &Value,
        options: &Value,
        to: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = if options["pinned"] == true {
            OpenMode::Pinned
        } else {
            OpenMode::Preview
        };
        self.exthost_focus_group(&options["position"]);
        let keep = options["preserveFocus"] == true;
        let front = keep.then(|| window.focused(cx)).flatten();
        let id = if let Some(id) = self.exthost_doc_at(uri) {
            self.show_document(id, mode, window, cx);
            id
        } else if let Some(path) = dto::file_of(uri) {
            self.open_path_with(path.clone(), mode, window, cx);
            match self.doc_for_any_path(&path) {
                Some(id) => id,
                None => return to.reply(Reply::Empty),
            }
        } else {
            let loose = self.exthost.on().map(|on| &on.texts.loose);
            let known = loose.and_then(|l| l.iter().find(|k| same(&k.uri, uri)));
            let Some((text, language)) = known.map(|k| (k.text.to_string(), k.language.clone()))
            else {
                return to.reply(error(&format!("cannot open {}", written(uri))));
            };
            let number = name_of(uri);
            let number = number
                .strip_prefix("Untitled-")
                .and_then(|n| n.parse().ok());
            let number = number.filter(|_| uri["scheme"] == "untitled");
            let editor = Editor::new(
                Buffer::new(&text),
                self.languages.by_id(&language),
                EditorOptions {
                    read_only: number.is_none(),
                    ..EditorOptions::default()
                },
            );
            let meta = self.new_file_meta(None);
            let id = self.insert_document(None, number, editor, meta, window, cx);
            if number.is_none() {
                if let Some(doc) = self.doc_mut(id) {
                    doc.virtual_name = Some(name_of(uri));
                }
                self.refresh_name(id, cx);
                if let Some(on) = self.exthost.on_mut() {
                    on.texts.made.insert(id, uri.clone());
                }
            }
            let replaced = self.groups.open(id, mode, None);
            self.drop_unshown(replaced);
            id
        };
        match front {
            Some(focus) => window.focus(&focus, cx),
            None if !keep => self.focus_active_editor(window, cx),
            None => {}
        }
        let selection = Some(options["selection"].clone()).filter(Value::is_object);
        if let Some(on) = self.exthost.on_mut() {
            on.texts.waiting.push((id, selection, to));
        }
        self.sync_editor_state(window, cx);
    }

    /// Goes to the group an extension names: `SIDE_GROUP` is -2, the others count from 0.
    pub(crate) fn exthost_focus_group(&mut self, position: &Value) {
        let at = match position.as_i64() {
            Some(-2) => self.groups.active_index() + 1,
            Some(n @ 0..) => (n as usize).min(self.groups.len()),
            _ => return,
        };
        self.groups.focus_group(at);
    }

    /// A made-up text is another one now.
    fn exthost_made_changed(
        &mut self,
        uri: &Value,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.exthost_doc_at(uri);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        if let Some(known) = on.texts.loose.iter_mut().find(|k| same(&k.uri, uri)) {
            let change = replace(known, &Rope::from_str(text), false);
            on.tell("ExtHostDocuments", "$acceptModelChanged", change);
        } else if let Some(id) = doc {
            let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
                return;
            };
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    // The text is read-only for the user, not for whoever makes it.
                    let (read_only, whole) = (e.options.read_only, 0..e.rope().len_bytes());
                    e.options.read_only = false;
                    let edit = nv_text::TextEdit {
                        range: whole,
                        new_text: text.to_string(),
                    };
                    if let Err(err) = e.apply_edits(&[edit]) {
                        tracing::warn!(%err, "an extension's text was not taken");
                    }
                    e.options.read_only = read_only;
                })
            });
            self.sync_editor_state(window, cx);
        }
    }

    /// `TextEditor.edit`: only for the very text it was made for.
    fn exthost_apply_edits(
        &mut self,
        editor: &Value,
        version: &Value,
        edits: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.exthost_doc_of_editor(editor) else {
            return false;
        };
        let known = self.exthost.on().and_then(|on| on.known.get(&id));
        if known.is_none_or(|k| *version != k.version) {
            return false;
        }
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return false;
        };
        view.update(cx, |v, cx| {
            let mut done = false;
            v.update_editor(cx, |e| {
                let rope = e.rope();
                let all = edits.as_array().into_iter().flatten().filter_map(|edit| {
                    let range = dto::range_of(&edit["range"])?;
                    Some(nv_text::TextEdit {
                        range: nv_lsp::to_byte_range(&rope, &range),
                        new_text: edit["text"].as_str().unwrap_or_default().to_string(),
                    })
                });
                let mut all: Vec<_> = all.collect();
                all.sort_by_key(|e| (e.range.start, e.range.end));
                done = !e.options.read_only && e.apply_edits(&all).is_ok();
            });
            done
        })
    }

    /// Writes a setting for an extension. The host has the new settings before the answer.
    fn exthost_write_setting(
        &mut self,
        target: &Value,
        change: &Change,
        overrides: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if overrides["overrideIdentifier"].is_string() {
            return error("settings of one language cannot be written by extensions here");
        }
        // `ConfigurationTarget`: 5 and 6 are the folder's; without one it goes where it is.
        let scope = match target.as_i64() {
            Some(5 | 6) if self.folder.is_none() => {
                return error(
                    "Unable to write to Workspace Settings because no workspace is opened.",
                );
            }
            Some(5 | 6) => Scope::Workspace,
            None if self.settings.workspace_file_value(change.key()).is_some() => Scope::Workspace,
            _ => Scope::User,
        };
        match self.write_setting(scope, change, DirtyPolicy::Save, window, cx) {
            Ok(_) => {
                self.exthost_settings_changed();
                Reply::Empty
            }
            Err(why) => error(&why),
        }
    }

    /// Files changed on disk: extensions that watch for some get them.
    pub(crate) fn exthost_files_changed(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self.exthost.on().is_none() || paths.is_empty() {
            return;
        }
        let (paths, run, window) = (paths.to_vec(), self.exthost.run(), self.window);
        cx.spawn(async move |this, cx| {
            let kinds = async move {
                use nv_lsp::watch::FileChangeKind as Kind;
                let mut events = json!({"created": [], "changed": [], "deleted": []});
                for path in paths {
                    let list = match crate::lsp_files::kind_of(&path) {
                        Kind::Created => "created",
                        Kind::Changed => "changed",
                        Kind::Deleted => "deleted",
                    };
                    if let Some(list) = events[list].as_array_mut() {
                        list.push(dto::file_uri(&path));
                    }
                }
                events
            };
            let events = cx.background_executor().spawn(kinds).await;
            let tell = move |wb: &mut Workbench, _: &mut Context<Workbench>| {
                if let Some(on) = wb.exthost.on().filter(|_| wb.exthost.run() == run) {
                    on.tell(
                        "ExtHostFileSystemEventService",
                        "$onFileEvent",
                        vec![events],
                    );
                }
            };
            crate::documents::update_workbench_app(&this, window, cx, tell).await;
        })
        .detach();
    }
}

/// An address as text.
fn written(uri: &Value) -> String {
    let part = |name: &str| uri[name].as_str().unwrap_or_default();
    let mut text = format!("{}:", part("scheme"));
    if !part("authority").is_empty() || part("scheme").starts_with("http") {
        text.push_str("//");
        text.push_str(part("authority"));
    }
    text.push_str(part("path"));
    for (mark, name) in [('?', "query"), ('#', "fragment")] {
        if !part(name).is_empty() {
            text.push(mark);
            text.push_str(part(name));
        }
    }
    text
}

/// Makes `text` the text of `known`. What `$acceptModelChanged` says about it.
pub(crate) fn replace(known: &mut Known, text: &Rope, dirty: bool) -> Vec<Value> {
    let before = std::mem::replace(&mut known.text, text.clone());
    known.version += 1;
    known.dirty = dirty;
    let end = nv_lsp::to_position(&before, before.len_bytes());
    let whole = nv_lsp::lsp::TextDocumentContentChangeEvent {
        range: Some(nv_lsp::lsp::Range::new(Default::default(), end)),
        range_length: None,
        text: text.to_string(),
    };
    let offset = |p| before.byte_to_utf16(nv_lsp::to_offset(&before, p));
    let e = dto::content_changed(&[whole], known.version, eol(&before), offset);
    vec![known.uri.clone(), e, json!(dirty)]
}
