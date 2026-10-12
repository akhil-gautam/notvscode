//! The fake server over in-process pipes and as a real process.
use nv_fake_lsp::{CRASH_EXIT_CODE, InProcess, Options, in_process, read_message, write_message};
use serde_json::{Value, json};
use std::io::BufReader;

struct Client {
    server: InProcess,
    reader: BufReader<std::io::PipeReader>,
    next: i64,
    /// Notifications and requests from the server, in order.
    inbox: Vec<Value>,
}

impl Client {
    fn new(options: Options) -> Client {
        let server = in_process(options).unwrap();
        let reader = BufReader::new(server.stdout.try_clone().unwrap());
        Client {
            server,
            reader,
            next: 0,
            inbox: Vec::new(),
        }
    }

    fn send(&mut self, msg: Value) {
        write_message(&mut self.server.stdin, &msg).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Send a request and read until its response; other messages go to the inbox.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let msg = read_message(&mut self.reader).unwrap().expect("a reply");
            if msg.get("id") == Some(&json!(id)) && msg.get("method").is_none() {
                return msg;
            }
            self.inbox.push(msg);
        }
    }

    /// The next message from the server that has `method`.
    fn next_message(&mut self, method: &str) -> Value {
        if let Some(i) = self.inbox.iter().position(|m| m["method"] == method) {
            return self.inbox.remove(i);
        }
        loop {
            let msg = read_message(&mut self.reader).unwrap().expect("a message");
            if msg["method"] == method {
                return msg;
            }
            self.inbox.push(msg);
        }
    }

    fn initialize(&mut self) -> Value {
        let reply = self.request("initialize", json!({"capabilities": {}}));
        self.notify("initialized", json!({}));
        reply
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "fake", "version": 1, "text": text}}),
        );
    }

    fn text(&mut self, uri: &str) -> Value {
        self.request("fake/documentText", json!({"uri": uri}))["result"].clone()
    }
}

const URI: &str = "file:///ws/a.fake";

fn pos(line: u32, character: u32) -> Value {
    json!({"line": line, "character": character})
}

#[test]
fn initialize_reports_every_capability() {
    let mut c = Client::new(Options::default());
    let caps = c.initialize()["result"]["capabilities"].clone();
    assert_eq!(caps["textDocumentSync"]["change"], 2);
    for key in [
        "completionProvider",
        "hoverProvider",
        "definitionProvider",
        "renameProvider",
        "codeActionProvider",
        "semanticTokensProvider",
        "workspaceSymbolProvider",
    ] {
        assert!(!caps[key].is_null(), "{key}");
    }
    let bare = Client::new(Options::from_args(&["--bare", "--full-sync"])).initialize();
    let caps = &bare["result"]["capabilities"];
    assert_eq!(caps["textDocumentSync"]["change"], 1);
    assert!(caps["hoverProvider"].is_null());
}

#[test]
fn the_server_asks_for_configuration_and_reports_progress() {
    let mut c = Client::new(Options::default());
    c.initialize();
    let req = c.next_message("workspace/configuration");
    assert_eq!(req["params"]["items"][0]["section"], "fake");
    c.send(json!({"jsonrpc": "2.0", "id": req["id"], "result": [{"answer": 42}]}));
    let log = c.next_message("window/logMessage");
    assert_eq!(log["params"]["message"], "configuration: [{\"answer\":42}]");
    assert_eq!(
        c.next_message("$/progress")["params"]["value"]["kind"],
        "begin"
    );
}

#[test]
fn incremental_changes_keep_the_servers_copy_in_sync() {
    let mut c = Client::new(Options::default());
    c.initialize();
    c.open(URI, "let x = 1;\r\n😀 error\n");
    let d = c.next_message("textDocument/publishDiagnostics");
    assert_eq!(d["params"]["diagnostics"][0]["message"], "found error");
    assert_eq!(d["params"]["diagnostics"][0]["range"]["start"], pos(1, 3));
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": [
            {"range": {"start": pos(1, 3), "end": pos(1, 8)}, "text": "fine"},
            {"range": {"start": pos(0, 4), "end": pos(0, 5)}, "text": "value"}
        ]}),
    );
    assert_eq!(c.text(URI), "let value = 1;\r\n😀 fine\n");
    let d = c.next_message("textDocument/publishDiagnostics");
    assert_eq!(d["params"]["version"], 2);
    assert_eq!(d["params"]["diagnostics"], json!([]));
}

#[test]
fn features_answer_from_the_words() {
    let mut c = Client::new(Options::default());
    c.initialize();
    c.open(URI, "fn add(a, b) {}\nlet sum = add(1, 2);\n");
    let at = |p: Value| json!({"textDocument": {"uri": URI}, "position": p});
    let def = c.request("textDocument/definition", at(pos(1, 11)));
    assert_eq!(def["result"][0]["range"]["start"], pos(0, 3));
    let refs = c.request(
        "textDocument/references",
        json!({"textDocument": {"uri": URI}, "position": pos(0, 4),
            "context": {"includeDeclaration": false}}),
    );
    assert_eq!(refs["result"].as_array().unwrap().len(), 1);
    let hover = c.request("textDocument/hover", at(pos(1, 12)));
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("fn add(a, b) {}")
    );
    let sig = c.request("textDocument/signatureHelp", at(pos(1, 17)));
    assert_eq!(sig["result"]["activeParameter"], 1);
    let rename = c.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": URI}, "position": pos(0, 4), "newName": "plus"}),
    );
    assert_eq!(
        rename["result"]["changes"][URI].as_array().unwrap().len(),
        2
    );
    let bad = c.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": URI}, "position": pos(0, 4), "newName": "bad"}),
    );
    assert_eq!(bad["error"]["code"], -32803);
    let tokens = c.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": URI}}),
    );
    // `fn` keyword, then `add` a function declaration, at relative positions.
    assert_eq!(
        tokens["result"]["data"].as_array().unwrap()[..10],
        [0, 0, 2, 0, 0, 0, 3, 3, 1, 1]
    );
    let symbols = c.request("workspace/symbol", json!({"query": "ad"}));
    assert_eq!(symbols["result"][0]["name"], "add");
}

#[test]
fn inlay_hints_cover_lets_and_calls_inside_the_range_and_resolve() {
    let mut c = Client::new(Options::default());
    let caps = c.initialize()["result"]["capabilities"].clone();
    assert_eq!(caps["inlayHintProvider"], json!({"resolveProvider": true}));
    c.open(URI, "struct Num\nlet x = 1;\nfn go(a)\ngo(2)\n");
    let all = c.request(
        "textDocument/inlayHint",
        json!({"textDocument": {"uri": URI}, "range": {"start": pos(0, 0), "end": pos(9, 0)}}),
    );
    let hints = all["result"].as_array().unwrap();
    assert_eq!(hints.len(), 2, "{hints:?}");
    assert_eq!(hints[0]["position"], json!(pos(1, 5)));
    assert_eq!(hints[0]["kind"], 1);
    assert_eq!(hints[0]["textEdits"][0]["newText"], ": Num");
    assert_eq!(hints[1]["position"], json!(pos(3, 3)));
    assert_eq!(hints[1]["label"], "arg:");
    // Only what the range holds.
    let some = c.request(
        "textDocument/inlayHint",
        json!({"textDocument": {"uri": URI}, "range": {"start": pos(3, 0), "end": pos(3, 9)}}),
    );
    assert_eq!(some["result"].as_array().unwrap().len(), 1);
    // Resolve names the type's location and adds a tooltip.
    let resolved = c.request("inlayHint/resolve", hints[0].clone());
    assert_eq!(
        resolved["result"]["label"][1]["location"]["range"]["start"],
        json!(pos(0, 7))
    );
    assert_eq!(resolved["result"]["tooltip"]["value"], "resolved x");
    // Without a definition of the type, the part gets a command the server executes.
    let mut c2 = Client::new(Options::default());
    c2.initialize();
    c2.open(URI, "let y = 1;\n");
    let other = c2.request(
        "textDocument/inlayHint",
        json!({"textDocument": {"uri": URI}, "range": {"start": pos(0, 0), "end": pos(1, 0)}}),
    );
    let resolved = c2.request("inlayHint/resolve", other["result"][0].clone());
    assert_eq!(
        resolved["result"]["label"][1]["command"]["command"],
        "fake.applyEdit"
    );
    assert_eq!(resolved["result"]["label"][0].get("command"), None);
    // The log has every request.
    let logs: Vec<String> = std::iter::from_fn(|| {
        c.inbox
            .iter()
            .position(|m| m["method"] == "window/logMessage")
            .map(|i| {
                c.inbox.remove(i)["params"]["message"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
    })
    .collect();
    assert!(logs.contains(&"inlayHint 0:0-9:0".to_string()), "{logs:?}");
    assert!(logs.contains(&"inlayHint 3:0-3:9".to_string()), "{logs:?}");
    assert!(
        logs.contains(&"inlayHint/resolve : Num".to_string()),
        "{logs:?}"
    );
    // The refresh command asks the client; the option leaves the provider out.
    let reply = c.request(
        "workspace/executeCommand",
        json!({"command": "fake.refreshInlayHints"}),
    );
    assert!(reply["error"].is_null());
    let refresh = c.next_message("workspace/inlayHint/refresh");
    assert!(!refresh["id"].is_null());
    let none = Client::new(Options::from_args(&["--no-inlay-hint-provider"])).initialize();
    assert!(none["result"]["capabilities"]["inlayHintProvider"].is_null());
}

#[test]
fn semantic_token_deltas_splice_the_last_result() {
    let mut c = Client::new(Options::default());
    c.initialize();
    c.open(URI, "fn add() {}\nlet x = 1;\n");
    let full = c.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": URI}}),
    );
    let id = full["result"]["resultId"].clone();
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": [
            {"range": {"start": pos(1, 0), "end": pos(1, 0)}, "text": "fn go() {}\n"}
        ]}),
    );
    let delta = c.request(
        "textDocument/semanticTokens/full/delta",
        json!({"textDocument": {"uri": URI}, "previousResultId": id}),
    );
    // The two new tokens (`fn`, `go`) go in after `fn add`'s two.
    let edits = delta["result"]["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["start"], 10);
    assert_ne!(delta["result"]["resultId"], id);
    // An unknown previous result gets the full tokens.
    let stale = c.request(
        "textDocument/semanticTokens/full/delta",
        json!({"textDocument": {"uri": URI}, "previousResultId": "nope"}),
    );
    assert!(stale["result"]["data"].is_array());
}

#[test]
fn a_lazy_code_action_gets_its_edit_from_resolve() {
    let mut c = Client::new(Options::default());
    c.initialize();
    c.open(URI, "let lazy = 1;\n");
    let range = json!({"start": pos(0, 5), "end": pos(0, 5)});
    let actions = c.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": URI}, "range": range, "context": {"diagnostics": []}}),
    );
    let lazy = actions["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "Extract 'lazy'")
        .expect("the lazy action")
        .clone();
    assert!(lazy["edit"].is_null());
    let resolved = c.request("codeAction/resolve", lazy);
    let edit = &resolved["result"]["edit"]["changes"][URI][0];
    assert_eq!(edit["newText"], "extracted");
    assert_eq!(edit["range"]["start"], pos(0, 4));
    assert_eq!(edit["range"]["end"], pos(0, 8));
}

#[test]
fn execute_command_waits_for_the_applied_edit() {
    let mut c = Client::new(Options::default());
    c.initialize();
    c.open(URI, "x\n");
    c.next += 1;
    let id = c.next;
    c.send(
        json!({"jsonrpc": "2.0", "id": id, "method": "workspace/executeCommand",
        "params": {"command": "fake.applyEdit", "arguments": [URI]}}),
    );
    let apply = c.next_message("workspace/applyEdit");
    assert_eq!(apply["params"]["label"], "Fake Edit");
    c.send(json!({"jsonrpc": "2.0", "id": apply["id"], "result": {"applied": true}}));
    loop {
        let msg = read_message(&mut c.reader).unwrap().unwrap();
        if msg["id"] == id {
            assert_eq!(msg["result"]["applied"], true);
            break;
        }
    }
}

#[test]
fn crash_on_a_word_and_exit_codes() {
    let mut c = Client::new(Options::from_args(&["--crash-on", "boom"]));
    c.initialize();
    c.open(URI, "fine\n");
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": [{"text": "boom"}]}),
    );
    assert_eq!(c.server.thread.join().unwrap(), CRASH_EXIT_CODE);

    let mut c = Client::new(Options::default());
    c.initialize();
    c.request("shutdown", Value::Null);
    c.notify("exit", Value::Null);
    assert_eq!(c.server.thread.join().unwrap(), 0);
}

#[test]
fn the_binary_speaks_over_stdio() {
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_nv-fake-lsp"))
        .args(["--stderr", "fake server starting"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    write_message(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"capabilities": {}}}),
    )
    .unwrap();
    let reply = read_message(&mut stdout).unwrap().unwrap();
    assert_eq!(reply["result"]["serverInfo"]["name"], "fake");
    write_message(&mut stdin, &json!({"jsonrpc": "2.0", "method": "exit"})).unwrap();
    let out = child.wait_with_output().unwrap();
    // `exit` without `shutdown` exits with 1, as the LSP spec says.
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "fake server starting\n"
    );
}

#[test]
fn code_lenses_sit_on_fn_names_and_resolve_to_commands() {
    let mut c = Client::new(Options::default());
    let caps = c.initialize()["result"]["capabilities"].clone();
    assert_eq!(caps["codeLensProvider"], json!({"resolveProvider": true}));
    c.open(URI, "fn go(a)\ngo(2)\nfn plain()\nfn bad()\nfn empty()\n");
    let all = c.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": URI}}),
    );
    let lenses = all["result"].as_array().unwrap();
    assert_eq!(lenses.len(), 4, "{lenses:?}");
    assert_eq!(lenses[0]["range"]["start"], json!(pos(0, 3)));
    assert!(lenses[0].get("command").is_none());
    let go = c.request("codeLens/resolve", lenses[0].clone());
    assert_eq!(go["result"]["command"]["title"], "2 references");
    assert_eq!(go["result"]["command"]["command"], "fake.applyEdit");
    let plain = c.request("codeLens/resolve", lenses[1].clone());
    assert_eq!(plain["result"]["command"]["command"], "");
    let bad = c.request("codeLens/resolve", lenses[2].clone());
    assert_eq!(bad["result"]["command"]["command"], "no.such.command");
    let empty = c.request("codeLens/resolve", lenses[3].clone());
    assert!(empty["result"].get("command").is_none());
}

#[test]
fn folding_selection_and_on_type_answers() {
    let mut c = Client::new(Options::default());
    let caps = c.initialize()["result"]["capabilities"].clone();
    assert_eq!(caps["foldingRangeProvider"], json!(true));
    assert_eq!(
        caps["documentOnTypeFormattingProvider"],
        json!({"firstTriggerCharacter": ";", "moreTriggerCharacter": ["}", "\n"]})
    );
    c.open(URI, "// a\n// b\nfn f() {\n  x\n  y\n}\nlet a ;\n");
    let fold = c.request(
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": URI}}),
    );
    let r = fold["result"].as_array().unwrap();
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r.contains(&json!({"startLine": 0, "endLine": 1, "kind": "comment"})));
    assert!(r.contains(&json!({"startLine": 2, "endLine": 4})));
    let sel = c.request(
        "textDocument/selectionRange",
        json!({"textDocument": {"uri": URI}, "positions": [pos(6, 5)]}),
    );
    let chain = &sel["result"][0];
    assert_eq!(chain["range"]["start"], json!(pos(6, 4)));
    assert_eq!(chain["parent"]["range"]["start"], json!(pos(6, 0)));
    assert_eq!(
        chain["parent"]["parent"]["range"]["start"],
        json!(pos(0, 0))
    );
    let edits = c.request(
        "textDocument/onTypeFormatting",
        json!({"textDocument": {"uri": URI}, "position": pos(6, 8), "ch": ";",
            "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(edits["result"][0]["range"]["start"], json!(pos(6, 5)));
    assert_eq!(edits["result"][0]["range"]["end"], json!(pos(6, 6)));
    assert_eq!(edits["result"][0]["newText"], "");
}

#[test]
fn links_are_link_tokens_with_targets_resolved_lazily() {
    let mut c = Client::new(Options::default());
    let caps = c.initialize()["result"]["capabilities"].clone();
    assert_eq!(
        caps["documentLinkProvider"],
        json!({"resolveProvider": true})
    );
    c.open(
        URI,
        "see link:file and link:lazy\nlink:web link:bad link:gone\n",
    );
    let all = c.request(
        "textDocument/documentLink",
        json!({"textDocument": {"uri": URI}}),
    );
    let links = all["result"].as_array().unwrap();
    assert_eq!(links.len(), 5, "{links:?}");
    assert_eq!(links[0]["range"]["start"], json!(pos(0, 4)));
    assert_eq!(links[0]["range"]["end"], json!(pos(0, 13)));
    assert_eq!(links[0]["target"], format!("{URI}#L3,2"));
    assert_eq!(links[0]["tooltip"], "Open the file");
    assert!(links[1].get("target").is_none());
    assert_eq!(links[2]["target"], "https://example.com/");
    assert_eq!(links[3]["target"], "not a uri");
    let lazy = c.request("documentLink/resolve", links[1].clone());
    assert_eq!(lazy["result"]["target"], format!("{URI}#L1"));
    let gone = c.request("documentLink/resolve", links[4].clone());
    assert!(gone["result"].get("target").is_none());
}
