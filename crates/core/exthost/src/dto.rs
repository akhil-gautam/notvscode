//! VS Code's data as it crosses the connection, to and from the language server types the editor
//! works with. Theirs count lines and columns from 1, and columns in UTF-16 units; LSP's from 0,
//! in the same units.
use lsp_types::{
    CodeDescription, CreateFile, CreateFileOptions, DeleteFile, DeleteFileOptions, Diagnostic,
    DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag, DocumentChangeOperation,
    DocumentChanges, Location, NumberOrString, OneOf, OptionalVersionedTextDocumentIdentifier,
    Position, Range, RenameFile, RenameFileOptions, ResourceOp, TextDocumentContentChangeEvent,
    TextDocumentEdit, TextEdit, Uri, WorkspaceEdit,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

/// `UriComponents` of a file.
pub fn file_uri(path: &Path) -> Value {
    json!({"$mid": 1, "scheme": "file", "authority": "", "path": path.to_string_lossy()})
}

/// The file `UriComponents` name; `None` for what is no local file.
pub fn file_of(uri: &Value) -> Option<PathBuf> {
    let local = uri["scheme"] == "file" && uri["authority"].as_str().unwrap_or("").is_empty();
    let path = uri["path"].as_str().filter(|p| p.starts_with('/'))?;
    local.then(|| PathBuf::from(path))
}

/// `IRange`.
pub fn range(r: &Range) -> Value {
    json!({
        "startLineNumber": u64::from(r.start.line) + 1,
        "startColumn": u64::from(r.start.character) + 1,
        "endLineNumber": u64::from(r.end.line) + 1,
        "endColumn": u64::from(r.end.character) + 1,
    })
}

pub fn range_of(r: &Value) -> Option<Range> {
    // Extensions do send 0 and less for "the start", and huge numbers for "the end".
    let at = |key: &str| {
        let n = r[key]
            .as_i64()
            .or_else(|| r[key].as_f64().map(|f| f as i64))?;
        Some(u32::try_from((n - 1).max(0)).unwrap_or(u32::MAX))
    };
    Some(Range {
        start: Position::new(at("startLineNumber")?, at("startColumn")?),
        end: Position::new(at("endLineNumber")?, at("endColumn")?),
    })
}

fn uri_text(uri: &Value) -> Option<Uri> {
    let encode = |s: &str| {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    let part = |key: &str| uri[key].as_str().unwrap_or_default();
    let mut text = format!(
        "{}://{}{}",
        part("scheme"),
        part("authority"),
        encode(part("path"))
    );
    for (key, mark) in [("query", '?'), ("fragment", '#')] {
        if !part(key).is_empty() {
            text.push(mark);
            text.push_str(&encode(part(key)));
        }
    }
    Uri::from_str(&text).ok()
}

/// `IMarkerData`.
pub fn diagnostic(m: &Value) -> Option<Diagnostic> {
    let (code, page) = match &m["code"] {
        Value::String(s) => (Some(s.clone()), None),
        Value::Number(n) => (Some(n.to_string()), None),
        Value::Object(o) => {
            let value = o.get("value");
            let text = value.and_then(Value::as_str).map(str::to_string);
            let number = || Some(value?.as_i64()?.to_string());
            (text.or_else(number), o.get("target").and_then(uri_text))
        }
        _ => (None, None),
    };
    let related = m["relatedInformation"].as_array().into_iter().flatten();
    let related: Vec<DiagnosticRelatedInformation> = related
        .filter_map(|r| {
            Some(DiagnosticRelatedInformation {
                location: Location::new(uri_text(&r["resource"])?, range_of(r)?),
                message: r["message"].as_str()?.to_string(),
            })
        })
        .collect();
    let tags = m["tags"].as_array().into_iter().flatten();
    let tags: Vec<DiagnosticTag> = tags
        .filter_map(|t| match t.as_i64()? {
            1 => Some(DiagnosticTag::UNNECESSARY),
            2 => Some(DiagnosticTag::DEPRECATED),
            _ => None,
        })
        .collect();
    Some(Diagnostic {
        range: range_of(m)?,
        // `MarkerSeverity`.
        severity: Some(match m["severity"].as_i64() {
            Some(1) => DiagnosticSeverity::HINT,
            Some(2) => DiagnosticSeverity::INFORMATION,
            Some(4) => DiagnosticSeverity::WARNING,
            _ => DiagnosticSeverity::ERROR,
        }),
        code: code.map(NumberOrString::String),
        code_description: page.map(|href| CodeDescription { href }),
        source: m["source"].as_str().map(str::to_string),
        message: m["message"].as_str()?.to_string(),
        related_information: (!related.is_empty()).then_some(related),
        tags: (!tags.is_empty()).then_some(tags),
        data: None,
    })
}

/// `IPosition`.
pub fn position(at: Position) -> Value {
    json!({"lineNumber": u64::from(at.line) + 1, "column": u64::from(at.character) + 1})
}

/// What `$changeMany` says: the files, and all the problems its owner now has in each. Problems
/// of what is no file are left out.
pub fn marker_changes(entries: &Value) -> Vec<(PathBuf, Vec<Diagnostic>)> {
    let entries = entries.as_array().into_iter().flatten();
    entries
        .filter_map(|e| {
            let list = e[1].as_array().into_iter().flatten();
            Some((file_of(&e[0])?, list.filter_map(diagnostic).collect()))
        })
        .collect()
}

/// A list of `languages.TextEdit`; one that is not understood spoils them all, since half a
/// formatting is none.
pub fn text_edits(list: &Value) -> Option<Vec<TextEdit>> {
    if list.is_null() {
        return Some(Vec::new());
    }
    let edit = |e: &Value| {
        // An edit that only sets the line ends has no range that counts.
        Some(TextEdit::new(
            range_of(&e["range"])?,
            e["text"].as_str()?.to_string(),
        ))
    };
    list.as_array()?.iter().map(edit).collect()
}

/// `IWorkspaceEditDto`, and the version of each document it was made for. `None` when it has a
/// part that is no edit of text or files.
pub fn workspace_edit(dto: &Value) -> Option<(WorkspaceEdit, Vec<(PathBuf, i32)>)> {
    let mut versions: Vec<(PathBuf, i32)> = Vec::new();
    let mut steps = Vec::new();
    for e in dto["edits"].as_array()? {
        let options = &e["options"];
        let yes = |key: &str| options[key].as_bool();
        if let Some(edit) = e.get("textEdit") {
            let path = file_of(&e["resource"])?;
            if let Some(v) = e["versionId"].as_i64() {
                versions.push((path, i32::try_from(v).ok()?));
            }
            let text = edit["text"]
                .as_str()
                .or_else(|| edit["insertText"].as_str())?;
            let edit = TextEdit::new(range_of(&edit["range"])?, text.to_string());
            steps.push(DocumentChangeOperation::Edit(TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: uri_text(&e["resource"])?,
                    version: None,
                },
                edits: vec![OneOf::Left(edit)],
            }));
            continue;
        }
        if e.get("cellEdit").is_some() {
            return None;
        }
        let uri = |key: &str| file_of(&e[key]).and_then(|_| uri_text(&e[key]));
        let (old, new) = (uri("oldResource"), uri("newResource"));
        let op = match (old, new) {
            (Some(old_uri), Some(new_uri)) => ResourceOp::Rename(RenameFile {
                old_uri,
                new_uri,
                options: Some(RenameFileOptions {
                    overwrite: yes("overwrite"),
                    ignore_if_exists: yes("ignoreIfExists"),
                }),
                annotation_id: None,
            }),
            // A new file that has text from the start is not one of the editor's steps.
            (None, Some(_)) if !options["contents"].is_null() => return None,
            (None, Some(uri)) => ResourceOp::Create(CreateFile {
                uri,
                options: Some(CreateFileOptions {
                    overwrite: yes("overwrite"),
                    ignore_if_exists: yes("ignoreIfExists"),
                }),
                annotation_id: None,
            }),
            (Some(uri), None) => ResourceOp::Delete(DeleteFile {
                uri,
                options: Some(DeleteFileOptions {
                    recursive: yes("recursive"),
                    ignore_if_not_exists: yes("ignoreIfNotExists"),
                    annotation_id: None,
                }),
            }),
            (None, None) => return None,
        };
        steps.push(DocumentChangeOperation::Op(op));
    }
    let edit = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(steps)),
        ..WorkspaceEdit::default()
    };
    Some((edit, versions))
}

/// `ISerializedModelContentChangedEvent` for changes that are listed from the end of the text
/// backwards, each in the coordinates of the old text. `offset` gives a position's place in the
/// old text, in UTF-16 units.
pub fn content_changed(
    changes: &[TextDocumentContentChangeEvent],
    version: i32,
    eol: &str,
    offset: impl Fn(Position) -> usize,
) -> Value {
    let changes: Vec<Value> = changes
        .iter()
        .filter_map(|c| {
            let r = c.range?;
            let (from, to) = (offset(r.start), offset(r.end));
            Some(json!({
                "range": range(&r), "rangeOffset": from, "rangeLength": to.saturating_sub(from),
                "text": c.text,
            }))
        })
        .collect();
    json!({
        "changes": changes, "eol": eol, "versionId": version,
        "isUndoing": false, "isRedoing": false, "isFlush": false, "isEolChange": false,
        "detailedReasonsChangeLengths": [],
    })
}

/// How well a provider's `selector` fits the document at `uri` (`languageSelector.score`): 0 is
/// not at all.
pub fn score(selector: &Value, uri: &Value, language: &str) -> u32 {
    let filters = selector.as_array().into_iter().flatten();
    filters
        .map(|f| filter_score(f, uri, language))
        .max()
        .unwrap_or(0)
}

fn filter_score(filter: &Value, uri: &Value, language: &str) -> u32 {
    // A provider for notebooks alone has nothing for a file.
    if filter["notebookType"].is_string() {
        return 0;
    }
    let part = |key: &str| uri[key].as_str().unwrap_or_default();
    let path = Path::new(part("path"));
    let mut best = 0;
    for (key, is) in [("scheme", part("scheme")), ("language", language)] {
        match filter[key].as_str() {
            None => {}
            Some(v) if v == is => best = 10,
            Some("*") => best = best.max(5),
            Some(_) => return 0,
        }
    }
    let pattern = &filter["pattern"];
    let fits = match pattern {
        Value::Null => return best,
        Value::String(glob) => matches(glob, &path.to_string_lossy()),
        // `IRelativePattern`.
        _ => {
            let base = file_of(&pattern["baseUri"]);
            let base = base.or_else(|| pattern["base"].as_str().map(PathBuf::from));
            let inside = base.and_then(|b| Some(path.strip_prefix(b).ok()?.to_path_buf()));
            let glob = pattern["pattern"].as_str().unwrap_or_default();
            inside.is_some_and(|p| matches(glob, &p.to_string_lossy()))
        }
    };
    if fits { 10 } else { 0 }
}

/// VS Code's globs: `*` stays in one folder, `**` does not.
pub fn matches(glob: &str, path: &str) -> bool {
    if glob == path {
        return true;
    }
    let glob = globset::GlobBuilder::new(glob)
        .literal_separator(true)
        .build();
    glob.is_ok_and(|g| g.compile_matcher().is_match(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(a: u32, b: u32, c: u32, d: u32) -> Range {
        Range::new(Position::new(a, b), Position::new(c, d))
    }

    #[test]
    fn ranges_and_files_go_there_and_back() {
        let one = r(0, 4, 2, 0);
        assert_eq!(range(&one)["startLineNumber"], 1);
        assert_eq!(range_of(&range(&one)), Some(one));
        let odd =
            json!({"startLineNumber": 0, "startColumn": -3, "endLineNumber": 1e12, "endColumn": 1});
        assert_eq!(range_of(&odd), Some(r(0, 0, u32::MAX, 0)));
        assert_eq!(range_of(&json!({"startLineNumber": 1})), None);
        let path = Path::new("/a b/ü.js");
        assert_eq!(file_of(&file_uri(path)).as_deref(), Some(path));
        for other in [
            json!({"scheme": "untitled", "path": "/a"}),
            json!({"scheme": "file", "authority": "server", "path": "/a"}),
            json!({"scheme": "file", "path": "a"}),
            json!(null),
        ] {
            assert_eq!(file_of(&other), None, "{other}");
        }
    }

    #[test]
    fn a_marker_becomes_a_diagnostic_with_all_it_says() {
        let at =
            json!({"startLineNumber": 1, "startColumn": 7, "endLineNumber": 1, "endColumn": 13});
        let mut m = at.clone();
        m["message"] = json!("unused");
        m["severity"] = json!(4);
        m["source"] = json!("eslint");
        m["tags"] = json!([1, 9]);
        m["code"] = json!({"value": "no-unused-vars", "target": {"scheme": "https",
            "authority": "eslint.org", "path": "/docs/rules", "fragment": "x y"}});
        let mut near = at;
        near["message"] = json!("here");
        near["resource"] = file_uri(Path::new("/p q.js"));
        m["relatedInformation"] = json!([near, {"message": "nowhere"}]);
        let d = diagnostic(&m).unwrap();
        assert_eq!(d.range, r(0, 6, 0, 12));
        assert_eq!(d.severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(
            d.code,
            Some(NumberOrString::String("no-unused-vars".into()))
        );
        let page = d.code_description.unwrap().href;
        assert_eq!(page.as_str(), "https://eslint.org/docs/rules#x%20y");
        assert_eq!(d.tags, Some(vec![DiagnosticTag::UNNECESSARY]));
        let related = d.related_information.unwrap();
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].location.uri.as_str(), "file:///p%20q.js");

        let gone = json!([[file_uri(Path::new("/a")), null], [{"scheme": "git", "path": "/b"}, [m]],
            [file_uri(Path::new("/c")), [m, {"message": "no range"}]]]);
        let got = marker_changes(&gone);
        let counts: Vec<(&str, usize)> = got
            .iter()
            .map(|(p, d)| (p.to_str().unwrap(), d.len()))
            .collect();
        assert_eq!(counts, [("/a", 0), ("/c", 1)]);
    }

    #[test]
    fn edits_are_taken_whole_or_not_at_all() {
        let good = json!({"range": range(&r(0, 0, 0, 1)), "text": "x"});
        assert_eq!(
            text_edits(&json!([good])).unwrap(),
            [TextEdit::new(r(0, 0, 0, 1), "x".into())]
        );
        assert_eq!(text_edits(&json!(null)), Some(Vec::new()));
        assert_eq!(text_edits(&json!([good, {"text": "y"}])), None);
    }

    #[test]
    fn a_workspace_edit_keeps_its_steps_and_versions() {
        let (a, b) = (file_uri(Path::new("/a")), file_uri(Path::new("/b")));
        let text = json!({"resource": a, "versionId": 3,
            "textEdit": {"range": range(&r(0, 0, 0, 1)), "text": "x"}});
        let all = json!({"edits": [text, {"oldResource": a, "newResource": b},
            {"newResource": a, "options": {"ignoreIfExists": true}}, {"oldResource": b}]});
        let (edit, versions) = workspace_edit(&all).unwrap();
        assert_eq!(versions, [(PathBuf::from("/a"), 3)]);
        let Some(DocumentChanges::Operations(steps)) = edit.document_changes else {
            panic!("no steps");
        };
        use DocumentChangeOperation::{Edit, Op};
        assert!(matches!(
            &*steps,
            [
                Edit(_),
                Op(ResourceOp::Rename(_)),
                Op(ResourceOp::Create(_)),
                Op(ResourceOp::Delete(_))
            ]
        ));
        for no in [
            json!({"cellEdit": {}, "resource": a}),
            json!({}),
            json!({"oldResource": {"scheme": "x", "path": "/a"}}),
            json!({"newResource": a, "options": {"contents": {"type": "base64"}}}),
        ] {
            assert!(workspace_edit(&json!({"edits": [no]})).is_none(), "{no}");
        }
    }

    #[test]
    fn a_change_says_where_it_was_in_the_old_text() {
        let change = TextDocumentContentChangeEvent {
            range: Some(r(1, 0, 1, 2)),
            range_length: None,
            text: "new".into(),
        };
        let e = content_changed(&[change], 7, "\n", |p| (p.line * 10 + p.character) as usize);
        assert_eq!(e["versionId"], 7);
        let c = &e["changes"][0];
        assert_eq!(
            (&c["rangeOffset"], &c["rangeLength"]),
            (&json!(10), &json!(2))
        );
        assert_eq!(c["range"]["startLineNumber"], 2);
    }

    #[test]
    fn a_selector_fits_by_language_scheme_and_pattern() {
        let uri = &file_uri(Path::new("/w/src/a.test.js"));
        let of = |s: Value| score(&json!([s]), uri, "javascript");
        assert_eq!(of(json!({"language": "javascript"})), 10);
        assert_eq!(of(json!({"language": "*"})), 5);
        assert_eq!(of(json!({"language": "css"})), 0);
        assert_eq!(
            of(json!({"language": "javascript", "scheme": "untitled"})),
            0
        );
        assert_eq!(of(json!({"pattern": "**/*.js"})), 10);
        assert_eq!(of(json!({"pattern": "*.js"})), 0, "the whole path counts");
        assert_eq!(
            of(json!({"pattern": "**/*.{ts,js}", "language": "javascript"})),
            10
        );
        assert_eq!(
            of(json!({"pattern": {"base": "/w", "pattern": "src/*.js"}})),
            10
        );
        assert_eq!(
            of(json!({"pattern": {"base": "/other", "pattern": "**"}})),
            0
        );
        assert_eq!(of(json!({"pattern": "[", "language": "javascript"})), 0);
        assert_eq!(
            of(json!({"notebookType": "*", "language": "javascript"})),
            0
        );
        let many = json!([{"language": "css"}, {"language": "*"}, {"language": "javascript"}]);
        assert_eq!(score(&many, uri, "javascript"), 10, "the best of them");
        assert_eq!(score(&json!(null), uri, "javascript"), 0);
        let new = json!({"scheme": "untitled", "path": "Untitled-1"});
        let any = json!([{"language": "sql", "scheme": "untitled"}]);
        assert_eq!((score(&any, &new, "sql"), score(&any, uri, "sql")), (10, 0));
    }
}
