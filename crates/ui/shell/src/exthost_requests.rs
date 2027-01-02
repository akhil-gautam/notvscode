//! What extensions ask the editor for, and the answers. Files, kept state and output are
//! answered in the background by the [`Desk`]; the rest comes to the window. A function the app
//! does not have is answered with nothing, as `nv_exthost` does for a request that is dropped.
use crate::{
    dialog::{DialogButton, DialogIcon, DialogSpec},
    exthost::{Offer, Provider},
    output_view::SharedHub,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{Context, Window};
use nv_extensions::{Memory, session};
use nv_exthost::{Arg, CallError, Reply, Request, Responder, dto, files};
use nv_output::{ChannelGroup, ChannelId, ChannelKind};
use nv_workspace::notifications::{Action, ActionRun, NotificationId, Severity, Source};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Questions that are still open.
#[derive(Default)]
pub(crate) struct Asked {
    next: u64,
    messages: HashMap<u64, (Option<NotificationId>, Vec<i64>, Responder)>,
}

/// Answers what needs no window.
pub(crate) struct Desk {
    pub(crate) memory: Memory,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) hub: SharedHub,
    /// The files behind the output channels, and how much of each is shown.
    outputs: HashMap<String, (PathBuf, u64)>,
}

impl Desk {
    pub(crate) fn new(memory: Memory, folder: Option<PathBuf>, hub: SharedHub) -> Desk {
        Desk {
            memory,
            folder,
            hub,
            outputs: HashMap::new(),
        }
    }

    /// `workspace.fs.delete` with `useTrash`; the open folder itself never goes.
    fn to_trash(&self, uri: &Value) -> Reply {
        let Some(path) = dto::file_of(uri) else {
            return failed("only files on this computer can go to the Trash");
        };
        let folder = self.folder.as_deref().unwrap_or(Path::new("/"));
        match nv_workspace::move_to_trash(&path, folder) {
            Ok(()) => Reply::Empty,
            Err(why) => failed(&why.to_string()),
        }
    }

    /// Answers `r`, or gives it back for the window.
    pub(crate) fn answer(&mut self, r: Request) -> Option<Request> {
        let json = |n: usize| r.args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| json(n).as_str().unwrap_or_default();
        let reply = match (r.actor, &*r.method) {
            ("MainThreadFileSystem", method) => match files::answer(method, &r.args) {
                Some(reply) => reply,
                None if method == "$delete" => self.to_trash(json(0)),
                None => return Some(r),
            },
            ("MainThreadStorage", "$initializeExtensionStorage") => {
                let kept = self.memory.get(json(0) == true, text(1));
                kept.map_or(Reply::Empty, |s| Reply::Json(json!(s)))
            }
            ("MainThreadStorage", "$setValue") => {
                match self.memory.set(json(0) == true, text(1), json(2)) {
                    Ok(()) => Reply::Empty,
                    Err(e) => failed(&e.to_string()),
                }
            }
            ("MainThreadWorkspace", "$checkExists") => {
                let wanted = json(1).as_array().into_iter().flatten();
                let wanted: Vec<&str> = wanted.filter_map(Value::as_str).collect();
                let folders = json(0).as_array().into_iter().flatten();
                let yes = folders
                    .filter_map(dto::file_of)
                    .any(|f| session::contains(&f, &wanted));
                Reply::Json(json!(yes))
            }
            ("MainThreadWorkspace", "$startFileSearch") => {
                Reply::Json(self.find_files(json(0), json(1)))
            }
            ("MainThreadWorkspace", "$loadCertificates") => Reply::Json(json!([])),
            ("MainThreadWorkspace", "$resolveDecoding") => Reply::Json(json!({
                "preferredEncoding": "utf8", "guessEncoding": false, "candidateGuessEncodings": [],
            })),
            ("MainThreadWorkspace", "$resolveEncoding") => {
                Reply::Json(json!({"encoding": "utf8", "addBOM": false}))
            }
            ("MainThreadOutputService", "$register") => {
                // `<extension>.<label>`, and a number for the same once more.
                let base = format!("{}.{}", text(3), text(0));
                let mut id = base.clone();
                let mut n = 1;
                while self.outputs.contains_key(&id) {
                    n += 1;
                    id = format!("{base}-{n}");
                }
                if let Some(file) = dto::file_of(json(1)) {
                    self.outputs.insert(id.clone(), (file, 0));
                }
                let mut hub = self.hub.lock().unwrap_or_else(|e| e.into_inner());
                // One of an earlier run of the extensions is shown on from here.
                hub.remove(&channel(&id));
                let (kind, group) = (ChannelKind::Plain, ChannelGroup::Extension);
                hub.channel(channel(&id), text(0), kind, group);
                Reply::Json(json!(id))
            }
            ("MainThreadOutputService", "$update") => {
                self.output(text(0), json(1).as_u64().unwrap_or(1), json(2).as_u64());
                Reply::Empty
            }
            ("MainThreadOutputService", "$dispose") => {
                self.outputs.remove(text(0));
                let mut hub = self.hub.lock().unwrap_or_else(|e| e.into_inner());
                hub.remove(&channel(text(0)));
                Reply::Empty
            }
            // Lists an extension goes through although there is nothing in them here.
            (_, "$getTools" | "$getSessions") => Reply::Json(json!([])),
            _ => return Some(r),
        };
        r.responder.reply(reply);
        None
    }

    /// `workspace.findFiles`.
    fn find_files(&self, within: &Value, options: &Value) -> Value {
        // `includeFolder` is the base of a relative pattern.
        let Some(folder) = dto::file_of(within).or_else(|| self.folder.clone()) else {
            return json!([]);
        };
        let pattern = |v: &Value| {
            let text = v.as_str().or_else(|| v["pattern"].as_str());
            text.map(str::to_string).filter(|p| !p.is_empty())
        };
        let include = pattern(&options["includePattern"]).unwrap_or_else(|| "**".into());
        let mut exclude: Vec<String> = pattern(&options["excludePattern"]).into_iter().collect();
        let more = options["excludePattern"].as_array().into_iter().flatten();
        exclude.extend(more.filter_map(pattern));
        let most = options["maxResults"].as_u64().unwrap_or(u64::MAX);
        let most = usize::try_from(most).unwrap_or(usize::MAX);
        let found = session::find_files(&folder, &[&include], &exclude, most);
        found.iter().map(|p| dto::file_uri(p)).collect()
    }

    /// `OutputChannelUpdateMode`: 1 shows what was added to the file, 2 shows it anew from
    /// `till` on, 3 clears what came before it.
    fn output(&mut self, id: &str, mode: u64, till: Option<u64>) {
        let Some((file, shown)) = self.outputs.get_mut(id) else {
            return;
        };
        let mut hub = self.hub.lock().unwrap_or_else(|e| e.into_inner());
        if mode != 1 {
            hub.clear(&channel(id));
            *shown = till.unwrap_or(0);
        }
        let mut new = Vec::new();
        let read = std::fs::File::open(file).and_then(|mut f| {
            f.seek(SeekFrom::Start(*shown))?;
            f.take(nv_output::MAX_CHANNEL_BYTES as u64)
                .read_to_end(&mut new)
        });
        if let Ok(n) = read {
            *shown += n as u64;
            hub.append_text(&channel(id), &new);
        }
    }
}

fn channel(id: &str) -> ChannelId {
    ChannelId(format!("ext:{id}"))
}

fn failed(why: &str) -> Reply {
    Reply::Error(Some(json!({
        "$isError": true, "name": "Error", "message": why, "stack": "",
    })))
}

impl Workbench {
    pub(crate) fn exthost_asked(
        &mut self,
        r: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let args = r.args;
        let json = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| json(n).as_str().unwrap_or_default().to_string();
        let number = |n: usize| json(n).as_i64().unwrap_or(-1);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        match (r.actor, &*r.method) {
            ("MainThreadDiagnostics", "$changeMany") => {
                on.owners.insert(text(0));
                for (path, problems) in dto::marker_changes(json(1)) {
                    self.exthost_problems(&path, &text(0), &problems, cx);
                }
                self.exthost_problems_changed(window, cx);
            }
            ("MainThreadDiagnostics", "$clear") => {
                on.owners.remove(&text(0));
                self.exthost_problems_gone(&text(0), cx);
                self.exthost_problems_changed(window, cx);
            }
            ("MainThreadLanguageFeatures", "$unregister") => {
                let lens = (Offer::CodeLens, number(0));
                let was = on.offers.iter().any(|(w, p)| (*w, p.handle) == lens);
                on.offers.retain(|(_, p)| p.handle != number(0));
                if was {
                    self.code_lens_restart_all(cx);
                }
            }
            ("MainThreadLanguageFeatures", "$emitCodeLensEvent") => {
                self.code_lens_refresh(cx);
            }
            ("MainThreadLanguageFeatures", method) => {
                let of = |v: &Value| v["value"].as_str().or(v.as_str()).map(str::to_string);
                let (what, extension, more) = match method {
                    "$registerDocumentFormattingSupport" => (Offer::Format, 2, Value::Null),
                    "$registerRangeFormattingSupport" => (Offer::FormatRange, 2, Value::Null),
                    "$registerCodeActionSupport" => {
                        let more = json!({"kinds": json(2), "resolve": json(5)});
                        (Offer::CodeAction, 4, more)
                    }
                    "$registerCompletionsProvider" => {
                        let more = json!({"starts": json(2), "resolves": json(3)});
                        (Offer::Completion, 4, more)
                    }
                    "$registerHoverProvider" => (Offer::Hover, 2, Value::Null),
                    "$registerCodeLensSupport" => (Offer::CodeLens, 3, Value::Null),
                    _ => return,
                };
                let provider = Provider {
                    handle: number(0),
                    selector: json(1).clone(),
                    extension: of(json(extension)).unwrap_or_default(),
                    more,
                };
                on.offers.push((what, provider));
                if what == Offer::CodeLens {
                    self.code_lens_restart_all(cx);
                }
            }
            ("MainThreadCommands", "$registerCommand") => {
                on.commands.insert(text(0));
            }
            ("MainThreadCommands", "$unregisterCommand") => {
                on.commands.remove(&text(0));
            }
            ("MainThreadCommands", "$getCommands") => {
                let mut all: Vec<Value> = on.commands.iter().map(|c| json!(c)).collect();
                all.extend(crate::commands::ids(cx).into_iter().map(|c| json!(c)));
                r.responder.reply(Reply::Json(Value::Array(all)));
            }
            ("MainThreadCommands", "$executeCommand") => {
                let given = json(1).as_array().cloned().unwrap_or_default();
                self.exthost_execute(&text(0), given, r.responder, window, cx);
            }
            ("MainThreadExtensionService", "$activateExtension") => {
                let call = on.host.call("ExtHostExtensionService", "$activate", args);
                cx.background_executor()
                    .spawn(async move { r.responder.reply(passed_on(call.await)) })
                    .detach();
            }
            ("MainThreadExtensionService", "$onExtensionActivationError") => {
                let who = json(0)["value"].as_str().unwrap_or_default();
                let why = json(1)["message"].as_str().unwrap_or("it gave no reason");
                tracing::warn!(extension = who, error = %json(1), "an extension did not start");
                self.notify_error(format!("Activating extension '{who}' failed: {why}"), cx);
            }
            ("MainThreadExtensionService", "$onExtensionRuntimeError") => {
                let who = json(0)["value"].as_str().unwrap_or_default();
                tracing::warn!(extension = who, error = %json(1), "an extension's error");
            }
            ("MainThreadErrors", "$onUnexpectedError") => {
                tracing::warn!(error = %json(0), "an error in the extension host");
            }
            ("MainThreadMessageService", "$showMessage") => {
                let (severity, message) = (number(0), text(1));
                let (options, buttons) = (json(2).clone(), json(3).clone());
                self.exthost_message(
                    severity,
                    message,
                    options,
                    &buttons,
                    r.responder,
                    window,
                    cx,
                );
            }
            ("MainThreadBulkEdits", "$tryApplyWorkspaceEdit") => {
                self.exthost_apply(json(0), json(2) == true, r.responder, window, cx);
            }
            ("MainThreadDocuments", "$trySaveDocument") => {
                let path = dto::file_of(json(0));
                let id = path.and_then(|p| self.doc_for_any_path(&p));
                let Some(id) = id else {
                    return r.responder.reply(Reply::Json(json!(false)));
                };
                let saving = self.save_document(id, false, window, cx);
                cx.spawn(async move |_, _| {
                    let saved = saving.await;
                    r.responder.reply(Reply::Json(json!(saved)));
                })
                .detach();
            }
            ("MainThreadWindow", "$getInitialState") => {
                let active = window.is_window_active();
                let state = json!({"isFocused": active, "isActive": true});
                r.responder.reply(Reply::Json(state));
            }
            ("MainThreadWindow", "$asExternalUri") => {
                r.responder.reply(Reply::Json(json(0).clone()));
            }
            ("MainThreadOutputService", "$reveal") => {
                self.show_output_channel(&channel(&text(0)), window, cx);
            }
            ("MainThreadWorkspace", "$isResourceTrusted") => {
                r.responder
                    .reply(Reply::Json(json!(self.is_workspace_trusted())));
            }
            ("MainThreadTreeViews", method) => {
                self.exthost_tree(method, &args, cx);
                // An extension waits for these, and has nothing to do with the answer.
                r.responder.reply(Reply::Empty);
            }
            ("MainThreadQuickOpen", method) => {
                self.exthost_quick(method, &args, r.responder, window, cx);
            }
            (actor, method) => {
                if !self.exthost_screen(actor, method, &args, cx)
                    && let Some(to) =
                        self.exthost_document(actor, method, &args, r.responder, window, cx)
                    && let Some(to) = self.exthost_decoration(actor, method, &args, to, cx)
                    && let Some(to) = self.exthost_terminal(actor, method, &args, to, window, cx)
                    && let Some(to) = self.exthost_page(actor, method, &args, to, window, cx)
                    && self
                        .exthost_account(actor, method, &args, to, window, cx)
                        .is_some()
                {
                    tracing::debug!(actor, method, "nothing answers this");
                }
            }
        }
    }

    /// Runs command `id` for an extension: one of the app's, or one of another extension.
    fn exthost_execute(
        &mut self,
        id: &str,
        given: Vec<Value>,
        responder: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id == "setContext" || id == "_setContext" {
            let (key, value) = (given.first(), given.get(1).unwrap_or(&Value::Null));
            if let Some(key) = key.and_then(Value::as_str) {
                match value {
                    Value::Null => self.context.remove(key),
                    Value::Bool(b) => self.context.set_bool(key, *b),
                    Value::String(s) => self.context.set(key, s.as_str()),
                    Value::Number(n) => self.context.set(key, n.as_f64().unwrap_or(0.0)),
                    // A list or an object is only ever asked for being there, or `in`.
                    other => self.context.set(key, other.to_string().as_str()),
                }
                cx.notify();
            }
            return;
        }
        if self.exthost.on().is_some_and(|on| on.commands.contains(id)) {
            return self.exthost_command(id, given, Some(responder), cx);
        }
        if crate::commands::exists(id, cx) {
            return self.run_command(id, window, cx);
        }
        responder.reply(failed(&format!("command '{id}' not found")));
    }

    /// Runs the extension's own command `id`; what it returns goes to `to`, and without that a
    /// failure is shown.
    pub(crate) fn exthost_command(
        &mut self,
        id: &str,
        given: Vec<Value>,
        to: Option<Responder>,
        cx: &mut Context<Self>,
    ) {
        let Some(call) = self.exthost_call_command(id, given, cx) else {
            return;
        };
        let id = id.to_string();
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let result = call.await;
            if let Some(to) = to {
                return to.reply(passed_on(result));
            }
            if let Err(why) = result {
                tracing::warn!(%why, command = %id, "an extension's command failed");
                let show = |wb: &mut Workbench, cx: &mut Context<Workbench>| {
                    wb.notify_error(why.to_string(), cx);
                };
                crate::documents::update_workbench_app(&this, window, cx, show).await;
            }
        })
        .detach();
    }

    /// Calls the extension's own command `id`. `None` when nothing runs; one that no extension
    /// has is the host's error.
    pub(crate) fn exthost_call_command(
        &mut self,
        id: &str,
        given: Vec<Value>,
        cx: &mut Context<Self>,
    ) -> Option<BoxFuture<'static, Result<Reply, CallError>>> {
        // A command works on what is selected now.
        self.exthost_editors(cx);
        let on = self.exthost.on()?;
        let args = std::iter::once(json!(id)).chain(given).map(Arg::Json);
        let method = "$executeContributedCommand";
        Some(Box::pin(on.host.call(
            "ExtHostCommands",
            method,
            args.collect(),
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn exthost_message(
        &mut self,
        severity: i64,
        message: String,
        options: Value,
        buttons: &Value,
        responder: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let buttons = buttons.as_array().cloned().unwrap_or_default();
        let title = |b: &Value| b["title"].as_str().unwrap_or_default().to_string();
        let handles: Vec<i64> = buttons
            .iter()
            .map(|b| b["handle"].as_i64().unwrap_or(-1))
            .collect();
        if options["modal"] == true {
            let (cancel, rest): (Vec<_>, Vec<_>) = (0u32..)
                .zip(&buttons)
                .partition(|(_, b)| b["isCloseAffordance"] == true);
            let button = |(n, b): (u32, &Value)| DialogButton {
                id: n,
                label: title(b),
                sublabel: None,
            };
            let mut buttons: Vec<DialogButton> = rest.into_iter().map(button).collect();
            let mut cancel = cancel.into_iter().next().map(button);
            if buttons.is_empty() && cancel.is_none() {
                buttons.push(DialogButton {
                    id: u32::MAX,
                    label: "OK".into(),
                    sublabel: None,
                });
            } else if cancel.is_none() {
                cancel = Some(DialogButton {
                    id: u32::MAX,
                    label: "Cancel".into(),
                    sublabel: None,
                });
            }
            let spec = DialogSpec {
                message,
                details: options["detail"]
                    .as_str()
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
                icon: Some(match severity {
                    3 => DialogIcon::Error,
                    2 => DialogIcon::Warning,
                    _ => DialogIcon::Info,
                }),
                buttons,
                cancel,
                checkbox: None,
                disable_close: false,
            };
            let answer = self.show_dialog(spec, window, cx);
            cx.background_executor()
                .spawn(async move {
                    let button = answer
                        .await
                        .button
                        .and_then(|b| handles.get(b as usize).copied());
                    responder.reply(button.map_or(Reply::Empty, |h| Reply::Json(json!(h))));
                })
                .detach();
            return;
        }
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        on.asked.next += 1;
        let number = on.asked.next;
        let source = &options["source"];
        let source = source["label"].as_str().map(|label| Source {
            id: format!(
                "ext:{}",
                source["identifier"]["value"].as_str().unwrap_or(label)
            ),
            label: label.to_string(),
        });
        let severity = match severity {
            3 => Severity::Error,
            2 => Severity::Warning,
            _ => Severity::Info,
        };
        let mut spec = crate::notifications::spec_of(severity, message);
        spec.source = source;
        spec.actions.primary = buttons
            .iter()
            .enumerate()
            .map(|(n, b)| Action {
                id: format!("extension.message.{n}"),
                label: title(b),
                command: None,
                run: Some(ActionRun::Extension {
                    message: number,
                    button: n,
                }),
            })
            .collect();
        // One with a question stays until it is answered (`sticky` for those with buttons).
        spec.sticky = !buttons.is_empty();
        on.asked.messages.insert(number, (None, handles, responder));
        let id = self.notify(spec, cx);
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        match (id, on.asked.messages.get_mut(&number)) {
            (Some(id), Some(message)) => message.0 = Some(id),
            // Nobody will see it, so nobody answers.
            _ => drop(on.asked.messages.remove(&number)),
        }
    }

    /// Button `button` of an extension's message was clicked.
    pub(crate) fn exthost_message_answered(&mut self, message: u64, button: usize) {
        let asked = self.exthost.on_mut().map(|on| &mut on.asked.messages);
        if let Some((_, handles, responder)) = asked.and_then(|m| m.remove(&message))
            && let Some(handle) = handles.get(button)
        {
            responder.reply(Reply::Json(json!(handle)));
        }
    }

    /// A notification is gone: an extension that waits for its answer gets none.
    pub(crate) fn exthost_message_closed(&mut self, id: NotificationId) {
        if let Some(on) = self.exthost.on_mut() {
            on.asked.messages.retain(|_, (of, ..)| *of != Some(id));
        }
    }

    /// Takes back what a stopped host's extensions still have on screen.
    pub(crate) fn exthost_withdraw(
        &mut self,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (_, (id, ..)) in asked.messages {
            if let Some(id) = id {
                self.close_notification(id, window, cx);
            }
        }
    }

    fn exthost_apply(
        &mut self,
        edit: &Value,
        refactoring: bool,
        responder: Responder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.exthost_versions().edit(edit) else {
            tracing::warn!("an extension's edit is for other text, or not one the app can apply");
            return responder.reply(Reply::Json(json!(false)));
        };
        let done: crate::workspace_edit::EditDone = Box::new(move |_, result, _, _| {
            if let Err(why) = &result {
                tracing::warn!(%why, "an extension's edit was not applied");
            }
            responder.reply(Reply::Json(json!(result.is_ok())));
        });
        if refactoring {
            self.apply_refactoring_edit(&edit, done, window, cx);
        } else {
            self.apply_workspace_edit(&edit, done, window, cx);
        }
    }
}

/// An answer of the host's as an answer to the host.
fn passed_on(result: Result<Reply, CallError>) -> Reply {
    match result {
        Ok(reply) => reply,
        Err(CallError::Failed(why)) => Reply::Error(why),
        Err(e) => failed(&e.to_string()),
    }
}
