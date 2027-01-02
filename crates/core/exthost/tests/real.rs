//! VS Code's own extension host with real extensions. Run by hand, since it needs them on disk:
//! `NV_EXTHOST_TRIAL=<folder with host/, exts/, project/ and home/> cargo test -p nv_exthost
//! --test real -- --ignored`.
use futures::executor::block_on;
use nv_exthost::{Arg, Event, Host, Launch, Reply, VERSION};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn uri(p: &Path) -> Value {
    json!({"$mid": 1, "scheme": "file", "authority": "", "path": p})
}

fn extension(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join("package.json")).unwrap();
    let mut d: Value = serde_json::from_str(&text).unwrap();
    let id = format!(
        "{}.{}",
        d["publisher"].as_str().unwrap(),
        d["name"].as_str().unwrap()
    );
    d["id"] = json!(id);
    d["identifier"] = json!({"value": id, "_lower": id.to_lowercase()});
    d["extensionLocation"] = uri(dir);
    d["isBuiltin"] = json!(false);
    d["targetPlatform"] = json!("undefined");
    d
}

/// A setting's default: without one of its own, the empty value of its type, as in VS Code.
fn default_of(schema: &Value) -> Value {
    if let Some(v) = schema.get("default") {
        return v.clone();
    }
    let kind = &schema["type"];
    match kind.as_str().or_else(|| kind[0].as_str()) {
        Some("boolean") => json!(false),
        Some("integer" | "number") => json!(0),
        Some("string") => json!(""),
        Some("array") => json!([]),
        Some("object") => json!({}),
        _ => Value::Null,
    }
}

/// The default settings of `exts`, as the nested objects VS Code sends.
fn defaults(exts: &[Value]) -> Value {
    let (mut contents, mut keys) = (json!({}), Vec::new());
    for e in exts {
        let c = &e["contributes"]["configuration"];
        let parts = c.as_array().cloned().unwrap_or_else(|| vec![c.clone()]);
        for (key, schema) in parts
            .iter()
            .filter_map(|p| p["properties"].as_object())
            .flatten()
        {
            let mut at = &mut contents;
            for part in key.split('.') {
                if !at.is_object() {
                    *at = json!({});
                }
                at = &mut at[part];
            }
            *at = default_of(schema);
            keys.push(key.clone());
        }
    }
    json!({"contents": contents, "keys": keys, "overrides": []})
}

#[test]
#[ignore = "needs the extension host and extensions on disk"]
fn prettier_formats_and_eslint_finds_the_mistakes() {
    let trial = PathBuf::from(std::env::var_os("NV_EXTHOST_TRIAL").expect("NV_EXTHOST_TRIAL"));
    let project = trial.join("project");
    let file = project.join("src/bad.js");
    let exts: Vec<Value> = ["esbenp.prettier-vscode", "dbaeumer.vscode-eslint"]
        .iter()
        .map(|n| extension(&trial.join("exts").join(n).join("extension")))
        .collect();
    let ids: Vec<&Value> = exts.iter().map(|e| &e["identifier"]).collect();
    let events_of: serde_json::Map<String, Value> = exts
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap().into(),
                e["activationEvents"].clone(),
            )
        })
        .collect();
    let home = trial.join("home");
    let init = json!({
        "version": VERSION, "quality": "stable", "parentPid": std::process::id(),
        "environment": {
            "appName": "notvscode", "appHost": "desktop", "appLanguage": "en",
            "appUriScheme": "notvscode", "appRoot": uri(&trial.join("host")),
            "globalStorageHome": uri(&home.join("globalStorage")),
            "workspaceStorageHome": uri(&home.join("workspaceStorage")),
        },
        "workspace": {"id": "trial", "name": "project"},
        "remote": {"isRemote": false, "connectionData": null},
        "consoleForward": {"includeStack": false, "logNative": false},
        "extensions": {"versionId": 1, "allExtensions": exts, "activationEvents": events_of, "myExtensions": ids},
        "telemetryInfo": {"sessionId": "", "machineId": "", "sqmId": "", "devDeviceId": "", "firstSessionDate": ""},
        "logLevel": 3, "loggers": [], "logsLocation": uri(&trial.join("logs")),
        "autoStart": true, "uiKind": 1,
    });
    let began = Instant::now();
    let (host, events) = Host::start(Launch {
        node: trial.join("host/node"),
        root: trial.join("host"),
        cwd: project.clone(),
        env: vec![
            ("HOME".into(), home.into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("TMPDIR".into(), std::env::temp_dir().into()),
        ],
        init,
    })
    .unwrap();
    println!("ready after {:?}", began.elapsed());

    let empty = json!({"contents": {}, "keys": [], "overrides": []});
    let config = json!({
        "defaults": defaults(&exts), "policy": empty, "application": empty, "userLocal": empty,
        "userRemote": empty, "workspace": empty, "folders": [], "configurationScopes": [],
    });
    let tell = |actor: &str, method: &str, args: Vec<Value>| {
        drop(host.call(actor, method, args.into_iter().map(Arg::Json).collect()));
    };
    tell(
        "ExtHostConfiguration",
        "$initializeConfiguration",
        vec![config],
    );
    let folder = json!({"uri": uri(&project), "name": "project", "index": 0});
    let workspace = json!({"id": "trial", "name": "project", "folders": [folder]});
    tell(
        "ExtHostWorkspace",
        "$initializeWorkspace",
        vec![workspace, json!(true)],
    );
    let text = std::fs::read_to_string(&file).unwrap();
    let document = json!({
        "uri": uri(&file), "versionId": 1, "lines": text.split('\n').collect::<Vec<_>>(),
        "EOL": "\n", "languageId": "javascript", "isDirty": false, "encoding": "utf8",
    });
    // ESLint checks only what an editor shows.
    let start = json!({
        "selectionStartLineNumber": 1, "selectionStartColumn": 1,
        "positionLineNumber": 1, "positionColumn": 1,
    });
    let editor = json!({
        "id": "e1", "documentUri": uri(&file), "selections": [start], "visibleRanges": [],
        "options": {"tabSize": 2, "indentSize": 2, "originalIndentSize": 2, "insertSpaces": true,
            "cursorStyle": 1, "lineNumbers": 1},
        "editorPosition": 0,
    });
    let delta = json!({
        "addedDocuments": [document], "addedEditors": [editor], "newActiveEditor": "e1",
    });
    tell(
        "ExtHostDocumentsAndEditors",
        "$acceptDocumentsAndEditorsDelta",
        vec![delta],
    );

    let (mut formatters, mut problems, mut formatted) = (Vec::new(), Vec::new(), None);
    let limit = Instant::now() + Duration::from_secs(20);
    while problems.is_empty() || formatted.is_none() {
        assert!(Instant::now() < limit, "{problems:?} {formatted:?}");
        // The formatter of a file's language comes after the one of Prettier's own files.
        if let Some(handle) = formatters.pop() {
            let options = json!({"tabSize": 2, "insertSpaces": true});
            let args = [json!(handle), uri(&file), options].map(Arg::Json).to_vec();
            let (_, edits) = host.call_cancellable(
                "ExtHostLanguageFeatures",
                "$provideDocumentFormattingEdits",
                args,
            );
            if let Ok(Reply::Json(edits)) = block_on(edits) {
                formatted = edits[0]["text"].as_str().map(str::to_string);
            }
        }
        let Ok(event) = events.try_recv() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let Event::Request(r) = event else {
            panic!("the host ended");
        };
        let reply = match &*r.method {
            "$registerDocumentFormattingSupport" => {
                formatters.push(r.args[0].json().clone());
                Reply::Empty
            }
            "$changeMany" => {
                for entry in r.args[1].json().as_array().unwrap() {
                    let found = entry[1].as_array().cloned().unwrap_or_default();
                    problems.extend(
                        found
                            .iter()
                            .map(|m| m["message"].as_str().unwrap().to_string()),
                    );
                }
                Reply::Empty
            }
            "$stat" => {
                let path = r.args[0].json()["path"].as_str().unwrap().to_string();
                match std::fs::metadata(path) {
                    Ok(m) => {
                        let kind = if m.is_dir() { 2 } else { 1 };
                        Reply::Json(json!({"type": kind, "ctime": 0, "mtime": 0, "size": m.len()}))
                    }
                    Err(_) => Reply::Error(Some(json!({
                        "$isError": true, "name": "EntryNotFound (FileSystemError)",
                        "message": "not found", "stack": "",
                    }))),
                }
            }
            "$readFile" => {
                let path = r.args[0].json()["path"].as_str().unwrap().to_string();
                std::fs::read(path).map_or(Reply::Error(None), Reply::Bytes)
            }
            "$getTools" | "$getKeys" | "$getCommands" => Reply::Json(json!([])),
            _ => Reply::Empty,
        };
        r.responder.reply(reply);
    }
    println!("both done after {:?}", began.elapsed());
    assert_eq!(
        problems,
        [
            "'unused' is assigned a value but never used.",
            "Expected '===' and instead saw '=='.",
            "'missing' is not defined.",
        ]
    );
    assert!(
        formatted
            .unwrap()
            .contains("function add(a, b) {\n  return a == b ? missing : [a, b];")
    );
}
