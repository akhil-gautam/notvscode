//! Suggestions, hovers and code lenses of extensions, as language servers would have sent them.
use crate::{
    documents::DocId,
    exthost::{Offer, Provider, Running},
    exthost_providers::{OURS, ask, command},
    markdown_view::LinkTrust,
    suggest::Trigger,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::App;
use nv_exthost::dto;
use nv_lsp::{
    RequestError,
    lsp::{self, CompletionItem, CompletionItemKind as Kind, Hover},
};
use serde_json::{Value, json};
use std::future::Future;

/// What extensions suggest, and whether typing on should ask again.
pub(crate) type Words = (Vec<CompletionItem>, bool);

/// Code lenses, and the lists of them the host keeps until it is told otherwise.
#[derive(Default)]
pub(crate) struct Lenses {
    pub(crate) all: Vec<Value>,
    pub(crate) lists: Vec<(i64, i64)>,
}

/// What an extension answered; nothing when it failed.
async fn answered(
    what: &str,
    call: impl Future<Output = Result<Value, RequestError>>,
) -> Option<Value> {
    match call.await {
        Ok(answer) => Some(answer),
        Err(why) => {
            if !why.is_cancelled() {
                tracing::warn!(%why, what, "an extension failed");
            }
            None
        }
    }
}

/// `languages.CompletionItemKind`, in its order.
fn kind(n: i64) -> Kind {
    const KINDS: [Kind; 29] = [
        Kind::METHOD,
        Kind::FUNCTION,
        Kind::CONSTRUCTOR,
        Kind::FIELD,
        Kind::VARIABLE,
        Kind::CLASS,
        Kind::STRUCT,
        Kind::INTERFACE,
        Kind::MODULE,
        Kind::PROPERTY,
        Kind::EVENT,
        Kind::OPERATOR,
        Kind::UNIT,
        Kind::VALUE,
        Kind::CONSTANT,
        Kind::ENUM,
        Kind::ENUM_MEMBER,
        Kind::KEYWORD,
        Kind::TEXT,
        Kind::COLOR,
        Kind::FILE,
        Kind::REFERENCE,
        // A colour of one's own, then a folder and a type parameter.
        Kind::COLOR,
        Kind::FOLDER,
        Kind::TYPE_PARAMETER,
        // A user, an issue and a tool, which servers do not have.
        Kind::TEXT,
        Kind::TEXT,
        Kind::TEXT,
        Kind::SNIPPET,
    ];
    let at = usize::try_from(n).ok().and_then(|n| KINDS.get(n));
    *at.unwrap_or(&Kind::PROPERTY)
}

/// `IMarkdownString`, or plain text.
fn documentation(text: &Value) -> Option<lsp::Documentation> {
    if let Some(plain) = text.as_str() {
        return Some(lsp::Documentation::String(plain.to_string()));
    }
    Some(lsp::Documentation::MarkupContent(markdown(text)?))
}

fn markdown(text: &Value) -> Option<lsp::MarkupContent> {
    Some(lsp::MarkupContent {
        kind: lsp::MarkupKind::Markdown,
        value: text["value"].as_str()?.to_string(),
    })
}

/// `ISuggestDataDto`, whose fields are single letters; `range` is for one without its own.
fn word(w: &Value, range: &Value, handle: i64, resolves: bool) -> Option<CompletionItem> {
    let text = |key: &str| w[key].as_str().map(str::to_string);
    let (label, label_details) = match &w["a"] {
        Value::String(label) => (label.clone(), None),
        label => {
            let part = |key: &str| label[key].as_str().map(str::to_string);
            let details = lsp::CompletionItemLabelDetails {
                detail: part("detail"),
                description: part("description"),
            };
            (part("label")?, Some(details))
        }
    };
    let new_text = text("h").unwrap_or_else(|| label.clone());
    let range = if w["j"].is_null() { range } else { &w["j"] };
    let edit = match dto::range_of(range) {
        Some(range) => lsp::CompletionTextEdit::Edit(lsp::TextEdit { range, new_text }),
        None => lsp::CompletionTextEdit::InsertAndReplace(lsp::InsertReplaceEdit {
            new_text,
            insert: dto::range_of(&range["insert"])?,
            replace: dto::range_of(&range["replace"])?,
        }),
    };
    // `CompletionItemInsertTextRule`: 1 keeps the white space, 4 is a snippet.
    let rules = w["i"].as_i64().unwrap_or(0);
    let deprecated = |t: &Vec<Value>| t.iter().any(|t| t == 1);
    let command = w["o"].as_str().map(|id| lsp::Command {
        title: String::new(),
        command: id.to_string(),
        arguments: match &w["n"] {
            Value::Null => w["p"].as_array().cloned(),
            ident => Some(vec![ident.clone()]),
        },
    });
    Some(CompletionItem {
        label,
        label_details,
        kind: Some(kind(w["b"].as_i64().unwrap_or(9))),
        detail: text("c"),
        documentation: documentation(&w["d"]),
        sort_text: text("e"),
        filter_text: text("f"),
        preselect: w["g"].as_bool(),
        insert_text_format: (rules & 4 != 0).then_some(lsp::InsertTextFormat::SNIPPET),
        insert_text_mode: (rules & 1 != 0).then_some(lsp::InsertTextMode::AS_IS),
        text_edit: Some(edit),
        commit_characters: text("k").map(|all| all.chars().map(String::from).collect()),
        additional_text_edits: dto::text_edits(&w["l"]).filter(|e| !e.is_empty()),
        tags: (w["m"].as_array().is_some_and(deprecated))
            .then(|| vec![lsp::CompletionItemTag::DEPRECATED]),
        command,
        data: Some(json!({OURS: {"handle": handle, "id": w["x"], "resolves": resolves}})),
        ..CompletionItem::default()
    })
}

/// What marks an item (`CompletionItem::data`, `CodeLens::data`) as an extension's.
fn ours(data: Option<&Value>) -> Option<&Value> {
    data?.get(OURS)
}

pub(crate) fn is_extensions(data: Option<&Value>) -> bool {
    ours(data).is_some()
}

/// The command of a code lens; one without an id is text that cannot be clicked.
fn lens_command(lens: &Value) -> Option<lsp::Command> {
    let given = &lens["command"];
    command(given).or_else(|| {
        Some(lsp::Command {
            title: given["title"].as_str()?.to_string(),
            ..lsp::Command::default()
        })
    })
}

impl Workbench {
    /// The offers of kind `what` for a document extensions know, and its address there.
    pub(crate) fn exthost_for(
        &self,
        id: DocId,
        what: Offer,
    ) -> Option<(&Running, &Value, Vec<&Provider>)> {
        let on = self.exthost.on()?;
        let known = on.known.get(&id)?;
        let all = self.exthost.offers(what, &known.uri, &known.language);
        (!all.is_empty()).then_some((on, &known.uri, all))
    }

    /// Whether typing `c` in a document asks an extension for suggestions.
    pub(crate) fn exthost_suggests_at(&self, id: DocId, c: char) -> bool {
        let all = self.exthost_for(id, Offer::Completion);
        all.is_some_and(|(_, _, all)| all.iter().any(|p| starts(p, c)))
    }

    /// What extensions suggest at `at`. `None` when nobody is asked.
    pub(crate) fn exthost_completions(
        &self,
        id: DocId,
        at: lsp::Position,
        trigger: Trigger,
        cx: &App,
    ) -> Option<BoxFuture<'static, Words>> {
        let (on, uri, mut all) = self.exthost_for(id, Offer::Completion)?;
        // `CompletionTriggerKind`.
        let context = match trigger {
            Trigger::Invoked => json!({"triggerKind": 0}),
            Trigger::Character(c) => {
                all.retain(|p| starts(p, c));
                json!({"triggerKind": 1, "triggerCharacter": c})
            }
            Trigger::Incomplete => json!({"triggerKind": 2}),
        };
        if all.is_empty() {
            return None;
        }
        for (handle, list) in on.words.old() {
            let args = vec![json!(handle), json!(list)];
            on.tell("ExtHostLanguageFeatures", "$releaseCompletionItems", args);
        }
        let calls = all.into_iter().map(|p| {
            let (handle, resolves) = (p.handle, p.more["resolves"] == true);
            let args = vec![
                json!(handle),
                uri.clone(),
                dto::position(at),
                context.clone(),
            ];
            let call = ask(&on.host, "$provideCompletionItems", args, cx);
            async move { (handle, resolves, answered("suggestions", call).await) }
        });
        let calls: Vec<_> = calls.collect();
        let lists = on.words.clone();
        Some(Box::pin(async move {
            let (mut found, mut incomplete) = (Vec::new(), false);
            for (handle, resolves, answer) in futures::future::join_all(calls).await {
                let Some(answer) = answer else { continue };
                if let Some(list) = answer["x"].as_i64() {
                    lists.keep(handle, list);
                }
                incomplete |= answer["c"] == true;
                let all = answer["b"].as_array().into_iter().flatten();
                found.extend(all.filter_map(|w| word(w, &answer["a"], handle, resolves)));
            }
            (found, incomplete)
        }))
    }

    /// Whether whoever made `item` can say more about it.
    pub(crate) fn completion_resolves(&self, id: DocId, item: &CompletionItem) -> bool {
        if let Some(ours) = ours(item.data.as_ref()) {
            return ours["resolves"] == true && !ours["id"].is_null();
        }
        let server = self.server_for(id);
        let provider = server.and_then(|s| s.capabilities.completion_provider.as_ref());
        provider.and_then(|p| p.resolve_provider) == Some(true)
    }

    /// Asks whoever made `item` for what it left out.
    pub(crate) fn completion_resolve(
        &self,
        id: DocId,
        item: CompletionItem,
        cx: &App,
    ) -> Option<BoxFuture<'static, Result<CompletionItem, RequestError>>> {
        let Some(ours) = ours(item.data.as_ref()) else {
            let server = self.server_for(id)?.server;
            let request = server.request::<lsp::request::ResolveCompletionItem>(item);
            return Some(Box::pin(request));
        };
        let handle = ours["handle"].as_i64()?;
        let args = vec![json!(handle), ours["id"].clone()];
        let host = &self.exthost.on()?.host;
        let call = ask(host, "$resolveCompletionItem", args, cx);
        // Only the words around the edit are taken from the answer, not where it goes.
        let nowhere = dto::range(&lsp::Range::default());
        Some(Box::pin(async move {
            let more = call.await?;
            Ok(word(&more, &nowhere, handle, false).unwrap_or(item))
        }))
    }

    /// What extensions say of the text at `at`, with the commands each text may run. `None`
    /// when nobody is asked.
    pub(crate) fn exthost_hovers(
        &self,
        id: DocId,
        at: lsp::Position,
        cx: &App,
    ) -> Option<BoxFuture<'static, Vec<(Hover, LinkTrust)>>> {
        let rope = self.doc(id)?.primary_view().read(cx).editor().rope();
        let at_byte = nv_lsp::to_byte_range(&rope, &lsp::Range::new(at, at)).start;
        let notes = self.exthost_notes(id, at_byte, cx);
        let mut calls = Vec::new();
        if let Some((on, uri, all)) = self.exthost_for(id, Offer::Hover) {
            calls.extend(all.into_iter().map(|p| {
                let args = vec![json!(p.handle), uri.clone(), dto::position(at), Value::Null];
                answered("hover", ask(&on.host, "$provideHover", args, cx))
            }));
        }
        if calls.is_empty() && notes.is_empty() {
            return None;
        }
        let notes = json!({"contents": notes});
        Some(Box::pin(async move {
            let answers = futures::future::join_all(calls).await;
            let answers = answers.iter().flatten().chain([&notes]);
            answers.flat_map(hovers).collect()
        }))
    }

    /// The code lenses of extensions. `None` when nobody is asked.
    pub(crate) fn exthost_lenses(&self, id: DocId, cx: &App) -> Option<BoxFuture<'static, Lenses>> {
        let (on, uri, all) = self.exthost_for(id, Offer::CodeLens)?;
        let calls = all.into_iter().map(|p| {
            let args = vec![json!(p.handle), uri.clone()];
            let call = ask(&on.host, "$provideCodeLenses", args, cx);
            let handle = p.handle;
            async move { (handle, answered("code lenses", call).await) }
        });
        let calls: Vec<_> = calls.collect();
        Some(Box::pin(async move {
            let mut found = Lenses::default();
            for (handle, answer) in futures::future::join_all(calls).await {
                let Some(answer) = answer else { continue };
                found
                    .lists
                    .extend(answer["cacheId"].as_i64().map(|list| (handle, list)));
                let all = answer["lenses"].as_array().into_iter().flatten();
                found.all.extend(all.filter_map(|lens| {
                    Some(json!({
                        "range": dto::range_of(&lens["range"])?, "command": lens_command(lens),
                        "data": {OURS: {"handle": handle, "lens": lens}},
                    }))
                }));
            }
            found
        }))
    }

    /// The host keeps `lists` for a document from now on, and no older ones.
    pub(crate) fn exthost_keep_lenses(&mut self, id: DocId, lists: Vec<(i64, i64)>) {
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let old = if lists.is_empty() {
            on.lenses.remove(&id)
        } else {
            on.lenses.insert(id, lists)
        };
        for (handle, list) in old.into_iter().flatten() {
            let args = vec![json!(handle), json!(list)];
            on.tell("ExtHostLanguageFeatures", "$releaseCodeLenses", args);
        }
    }

    /// Asks for the command of a code lens of an extension. `None` when it is a server's.
    pub(crate) fn exthost_resolve_lens(
        &self,
        lens: &lsp::CodeLens,
        cx: &App,
    ) -> Option<BoxFuture<'static, Result<Value, RequestError>>> {
        let ours = ours(lens.data.as_ref())?;
        let args = vec![ours["handle"].clone(), ours["lens"].clone()];
        let host = &self.exthost.on()?.host;
        let call = ask(host, "$resolveCodeLens", args, cx);
        Some(Box::pin(async move {
            Ok(json!({"command": lens_command(&call.await?)}))
        }))
    }
}

/// Whether typing `c` asks provider `p`.
fn starts(p: &Provider, c: char) -> bool {
    let all = p.more["starts"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str).any(|t| t.chars().eq([c]))
}

/// `Hover`: one for each of its texts.
fn hovers(answer: &Value) -> Vec<(Hover, LinkTrust)> {
    let range = dto::range_of(&answer["range"]);
    let texts = answer["contents"].as_array().into_iter().flatten();
    let one = |text: &Value| {
        let trust = match &text["isTrusted"] {
            Value::Bool(true) => LinkTrust::All,
            Value::Object(only) => {
                let ids = only.get("enabledCommands").and_then(Value::as_array);
                let ids = ids.into_iter().flatten().filter_map(Value::as_str);
                LinkTrust::commands(&ids.collect::<Vec<_>>())
            }
            _ => LinkTrust::None,
        };
        let contents = lsp::HoverContents::Markup(markdown(text)?);
        Some((Hover { contents, range }, trust))
    };
    texts.filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(a: u32, b: u32) -> Value {
        dto::range(&lsp::Range::new(
            lsp::Position::new(0, a),
            lsp::Position::new(0, b),
        ))
    }

    #[test]
    fn a_suggestion_keeps_all_it_says() {
        let given = json!({"insert": at(0, 2), "replace": at(0, 5)});
        let w = word(&json!({"a": "image"}), &given, 3, true).unwrap();
        assert_eq!((&*w.label, w.kind), ("image", Some(Kind::PROPERTY)));
        let Some(lsp::CompletionTextEdit::InsertAndReplace(e)) = w.text_edit else {
            panic!("two ranges");
        };
        assert_eq!((&*e.new_text, e.replace.end.character), ("image", 5));
        assert!(w.command.is_none() && w.tags.is_none() && w.documentation.is_none());

        let w = word(
            &json!({
                "a": {"label": "from", "description": "base"}, "b": 28, "h": "FROM ${1}", "i": 5,
                "j": at(1, 2), "k": ". ", "m": [1], "n": "$9", "o": "run", "p": ["other"],
                "d": {"value": "*base*"}, "l": [{"range": at(0, 0), "text": "x"}], "x": [4, 0],
            }),
            &given,
            3,
            true,
        )
        .unwrap();
        assert_eq!(
            w.label_details.unwrap().description.as_deref(),
            Some("base")
        );
        assert_eq!(w.insert_text_format, Some(lsp::InsertTextFormat::SNIPPET));
        assert_eq!(w.insert_text_mode, Some(lsp::InsertTextMode::AS_IS));
        assert_eq!(w.commit_characters.unwrap(), [".", " "]);
        assert_eq!(w.command.unwrap().arguments.unwrap(), [json!("$9")]);
        assert_eq!(w.additional_text_edits.unwrap().len(), 1);
        assert_eq!(w.data.unwrap()[OURS]["id"], json!([4, 0]));
        assert!(
            matches!(w.text_edit, Some(lsp::CompletionTextEdit::Edit(e)) if e.range.start.character == 1)
        );
        assert!(
            word(&json!({"b": 1}), &given, 3, true).is_none(),
            "no label"
        );
    }

    #[test]
    fn a_hover_says_what_its_links_may_run() {
        let all = hovers(&json!({"range": at(0, 3), "contents": [
            {"value": "a"}, {"value": "b", "isTrusted": true}, {"other": 1},
            {"value": "c", "isTrusted": {"enabledCommands": ["x"]}}]}));
        let trust: Vec<_> = all.iter().map(|(_, t)| t.clone()).collect();
        assert_eq!(
            trust,
            [LinkTrust::None, LinkTrust::All, LinkTrust::commands(&["x"])]
        );
        assert!(all.iter().all(|(h, _)| h.range.is_some()));
        assert!(hovers(&Value::Null).is_empty());
    }

    #[test]
    fn a_lens_without_an_id_is_text() {
        let text = lens_command(&json!({"command": {"id": "", "title": "2 uses"}})).unwrap();
        assert_eq!((&*text.title, &*text.command), ("2 uses", ""));
        let run = json!({"command": {"id": "run", "title": "Run", "arguments": [1]}});
        assert_eq!(lens_command(&run).unwrap().command, "run");
        assert!(lens_command(&json!({})).is_none());
    }
}
