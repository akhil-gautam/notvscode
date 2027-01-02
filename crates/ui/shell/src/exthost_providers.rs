//! What extensions offer for a file, in the shape the editor already takes from language servers.
use crate::{
    documents::DocId,
    exthost::{Offer, Provider},
    format::Edits,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::App;
use nv_exthost::{Arg, CallError, Host, Reply, dto};
use nv_lsp::{
    RequestError,
    code_action::Filter,
    lsp::{self, CodeAction},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// How long an extension may take to answer before the editor goes on without it.
const LIMIT: Duration = Duration::from_secs(30);

/// Calls a provider's function, one that can be cancelled: it is when the answer is late.
pub(crate) fn ask(
    host: &Host,
    method: &str,
    args: Vec<Value>,
    cx: &App,
) -> impl Future<Output = Result<Value, RequestError>> + Send + 'static {
    let args = args.into_iter().map(Arg::Json).collect();
    let (_, call) = host.call_cancellable("ExtHostLanguageFeatures", method, args);
    let limit = cx.background_executor().timer(LIMIT);
    async move {
        let call = std::pin::pin!(call);
        let limit = std::pin::pin!(limit);
        match futures::future::select(call, limit).await {
            futures::future::Either::Right(_) => Err(RequestError::TimedOut),
            futures::future::Either::Left((answer, _)) => match answer {
                Ok(Reply::Json(v) | Reply::JsonWithBuffers(v, _)) => Ok(v),
                Ok(Reply::Empty | Reply::Bytes(_)) => Ok(Value::Null),
                Ok(Reply::Error(e)) => Err(refused(e.as_ref())),
                Err(CallError::Failed(e)) => Err(refused(e.as_ref())),
                Err(CallError::Closed | CallError::NoSuchActor(_)) => Err(RequestError::Stopped),
            },
        }
    }
}

fn refused(e: Option<&Value>) -> RequestError {
    let text = |key: &str| e.and_then(|e| e[key].as_str()).unwrap_or_default();
    // `isCancellationError`.
    let cancelled = text("name") == "Canceled";
    RequestError::Response {
        code: if cancelled { -32800 } else { -32603 },
        message: text("message").to_string(),
    }
}

/// Marks the code actions of extensions in `CodeAction::data`.
pub(crate) const OURS: &str = "notvscodeExtension";

/// Whether `action` came from an extension.
pub(crate) fn is_extensions(action: &CodeAction) -> bool {
    action.data.as_ref().is_some_and(|d| d.get(OURS).is_some())
}

/// The lists of code actions the host keeps for us, the oldest first.
#[derive(Clone, Default)]
pub(crate) struct Lists(Arc<Mutex<Vec<(i64, i64)>>>);

/// More than one is on screen at most; the rest may still be on its way there.
const LISTS: usize = 16;

impl Lists {
    pub(crate) fn keep(&self, handle: i64, list: i64) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.push((handle, list));
    }

    pub(crate) fn old(&self) -> Vec<(i64, i64)> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let old = all.len().saturating_sub(LISTS);
        all.drain(..old).collect()
    }
}

/// For each document extensions have: its version there, and the one the editor's own edits
/// name.
pub(crate) struct Versions(HashMap<PathBuf, (i32, i32)>);

impl Versions {
    /// An extension's workspace edit as one of the editor's, which applies to the same text
    /// only. `None` when it is for older text already.
    pub(crate) fn edit(&self, dto: &Value) -> Option<lsp::WorkspaceEdit> {
        let (mut edit, versions) = dto::workspace_edit(dto)?;
        let mut ours = HashMap::new();
        for (path, version) in versions {
            if let Some((theirs, now)) = self.0.get(&path) {
                if *theirs != version {
                    return None;
                }
                ours.insert(nv_lsp::path_to_uri(&path).to_string(), *now);
            }
        }
        if let Some(lsp::DocumentChanges::Operations(steps)) = &mut edit.document_changes {
            for step in steps {
                if let lsp::DocumentChangeOperation::Edit(e) = step {
                    let of = &mut e.text_document;
                    of.version = ours.get(of.uri.as_str()).copied();
                }
            }
        }
        Some(edit)
    }
}

/// `ICommandDto`.
pub(crate) fn command(dto: &Value) -> Option<lsp::Command> {
    Some(lsp::Command {
        title: dto["title"].as_str().unwrap_or_default().to_string(),
        command: dto["id"].as_str().filter(|id| !id.is_empty())?.to_string(),
        arguments: dto["arguments"].as_array().cloned(),
    })
}

/// `ICodeActionDto`.
fn action(dto: &Value, handle: i64, resolves: bool, versions: &Versions) -> Option<CodeAction> {
    let edit = match dto.get("edit").filter(|e| !e.is_null()) {
        Some(edit) => Some(versions.edit(edit)?),
        None => None,
    };
    let problems = dto["diagnostics"].as_array();
    let text = |key: &str| dto[key].as_str().map(str::to_string);
    Some(CodeAction {
        title: text("title")?,
        kind: text("kind").map(lsp::CodeActionKind::from),
        diagnostics: problems.map(|p| p.iter().filter_map(dto::diagnostic).collect()),
        edit,
        command: command(&dto["command"]),
        is_preferred: dto["isPreferred"].as_bool(),
        disabled: text("disabled").map(|reason| lsp::CodeActionDisabled { reason }),
        data: Some(json!({OURS: {
            "handle": handle, "id": dto["cacheId"],
            "resolves": resolves && !dto["cacheId"].is_null(),
        }})),
    })
}

impl Workbench {
    /// The `editorHas*Provider` keys that extensions turn on for a file.
    pub(crate) fn exthost_offers(&self, id: DocId) -> Vec<&'static str> {
        const KEYS: [(Offer, &str); 6] = [
            (Offer::Completion, "editorHasCompletionItemProvider"),
            (Offer::CodeLens, "editorHasCodeLensProvider"),
            (Offer::CodeAction, "editorHasCodeActionsProvider"),
            (Offer::Format, "editorHasDocumentFormattingProvider"),
            (Offer::FormatRange, "editorHasDocumentFormattingProvider"),
            (
                Offer::FormatRange,
                "editorHasDocumentSelectionFormattingProvider",
            ),
        ];
        KEYS.iter()
            .filter(|(what, _)| self.exthost_for(id, *what).is_some())
            .map(|(_, key)| *key)
            .chain(
                (self.exthost_formatters(id).len() > 1)
                    .then_some("editorHasMultipleDocumentFormattingProvider"),
            )
            .collect()
    }

    /// What tells whether an extension's edit is for the text that is there now.
    pub(crate) fn exthost_versions(&self) -> Versions {
        let of = |(id, path, theirs): (DocId, &Path, i32)| {
            Some((path.to_path_buf(), (theirs, self.document_version(id)?)))
        };
        Versions(self.exthost.versions().filter_map(of).collect())
    }

    /// The code actions extensions offer for `range` of a file. `None` when nobody is asked.
    pub(crate) fn exthost_code_actions(
        &self,
        id: DocId,
        range: &lsp::Range,
        filter: &Filter,
        invoked: bool,
        cx: &App,
    ) -> Option<BoxFuture<'static, Vec<CodeAction>>> {
        let (on, uri, all) = self.exthost_for(id, Offer::CodeAction)?;
        let asked = |p: &&Provider| {
            let kinds = p.more["kinds"]["providedKinds"].as_array();
            let of_a_kind = |k: &Value| k.as_str().is_some_and(|k| filter.may_include(k));
            kinds.is_none_or(|k| k.is_empty() || k.iter().any(of_a_kind))
        };
        let all: Vec<&Provider> = all.into_iter().filter(asked).collect();
        if all.is_empty() {
            return None;
        }
        // Lists nobody can choose from any more are given back.
        for (handle, list) in on.lists.old() {
            let args = vec![json!(handle), json!(list)];
            on.tell("ExtHostLanguageFeatures", "$releaseCodeActions", args);
        }
        // `CodeActionTriggerType`.
        let mut context = json!({"trigger": if invoked { 1 } else { 2 }});
        if let Some(only) = &filter.include {
            context["only"] = json!(only);
        }
        let range = dto::range(range);
        let calls = all.into_iter().map(|p| {
            let args = vec![json!(p.handle), uri.clone(), range.clone(), context.clone()];
            let call = ask(&on.host, "$provideCodeActions", args, cx);
            let (handle, resolves) = (p.handle, p.more["resolve"] == true);
            async move { (handle, resolves, call.await) }
        });
        let calls: Vec<_> = calls.collect();
        let (lists, versions) = (on.lists.clone(), self.exthost_versions());
        Some(Box::pin(async move {
            let mut found = Vec::new();
            for (handle, resolves, answer) in futures::future::join_all(calls).await {
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(why) => {
                        if !why.is_cancelled() {
                            tracing::warn!(%why, "an extension's code actions failed");
                        }
                        continue;
                    }
                };
                if let Some(list) = answer["cacheId"].as_i64() {
                    lists.keep(handle, list);
                }
                let actions = answer["actions"].as_array().into_iter().flatten();
                found.extend(actions.filter_map(|a| action(a, handle, resolves, &versions)));
            }
            found
        }))
    }

    /// Asks for what a code action of an extension left out. `None` when it left out nothing,
    /// or is a language server's.
    pub(crate) fn exthost_resolve(
        &self,
        action: &CodeAction,
        cx: &App,
    ) -> Option<BoxFuture<'static, Result<CodeAction, RequestError>>> {
        let ours = action.data.as_ref()?.get(OURS)?;
        if action.edit.is_some() || ours["resolves"] != true {
            return None;
        }
        let args = vec![ours["handle"].clone(), ours["id"].clone()];
        let call = ask(&self.exthost.on()?.host, "$resolveCodeAction", args, cx);
        let (versions, mut action) = (self.exthost_versions(), action.clone());
        Some(Box::pin(async move {
            let more = call.await?;
            if let Some(edit) = more.get("edit").filter(|e| !e.is_null()) {
                let edit = versions.edit(edit);
                action.edit = Some(edit.ok_or_else(|| {
                    RequestError::Protocol("the edit cannot be applied to this text".into())
                })?);
            }
            if let Some(command) = command(&more["command"]) {
                action.command = Some(command);
            }
            Ok(action)
        }))
    }

    /// The extension's formatter for a file: the one `editor.defaultFormatter` names, else the
    /// one that fits best. A default that is none of them is the language server's.
    fn exthost_formatter(&self, id: DocId, what: Offer, by: Option<&str>) -> Option<&Provider> {
        let (on, _, all) = self.exthost_for(id, what)?;
        if let Some(by) = by {
            return all.into_iter().find(|p| p.extension == by);
        }
        let language = &on.known.get(&id)?.language;
        let chosen = self
            .settings
            .value_for_language(language, "editor.defaultFormatter");
        match chosen.as_ref().and_then(Value::as_str) {
            Some(chosen) => all
                .into_iter()
                .find(|p| p.extension.eq_ignore_ascii_case(chosen)),
            None => all.into_iter().next(),
        }
    }

    /// The extensions that can format all of a file, the one that fits best first.
    pub(crate) fn exthost_formatters(&self, id: DocId) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for what in [Offer::Format, Offer::FormatRange] {
            let all = self.exthost_for(id, what).map(|(_, _, all)| all);
            for p in all.into_iter().flatten() {
                if !names.contains(&p.extension) {
                    names.push(p.extension.clone());
                }
            }
        }
        names
    }

    /// Asks an extension to format `ranges` of a file, or all of it: extension `by`, or the one
    /// that is to do it.
    pub(crate) fn exthost_format(
        &self,
        id: DocId,
        ranges: Option<&[lsp::Range]>,
        by: Option<&str>,
        cx: &App,
    ) -> Option<BoxFuture<'static, Edits>> {
        let on = self.exthost.on()?;
        let doc = self.doc(id)?;
        let uri = on.known.get(&id)?.uri.clone();
        let editor = doc.primary_view().read(cx).editor();
        let options = json!({
            "tabSize": editor.options.tab_size, "insertSpaces": editor.options.insert_spaces,
        });
        let all = self.exthost_formatter(id, Offer::Format, by);
        if ranges.is_none()
            && let Some(p) = all
        {
            let args = vec![json!(p.handle), uri, options];
            let call = ask(&on.host, "$provideDocumentFormattingEdits", args, cx);
            return Some(Box::pin(async move { edits(&call.await?) }));
        }
        let p = self.exthost_formatter(id, Offer::FormatRange, by)?;
        let rope = editor.rope();
        let whole = [nv_lsp::to_range(&rope, 0..rope.len_bytes())];
        let calls: Vec<_> = ranges
            .unwrap_or(&whole)
            .iter()
            .map(|r| {
                let args = vec![json!(p.handle), uri.clone(), dto::range(r), options.clone()];
                ask(&on.host, "$provideDocumentRangeFormattingEdits", args, cx)
            })
            .collect();
        Some(Box::pin(async move {
            let mut per_range = Vec::new();
            for call in calls {
                per_range.push(edits(&call.await?)?);
            }
            // Edits of one range that touch another's: VS Code applies none.
            if nv_lsp::format::edits_intersect(&rope, &per_range) {
                return Ok(Vec::new());
            }
            Ok(per_range.into_iter().flatten().collect())
        }))
    }
}

fn edits(answer: &Value) -> Edits {
    dto::text_edits(answer)
        .ok_or_else(|| RequestError::Protocol("edits the editor does not understand".into()))
}
