//! A scripted language server for tests: a tiny "word language" over LSP stdio framing.
//!
//! Words are `[A-Za-z_][A-Za-z0-9_]*`. `fn NAME`, `let NAME`, `type NAME` and `struct NAME`
//! define NAME; `impl NAME` implements it. The server keeps every open document's text
//! (applying incremental or full changes with its own UTF-16 arithmetic, independent of the
//! client's) and answers from it:
//!
//! - diagnostics: every `error`, `warning`, `info` and `hint` word, `unused` (a hint tagged
//!   unnecessary) and `deprecated` (a warning tagged deprecated);
//! - definition / declaration (the defining words), type definition (`type`/`struct` only),
//!   implementation (`impl NAME`), references (every occurrence), document highlights;
//! - hover (the defining line), completion (keywords, the documents' words, `Imported`
//!   whose resolve adds an import, a snippet; after `.` three methods committed by `(`)
//!   with resolve, signature help inside `NAME(` (two overloads for `over…`), prepare
//!   rename and
//!   rename, formatting (trailing whitespace), code actions (`lazy`'s edit comes from
//!   `codeAction/resolve`; on `bad` and `fail` a quick fix that runs `no.such.command` or
//!   `fake.fail`), `fake.applyEdit`, semantic
//!   tokens (full, and deltas against the last result), workspace symbols;
//! - inlay hints in the requested range: after each `let NAME` a type hint `: Num` (label
//!   parts, `kind` 1, `textEdits` inserting it; `inlayHint/resolve` adds a tooltip and the
//!   location of `Num`'s `struct` or `type`; without one the part gets the command
//!   `fake.applyEdit`, or `no.such.command` for a hint named `bad`), and after each
//!   `NAME(` that is not a definition a parameter hint `arg:` (a string label, `kind` 2,
//!   `paddingRight`). Every request is logged as `inlayHint SL:SC-EL:EC` and every resolve as
//!   `inlayHint/resolve LABEL`. The command `fake.refreshInlayHints` sends
//!   `workspace/inlayHint/refresh`, and `fake.renameHints [LINE...]` (run directly; not
//!   advertised) labels the type hints on those lines `Num2` and sends it too;
//! - code lenses: one unresolved lens (data `{name, uri}`, no command) on the name of every
//!   `fn`; `codeLens/resolve` gives it the command `N references` (`fake.applyEdit`; for a
//!   function named `bad` the command `no.such.command`, for `plain` a title with no command
//!   id, for `fail` `fake.fail`, which the server lists and answers with an error, for `empty` no command at all). Logged as `codeLens` and `codeLens/resolve NAME`;
//!   `fake.refreshCodeLenses` sends `workspace/codeLens/refresh`;
//! - document links: every `link:WORD` token. `link:file` targets the document at `#L3,2`
//!   (with a tooltip), `link:web` an https URL, `link:lazy` has no target until
//!   `documentLink/resolve` gives it the document at `#L1`, `link:cmd` runs
//!   `fake.args` with the arguments `[1, "a"]`, `link:gone` never gets one,
//!   `link:bad` has a target that is no URI. Logged as `documentLink` and
//!   `documentLink/resolve WORD`;
//! - folding ranges: each `{` that closes on a later line folds up to the line before its
//!   `}`; two or more `//` lines in a row fold as `comment`. Logged as `foldingRange`;
//!   `fake.refreshFoldingRanges` sends `workspace/foldingRange/refresh`;
//! - selection ranges: per position the word, the line, the whole document; logged as
//!   `selectionRange L:C,L:C`;
//! - on-type formatting (first trigger `;`, more `}` and a newline): removes the spaces
//!   before the typed character; logged as `onTypeFormatting CH L:C`;
//! - every `workspace/executeCommand` is logged as `executeCommand NAME`;
//! - `fake/documentText` returns its copy of a document, so tests can check sync.
//!
//! Options (command-line arguments): `--full-sync`, `--bare` (text sync only),
//! `--no-diagnostics`, `--no-document-symbol-provider`, `--crash-on WORD` (exit with [`CRASH_EXIT_CODE`] once a document
//! contains WORD), `--init-delay MS`, `--stderr TEXT` (printed at start), `--init-stderr TEXT` (printed
//! 200 ms after `initialize` arrives, before its delay), `--format-whole`
//! (formatting replaces the whole document), `--no-document-formatting` (range formatting
//! only), `--format-delay MS` (formatting answers late), `--delay METHOD MS` (that method
//! answers late), `--include-current` (completions list the word being typed), `--extra-actions N`
//! (N more rewrites among the code actions), `--die-on-init` (exit when `initialize` arrives), `--shutdown-delay MS` (`shutdown` answers late), `--lf-edits` (whole-document formatting uses `\n`), `--never-answer METHOD` (that method's
//! requests are never answered), `--lazy-symbols` (workspace symbols without ranges, to resolve), `--wide-prepare`
//! (`prepareRename` answers the word to the end of its line), `--log-requests METHOD` (each request of that method is logged with its `context`).

// lsp-types keys `WorkspaceEdit::changes` by `Uri`, whose hash and equality are its string
// (fluent-uri's interior cell is a parse cache).
#![allow(clippy::mutable_key_type)]
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Command, CompletionItem, CompletionItemKind,
    CompletionList, Diagnostic, DiagnosticSeverity, DiagnosticTag, DocumentHighlight,
    DocumentHighlightKind, Documentation, Hover, HoverContents, InsertTextFormat, Location,
    MarkupContent, MarkupKind, NumberOrString, ParameterInformation, ParameterLabel, Position,
    Range, SemanticToken, SemanticTokens, SemanticTokensDelta, SemanticTokensEdit, SignatureHelp,
    SignatureInformation, SymbolInformation, SymbolKind, TextEdit, Uri, WorkspaceEdit,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, BufRead, BufReader, Write},
    str::FromStr,
    time::Duration,
};

/// The exit code of a `--crash-on` crash.
pub const CRASH_EXIT_CODE: i32 = 3;
pub const SEMANTIC_TOKEN_TYPES: [&str; 5] =
    ["keyword", "function", "variable", "type", "parameter"];
pub const SEMANTIC_TOKEN_MODIFIERS: [&str; 2] = ["declaration", "readonly"];
const KEYWORDS: [&str; 5] = ["fn", "let", "type", "struct", "impl"];
const EXECUTE_COMMANDS: [&str; 8] = [
    "fake.args",
    "fake.applyEdit",
    "fake.register",
    "fake.unregister",
    "fake.refreshInlayHints",
    "fake.refreshCodeLenses",
    "fake.refreshFoldingRanges",
    "fake.fail",
];
const DEFINERS: [&str; 4] = ["fn", "let", "type", "struct"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub full_sync: bool,
    pub bare: bool,
    pub no_diagnostics: bool,
    /// `documentSymbolProvider` is left out of the capabilities (the server may register it).
    pub no_document_symbol_provider: bool,
    /// `--no-inlay-hint-provider`: `inlayHintProvider` is left out of the capabilities (the
    /// server may register it).
    pub no_inlay_hint_provider: bool,
    /// `--no-code-lens-provider` and `--no-document-link-provider`: left out of the
    /// capabilities.
    pub no_code_lens_provider: bool,
    /// `--dynamic-commands`: `executeCommandProvider` is left out of the capabilities and
    /// registered (with the same commands) after `initialized`.
    pub dynamic_commands: bool,
    pub no_document_link_provider: bool,
    /// `--no-folding-provider` and `--no-on-type-formatting`: left out of the capabilities.
    pub no_folding_provider: bool,
    pub no_on_type_formatting: bool,
    pub crash_on: Option<String>,
    pub init_delay_ms: u64,
    pub stderr: Option<String>,
    pub init_stderr: Option<String>,
    pub format_whole: bool,
    pub no_document_formatting: bool,
    pub format_delay_ms: u64,
    /// References also lists the occurrences in the files next to the open documents that
    /// are not open themselves (a real server indexes the workspace).
    pub scan_siblings: bool,
    /// `--delay METHOD MS`: answers that method late (repeatable).
    pub delays: Vec<(String, u64)>,
    /// `--never-answer METHOD`: requests of that method are logged ("ignored METHOD") and
    /// never answered (repeatable).
    pub never: Vec<String>,
    /// `--log-requests METHOD`: requests of that method are logged ("request METHOD
    /// CONTEXT") and answered as usual (repeatable).
    pub logged: Vec<String>,
    /// `--lazy-symbols`: workspace symbols come without a range, which `workspaceSymbol/resolve`
    /// fills in.
    pub lazy_symbols: bool,
    /// `--wide-prepare`: `prepareRename` answers the word to the end of its line, a range
    /// wider than the word.
    pub wide_prepare: bool,
    /// Completions also list the word being typed.
    pub include_current: bool,
    /// `--extra-actions N`: code actions also list N more rewrites ("Extra 1"...).
    pub extra_actions: usize,
    /// `--bad-delta`: a semantic tokens delta names tokens that are not there, and the full
    /// request that follows is answered a few seconds late.
    pub bad_delta: bool,
    /// `--die-on-init`: exits (code 1) when `initialize` arrives, without a reply.
    pub die_on_init: bool,
    /// `--shutdown-delay MS`: `shutdown` is answered after this long.
    pub shutdown_delay_ms: u64,
    /// `--lf-edits`: whole-document formatting is written with `\n` line endings, as gopls
    /// and pyright do whatever the file uses.
    pub lf_edits: bool,
    /// `--register-watch GLOB`: after `initialized` the server registers a
    /// `workspace/didChangeWatchedFiles` watcher for that glob (repeatable). Each
    /// notification it then gets is logged as "watched TYPE URI".
    pub watch_globs: Vec<String>,
}

impl Options {
    /// Unknown arguments are ignored.
    pub fn from_args<S: AsRef<str>>(args: &[S]) -> Options {
        let mut o = Options::default();
        let mut it = args.iter().map(AsRef::as_ref);
        while let Some(a) = it.next() {
            match a {
                "--full-sync" => o.full_sync = true,
                "--bare" => o.bare = true,
                "--no-diagnostics" => o.no_diagnostics = true,
                "--no-document-symbol-provider" => o.no_document_symbol_provider = true,
                "--no-inlay-hint-provider" => o.no_inlay_hint_provider = true,
                "--no-code-lens-provider" => o.no_code_lens_provider = true,
                "--dynamic-commands" => o.dynamic_commands = true,
                "--no-document-link-provider" => o.no_document_link_provider = true,
                "--no-folding-provider" => o.no_folding_provider = true,
                "--no-on-type-formatting" => o.no_on_type_formatting = true,
                "--crash-on" => o.crash_on = it.next().map(str::to_string),
                "--init-delay" => {
                    o.init_delay_ms = it.next().and_then(|v| v.parse().ok()).unwrap_or(0)
                }
                "--stderr" => o.stderr = it.next().map(str::to_string),
                "--init-stderr" => o.init_stderr = it.next().map(str::to_string),
                "--format-whole" => o.format_whole = true,
                "--no-document-formatting" => o.no_document_formatting = true,
                "--scan-siblings" => o.scan_siblings = true,
                "--include-current" => o.include_current = true,
                "--lazy-symbols" => o.lazy_symbols = true,
                "--wide-prepare" => o.wide_prepare = true,
                "--bad-delta" => o.bad_delta = true,
                "--die-on-init" => o.die_on_init = true,
                "--shutdown-delay" => {
                    o.shutdown_delay_ms = it.next().and_then(|v| v.parse().ok()).unwrap_or(0)
                }
                "--lf-edits" => o.lf_edits = true,
                "--register-watch" => o.watch_globs.extend(it.next().map(str::to_string)),
                "--never-answer" => o.never.extend(it.next().map(str::to_string)),
                "--log-requests" => o.logged.extend(it.next().map(str::to_string)),
                "--extra-actions" => {
                    o.extra_actions = it.next().and_then(|v| v.parse().ok()).unwrap_or(0)
                }
                "--delay" => {
                    let method = it.next().map(str::to_string);
                    let ms = it.next().and_then(|v| v.parse().ok());
                    if let (Some(m), Some(ms)) = (method, ms) {
                        o.delays.push((m, ms));
                    }
                }
                "--format-delay" => {
                    o.format_delay_ms = it.next().and_then(|v| v.parse().ok()).unwrap_or(0)
                }
                _ => {}
            }
        }
        o
    }
}

/// The server's end of an in-process connection (tests): write requests to `stdin`, read
/// replies from `stdout`. The server stops at end of input, `exit`, or a crash.
pub struct InProcess {
    pub stdin: io::PipeWriter,
    pub stdout: io::PipeReader,
    pub stderr: io::PipeReader,
    pub thread: std::thread::JoinHandle<i32>,
}

/// Run the fake server on a thread over pipes.
pub fn in_process(options: Options) -> io::Result<InProcess> {
    let (stdin_r, stdin_w) = io::pipe()?;
    let (stdout_r, stdout_w) = io::pipe()?;
    let (stderr_r, stderr_w) = io::pipe()?;
    let thread = std::thread::Builder::new()
        .name("nv-fake-lsp".into())
        .spawn(move || serve(BufReader::new(stdin_r), stdout_w, stderr_w, &options))?;
    Ok(InProcess {
        stdin: stdin_w,
        stdout: stdout_r,
        stderr: stderr_r,
        thread,
    })
}

/// Serve until the input ends or `exit` arrives; the process exit code (0 after `shutdown`
/// then `exit`, 1 for `exit` without `shutdown` or a closed input, [`CRASH_EXIT_CODE`]).
pub fn serve(
    input: impl BufRead,
    output: impl Write,
    mut stderr: impl Write,
    options: &Options,
) -> i32 {
    if let Some(text) = &options.stderr {
        let _ = writeln!(stderr, "{text}");
    }
    let mut server = Server {
        out: output,
        options: options.clone(),
        docs: BTreeMap::new(),
        shut_down: false,
        next_id: 0,
        pending: HashMap::new(),
        result_id: 0,
        stall_full: false,
        renamed_hint_lines: Default::default(),
        semantic: HashMap::new(),
    };
    let mut input = input;
    loop {
        let msg = match read_message(&mut input) {
            Ok(Some(m)) => m,
            Ok(None) | Err(_) => return 1,
        };
        if let Some(text) = &options.init_stderr
            && msg.get("method").and_then(Value::as_str) == Some("initialize")
        {
            std::thread::sleep(Duration::from_millis(200));
            let _ = writeln!(stderr, "{text}");
            let _ = stderr.flush();
        }
        match server.handle(msg) {
            Ok(Flow::Continue) => {}
            Ok(Flow::Exit(code)) => return code,
            Err(_) => return 1,
        }
    }
}

/// One framed message; `None` at end of input.
pub fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no Content-Length",
        ));
    };
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_message(out: &mut impl Write, msg: &Value) -> io::Result<()> {
    let body = serde_json::to_string(msg).map_err(io::Error::other)?;
    write!(out, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    out.flush()
}

enum Flow {
    Continue,
    Exit(i32),
}

/// What a request the server sent is for.
enum Pending {
    Configuration,
    /// A `client/registerCapability` or `client/unregisterCapability`; its answer is logged.
    Registration,
    /// Reply to this `workspace/executeCommand` once the client applied the edit.
    ApplyEdit(Value),
}

struct Doc {
    text: String,
    version: i32,
}

struct Server<W: Write> {
    out: W,
    options: Options,
    docs: BTreeMap<String, Doc>,
    shut_down: bool,
    next_id: u64,
    pending: HashMap<String, Pending>,
    result_id: u64,
    /// Each document's last semantic tokens, by result id, for deltas.
    semantic: HashMap<String, (String, Vec<SemanticToken>)>,
    /// A bad delta was sent: the next full request waits.
    stall_full: bool,
    /// `fake.renameHints [LINE...]`: the type hints on these lines are labelled `Num2`.
    renamed_hint_lines: std::collections::BTreeSet<u32>,
}

impl<W: Write> Server<W> {
    fn send(&mut self, msg: Value) -> io::Result<()> {
        write_message(&mut self.out, &msg)
    }

    fn reply(&mut self, id: &Value, result: Value) -> io::Result<()> {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn reply_error(&mut self, id: &Value, code: i64, message: &str) -> io::Result<()> {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
    }

    fn notify(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn request(&mut self, method: &str, params: Value, pending: Pending) -> io::Result<()> {
        self.next_id += 1;
        let id = format!("fake-{}", self.next_id);
        self.pending.insert(id.clone(), pending);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    }

    fn log(&mut self, message: String) -> io::Result<()> {
        self.notify("window/logMessage", json!({"type": 4, "message": message}))
    }

    fn handle(&mut self, msg: Value) -> io::Result<Flow> {
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string);
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match (method, id) {
            (Some(method), Some(id)) => self.on_request(&method, &id, params),
            (Some(method), None) => self.on_notification(&method, params),
            (None, Some(id)) => {
                self.on_response(&id, msg.get("result").cloned())?;
                Ok(Flow::Continue)
            }
            (None, None) => Ok(Flow::Continue),
        }
    }

    fn on_response(&mut self, id: &Value, result: Option<Value>) -> io::Result<()> {
        let key = id.as_str().unwrap_or_default().to_string();
        match self.pending.remove(&key) {
            Some(Pending::Configuration) => {
                let value = result.unwrap_or(Value::Null);
                self.log(format!("configuration: {value}"))
            }
            Some(Pending::Registration) => self.log("registration answered".to_string()),
            Some(Pending::ApplyEdit(command_id)) => {
                let applied = result
                    .as_ref()
                    .and_then(|r| r.get("applied"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.reply(&command_id, json!({"applied": applied}))
            }
            None => Ok(()),
        }
    }

    fn on_notification(&mut self, method: &str, params: Value) -> io::Result<Flow> {
        match method {
            "workspace/didChangeConfiguration" => {
                self.log("didChangeConfiguration".to_string())?;
                return Ok(Flow::Continue);
            }
            "initialized" => {
                if !self.options.watch_globs.is_empty() {
                    let watchers: Vec<Value> = self
                        .options
                        .watch_globs
                        .iter()
                        .map(|g| json!({"globPattern": g}))
                        .collect();
                    self.request(
                        "client/registerCapability",
                        json!({"registrations": [{"id": "fake-watch",
                            "method": "workspace/didChangeWatchedFiles",
                            "registerOptions": {"watchers": watchers}}]}),
                        Pending::Registration,
                    )?;
                }
                if self.options.dynamic_commands {
                    self.request(
                        "client/registerCapability",
                        json!({"registrations": [{"id": "fake-commands",
                            "method": "workspace/executeCommand",
                            "registerOptions": {"commands": EXECUTE_COMMANDS}}]}),
                        Pending::Registration,
                    )?;
                }
                self.request(
                    "workspace/configuration",
                    json!({"items": [{"section": "fake"}]}),
                    Pending::Configuration,
                )?;
                self.next_id += 1;
                let token = "fake/indexing";
                let create_id = format!("fake-{}", self.next_id);
                self.send(json!({"jsonrpc": "2.0", "id": create_id,
                    "method": "window/workDoneProgress/create", "params": {"token": token}}))?;
                self.notify(
                    "$/progress",
                    json!({"token": token,
                    "value": {"kind": "begin", "title": "Indexing", "percentage": 0}}),
                )?;
                self.notify(
                    "$/progress",
                    json!({"token": token, "value": {"kind": "end"}}),
                )?;
            }
            "exit" => return Ok(Flow::Exit(if self.shut_down { 0 } else { 1 })),
            "$/cancelRequest" => {
                self.log(format!("cancelled {}", params["id"]))?;
            }
            "textDocument/didOpen" => {
                let doc = &params["textDocument"];
                let uri = doc["uri"].as_str().unwrap_or_default().to_string();
                let text = doc["text"].as_str().unwrap_or_default().to_string();
                let version = doc["version"].as_i64().unwrap_or(0) as i32;
                self.docs.insert(uri.clone(), Doc { text, version });
                return self.after_change(&uri);
            }
            "textDocument/didChange" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let version = params["textDocument"]["version"].as_i64().unwrap_or(0) as i32;
                let Some(doc) = self.docs.get_mut(&uri) else {
                    return Ok(Flow::Continue);
                };
                for change in params["contentChanges"].as_array().into_iter().flatten() {
                    let text = change["text"].as_str().unwrap_or_default();
                    match serde_json::from_value::<Range>(change["range"].clone()) {
                        Ok(r) => {
                            let a = offset(&doc.text, r.start);
                            let b = offset(&doc.text, r.end).max(a);
                            doc.text.replace_range(a..b, text);
                        }
                        Err(_) => doc.text = text.to_string(),
                    }
                }
                doc.version = version;
                return self.after_change(&uri);
            }
            "textDocument/didClose" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.docs.remove(&uri);
                if !self.options.no_diagnostics && !self.options.bare {
                    self.notify(
                        "textDocument/publishDiagnostics",
                        json!({"uri": uri, "diagnostics": []}),
                    )?;
                }
            }
            "workspace/didChangeWatchedFiles" => {
                let changes = params["changes"].as_array().cloned().unwrap_or_default();
                for c in changes {
                    self.log(format!(
                        "watched {} {}",
                        c["type"],
                        c["uri"].as_str().unwrap_or_default()
                    ))?;
                }
            }
            "textDocument/didSave" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.log(format!("saved {uri}"))?;
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }

    /// Crash or publish diagnostics after a document changed.
    fn after_change(&mut self, uri: &str) -> io::Result<Flow> {
        let Some(doc) = self.docs.get(uri) else {
            return Ok(Flow::Continue);
        };
        if let Some(word) = &self.options.crash_on
            && words(&doc.text).iter().any(|(w, _)| w == word)
        {
            return Ok(Flow::Exit(CRASH_EXIT_CODE));
        }
        if self.options.no_diagnostics || self.options.bare {
            return Ok(Flow::Continue);
        }
        let diagnostics = diagnostics(&doc.text);
        let version = doc.version;
        self.notify(
            "textDocument/publishDiagnostics",
            json!({"uri": uri, "version": version, "diagnostics": diagnostics}),
        )?;
        Ok(Flow::Continue)
    }

    fn on_request(&mut self, method: &str, id: &Value, params: Value) -> io::Result<Flow> {
        if method == "initialize" {
            if self.options.die_on_init {
                return Ok(Flow::Exit(1));
            }
            if self.options.init_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(self.options.init_delay_ms));
            }
            let result = json!({"capabilities": self.capabilities(),
                "serverInfo": {"name": "fake", "version": "1.0"}});
            self.reply(id, result)?;
            return Ok(Flow::Continue);
        }
        if method == "shutdown" {
            if self.options.shutdown_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(self.options.shutdown_delay_ms));
            }
            self.shut_down = true;
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        if self.options.logged.iter().any(|m| m == method) {
            let _ = self.log(format!("request {method} {}", params["context"]));
        }
        if self.options.never.iter().any(|m| m == method) {
            let _ = self.log(format!("ignored {method}"));
            return Ok(Flow::Continue);
        }
        let delay = self
            .options
            .delays
            .iter()
            .find(|(m, _)| m == method)
            .map(|(_, ms)| *ms);
        if let Some(ms) = delay {
            let _ = self.log(format!("delayed {method} {id}"));
            std::thread::sleep(Duration::from_millis(ms));
        }
        let result = match method {
            "fake/documentText" => {
                let uri = params["uri"].as_str().unwrap_or_default();
                self.docs
                    .get(uri)
                    .map(|d| json!(d.text))
                    .unwrap_or(Value::Null)
            }
            "fake/openDocuments" => json!(self.docs.keys().collect::<Vec<_>>()),
            "workspace/executeCommand" => {
                return self.execute_command(id, params);
            }
            "codeAction/resolve" => {
                let _ = self.log(format!("{method} {}", params["title"]));
                resolve_code_action(&params)
            }
            "codeLens/resolve" => {
                let _ = self.log(format!(
                    "{method} {}",
                    params["data"]["name"].as_str().unwrap_or_default()
                ));
                self.resolve_code_lens(params)
            }
            "documentLink/resolve" => {
                let _ = self.log(format!(
                    "{method} {}",
                    params["data"]["word"].as_str().unwrap_or_default()
                ));
                resolve_link(params)
            }
            "inlayHint/resolve" => {
                let label = match &params["label"] {
                    Value::String(s) => s.clone(),
                    parts => parts
                        .as_array()
                        .map(|p| p.iter().filter_map(|p| p["value"].as_str()).collect())
                        .unwrap_or_default(),
                };
                let _ = self.log(format!("{method} {label}"));
                self.resolve_inlay_hint(params)
            }
            _ if self.options.bare => {
                self.reply_error(id, -32601, &format!("unhandled method {method}"))?;
                return Ok(Flow::Continue);
            }
            "textDocument/rename" if params["newName"] == "bad" => {
                self.reply_error(id, -32803, "The name 'bad' is not allowed.")?;
                return Ok(Flow::Continue);
            }
            _ => self.feature(method, &params),
        };
        match result {
            Value::String(s) if s == "\u{0}unhandled" => {
                self.reply_error(id, -32601, &format!("unhandled method {method}"))?
            }
            result => self.reply(id, result)?,
        }
        Ok(Flow::Continue)
    }

    fn execute_command(&mut self, id: &Value, params: Value) -> io::Result<Flow> {
        let _ = self.log(format!(
            "executeCommand {}",
            params["command"].as_str().unwrap_or_default()
        ));
        // `fake.args`: its arguments are logged as "args JSON".
        if params["command"] == "fake.args" {
            let _ = self.log(format!("args {}", params["arguments"]));
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        // `fake.register [id, method, options]` and `fake.unregister [id, method]`: the
        // server registers or unregisters a capability at run time.
        if params["command"] == "fake.register" || params["command"] == "fake.unregister" {
            let args = &params["arguments"];
            if params["command"] == "fake.register" {
                self.request(
                    "client/registerCapability",
                    json!({"registrations": [{"id": args[0], "method": args[1],
                        "registerOptions": args[2]}]}),
                    Pending::Registration,
                )?;
            } else {
                self.request(
                    "client/unregisterCapability",
                    json!({"unregisterations": [{"id": args[0], "method": args[1]}]}),
                    Pending::Registration,
                )?;
            }
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        if params["command"] == "fake.refreshCodeLenses" {
            self.request(
                "workspace/codeLens/refresh",
                Value::Null,
                Pending::Registration,
            )?;
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        if params["command"] == "fake.refreshFoldingRanges" {
            self.request(
                "workspace/foldingRange/refresh",
                Value::Null,
                Pending::Registration,
            )?;
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        // `fake.renameHints [LINE...]` (not advertised; tests run it directly): the type hints
        // on those lines change their label, and the server asks for a refresh.
        if params["command"] == "fake.renameHints" {
            self.renamed_hint_lines = params["arguments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|l| l as u32))
                .collect();
            self.request(
                "workspace/inlayHint/refresh",
                Value::Null,
                Pending::Registration,
            )?;
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        if params["command"] == "fake.refreshInlayHints" {
            self.request(
                "workspace/inlayHint/refresh",
                Value::Null,
                Pending::Registration,
            )?;
            self.reply(id, Value::Null)?;
            return Ok(Flow::Continue);
        }
        if params["command"] != "fake.applyEdit" {
            self.reply_error(id, -32602, "unknown command")?;
            return Ok(Flow::Continue);
        }
        let uri = params["arguments"][0]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let edit = json!({"changes": {uri: [{"range": {"start": {"line": 0, "character": 0},
            "end": {"line": 0, "character": 0}}, "newText": "// applied\n"}]}});
        self.request(
            "workspace/applyEdit",
            json!({"label": "Fake Edit", "edit": edit}),
            Pending::ApplyEdit(id.clone()),
        )?;
        Ok(Flow::Continue)
    }

    fn capabilities(&self) -> Value {
        let change = if self.options.full_sync { 1 } else { 2 };
        let sync = json!({"openClose": true, "change": change, "save": {"includeText": false}});
        if self.options.bare {
            return json!({"positionEncoding": "utf-16", "textDocumentSync": sync});
        }
        json!({
            "positionEncoding": "utf-16",
            "textDocumentSync": sync,
            "completionProvider": {"triggerCharacters": ["."], "resolveProvider": true},
            "hoverProvider": true,
            "signatureHelpProvider": {"triggerCharacters": ["(", ","], "retriggerCharacters": [","]},
            "definitionProvider": true,
            "declarationProvider": true,
            "typeDefinitionProvider": true,
            "implementationProvider": true,
            "referencesProvider": true,
            "documentHighlightProvider": true,
            "documentFormattingProvider": !self.options.no_document_formatting,
            "documentRangeFormattingProvider": true,
            "renameProvider": {"prepareProvider": true},
            "codeActionProvider": {
                "codeActionKinds": ["quickfix", "refactor.extract", "refactor.rewrite", "source"],
                "resolveProvider": true
            },
            "executeCommandProvider": if self.options.dynamic_commands {
                Value::Null
            } else {
                json!({"commands": EXECUTE_COMMANDS})
            },
            "semanticTokensProvider": {
                "legend": {"tokenTypes": SEMANTIC_TOKEN_TYPES, "tokenModifiers": SEMANTIC_TOKEN_MODIFIERS},
                "full": {"delta": true}
            },
            "documentSymbolProvider": !self.options.no_document_symbol_provider,
            "inlayHintProvider": if self.options.no_inlay_hint_provider {
                Value::Null
            } else {
                json!({"resolveProvider": true})
            },
            "codeLensProvider": if self.options.no_code_lens_provider {
                Value::Null
            } else {
                json!({"resolveProvider": true})
            },
            "documentLinkProvider": if self.options.no_document_link_provider {
                Value::Null
            } else {
                json!({"resolveProvider": true})
            },
            "foldingRangeProvider": !self.options.no_folding_provider,
            "selectionRangeProvider": true,
            "documentOnTypeFormattingProvider": if self.options.no_on_type_formatting {
                Value::Null
            } else {
                json!({"firstTriggerCharacter": ";", "moreTriggerCharacter": ["}", "\n"]})
            },
            "workspaceSymbolProvider": if self.options.lazy_symbols {
                json!({"resolveProvider": true})
            } else {
                json!(true)
            }
        })
    }

    /// Answer a language feature request; `"\0unhandled"` for unknown methods.
    fn feature(&mut self, method: &str, params: &Value) -> Value {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let position: Option<Position> = serde_json::from_value(params["position"].clone()).ok();
        let text = self
            .docs
            .get(&uri)
            .map(|d| d.text.clone())
            .unwrap_or_default();
        let word = position.and_then(|p| word_at(&text, p));
        if matches!(
            method,
            "textDocument/formatting" | "textDocument/rangeFormatting"
        ) {
            // Tests check the options and range the client sent.
            let _ = self.log(format!(
                "{method} {} {}",
                params["options"], params["range"]
            ));
            std::thread::sleep(Duration::from_millis(self.options.format_delay_ms));
        }
        if matches!(method, "textDocument/hover" | "textDocument/definition") {
            let _ = self.log(format!(
                "{method} {}:{}",
                params["position"]["line"], params["position"]["character"]
            ));
        }
        if matches!(method, "textDocument/completion" | "completionItem/resolve") {
            let _ = self.log(format!(
                "{method} {}",
                params.get("context").unwrap_or(&params["label"])
            ));
        }
        match method {
            "textDocument/definition" | "textDocument/declaration" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                js(&self.definitions(&w, &DEFINERS))
            }
            "textDocument/typeDefinition" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                js(&self.definitions(&w, &["type", "struct"]))
            }
            "textDocument/implementation" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                js(&self.definitions(&w, &["impl"]))
            }
            "textDocument/references" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                let include = params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(true);
                let defs: Vec<Location> = self.definitions(&w, &DEFINERS);
                let refs: Vec<Location> = self
                    .occurrences(&w)
                    .into_iter()
                    .filter(|l| include || !defs.contains(l))
                    .collect();
                js(&refs)
            }
            "textDocument/documentHighlight" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                let hl: Vec<DocumentHighlight> = words(&text)
                    .into_iter()
                    .filter(|(x, _)| *x == w)
                    .map(|(_, r)| {
                        let before = previous_word(&text, r.start);
                        let kind = if before.is_some_and(|b| b == "let" || b == "fn") {
                            DocumentHighlightKind::WRITE
                        } else {
                            DocumentHighlightKind::READ
                        };
                        DocumentHighlight {
                            range: range_of(&text, r),
                            kind: Some(kind),
                        }
                    })
                    .collect();
                js(&hl)
            }
            "textDocument/hover" => {
                let Some((w, r)) = word else {
                    return Value::Null;
                };
                // A hover that carries a `command:` link, as a server echoing a doc comment
                // could: the client must not run it.
                if w == "linky" {
                    return js(&Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value: "[go](command:workbench.action.toggleSidebarVisibility)".into(),
                        }),
                        range: Some(range_of(&text, r)),
                    });
                }
                let Some(def) = self.definitions(&w, &DEFINERS).into_iter().next() else {
                    return Value::Null;
                };
                let def_text = self
                    .docs
                    .get(def.uri.as_str())
                    .map(|d| d.text.clone())
                    .unwrap_or_default();
                let line = def_text
                    .lines()
                    .nth(def.range.start.line as usize)
                    .unwrap_or("")
                    .trim();
                let file = def
                    .uri
                    .as_str()
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                js(&Hover {
                    contents: HoverContents::Markup(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: format!("```fake\n{line}\n```\n\nDefined in `{file}`"),
                    }),
                    range: Some(range_of(&text, r)),
                })
            }
            "textDocument/completion" => js(&self.completion(params, word.as_ref().map(|w| &w.0))),
            "completionItem/resolve" => {
                let mut item: CompletionItem = match serde_json::from_value(params.clone()) {
                    Ok(i) => i,
                    Err(_) => return Value::Null,
                };
                if item.data != Some(json!({"nodocs": true})) && item.documentation.is_none() {
                    item.documentation = Some(Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: format!("Docs for `{}`", item.label),
                    }));
                }
                if item.data == Some(json!({"import": true})) {
                    item.additional_text_edits = Some(vec![TextEdit {
                        range: Range::new(Position::new(0, 0), Position::new(0, 0)),
                        new_text: "use imported;\n".into(),
                    }]);
                }
                js(&item)
            }
            "textDocument/signatureHelp" => {
                let Some(p) = position else {
                    return Value::Null;
                };
                signature_help(&text, p)
                    .map(|s| js(&s))
                    .unwrap_or(Value::Null)
            }
            "textDocument/prepareRename" => {
                let Some((_, r)) = word else {
                    return Value::Null;
                };
                let end = if self.options.wide_prepare {
                    text[r.start..]
                        .find('\n')
                        .map_or(text.len(), |n| r.start + n)
                } else {
                    r.end
                };
                js(&range_of(&text, r.start..end))
            }
            "textDocument/rename" => {
                let Some((w, _)) = word else {
                    return Value::Null;
                };
                let new_name = params["newName"].as_str().unwrap_or_default().to_string();
                let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
                for loc in self.occurrences(&w) {
                    changes.entry(loc.uri).or_default().push(TextEdit {
                        range: loc.range,
                        new_text: new_name.clone(),
                    });
                }
                js(&WorkspaceEdit {
                    changes: Some(changes),
                    ..Default::default()
                })
            }
            "textDocument/formatting" if self.options.format_whole => {
                let mut formatted = text.clone();
                for e in format_edits(&text, None).iter().rev() {
                    formatted.replace_range(
                        offset(&text, e.range.start)..offset(&text, e.range.end),
                        "",
                    );
                }
                if self.options.lf_edits {
                    formatted = formatted.replace("\r\n", "\n");
                }
                js(&[TextEdit {
                    range: range_of(&text, 0..text.len()),
                    new_text: formatted,
                }])
            }
            "textDocument/formatting" => js(&format_edits(&text, None)),
            "textDocument/rangeFormatting" => {
                let range: Option<Range> = serde_json::from_value(params["range"].clone()).ok();
                js(&format_edits(&text, range))
            }
            "textDocument/codeAction" => js(&code_actions(
                &uri,
                &text,
                params,
                self.options.extra_actions,
            )),
            "textDocument/inlayHint" => {
                let r = &params["range"];
                let _ = self.log(format!(
                    "inlayHint {}:{}-{}:{}",
                    r["start"]["line"],
                    r["start"]["character"],
                    r["end"]["line"],
                    r["end"]["character"]
                ));
                let range: Option<Range> = serde_json::from_value(r.clone()).ok();
                js(&inlay_hints(&uri, &text, range, &self.renamed_hint_lines))
            }
            "textDocument/codeLens" => {
                let _ = self.log("codeLens".to_string());
                js(&self.code_lenses(&uri, &text))
            }
            "textDocument/foldingRange" => {
                let _ = self.log("foldingRange".to_string());
                js(&folding_ranges(&text))
            }
            "textDocument/selectionRange" => {
                let positions: Vec<Position> =
                    serde_json::from_value(params["positions"].clone()).unwrap_or_default();
                let list: Vec<String> = positions
                    .iter()
                    .map(|p| format!("{}:{}", p.line, p.character))
                    .collect();
                let _ = self.log(format!("selectionRange {}", list.join(",")));
                js(&positions
                    .iter()
                    .map(|p| selection_chain(&text, *p))
                    .collect::<Vec<_>>())
            }
            "textDocument/onTypeFormatting" => {
                let _ = self.log(format!(
                    "onTypeFormatting {} {}:{}",
                    params["ch"].as_str().unwrap_or_default().escape_debug(),
                    params["position"]["line"],
                    params["position"]["character"]
                ));
                js(&on_type_edits(&text, position))
            }
            "textDocument/documentLink" => {
                let _ = self.log("documentLink".to_string());
                js(&document_links(&uri, &text))
            }
            "textDocument/semanticTokens/full" | "textDocument/semanticTokens/full/delta" => {
                let _ = self.log(format!("{method} {}", params["previousResultId"]));
                self.result_id += 1;
                let id = self.result_id.to_string();
                let data = semantic_tokens(&text, &self.defined_kinds());
                let previous = self
                    .semantic
                    .insert(uri.clone(), (id.clone(), data.clone()));
                match previous {
                    Some((old_id, _))
                        if self.options.bad_delta
                            && params["previousResultId"] == old_id.as_str() =>
                    {
                        self.stall_full = true;
                        js(&SemanticTokensDelta {
                            result_id: Some(id),
                            edits: vec![SemanticTokensEdit {
                                start: 1_000_000,
                                delete_count: 1,
                                data: None,
                            }],
                        })
                    }
                    Some((old_id, old)) if params["previousResultId"] == old_id.as_str() => {
                        js(&SemanticTokensDelta {
                            result_id: Some(id),
                            edits: token_edits(&old, &data),
                        })
                    }
                    _ if std::mem::take(&mut self.stall_full) => {
                        std::thread::sleep(std::time::Duration::from_millis(3000));
                        js(&SemanticTokens {
                            result_id: Some(id),
                            data,
                        })
                    }
                    _ => js(&SemanticTokens {
                        result_id: Some(id),
                        data,
                    }),
                }
            }
            "textDocument/documentSymbol" => {
                let _ = self.log("textDocument/documentSymbol".to_string());
                document_symbols(&text)
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or_default().to_lowercase();
                if self.options.lazy_symbols {
                    let lazy: Vec<Value> = self
                        .symbols(&query)
                        .into_iter()
                        .map(|s| {
                            json!({"name": s.name, "kind": js(&s.kind),
                                "containerName": s.container_name,
                                "location": {"uri": s.location.uri}})
                        })
                        .collect();
                    return json!(lazy);
                }
                js(&self.symbols(&query))
            }
            "workspaceSymbol/resolve" => {
                let name = params["name"].as_str().unwrap_or_default().to_string();
                let _ = self.log(format!("workspaceSymbol/resolve {name}"));
                match self.symbols("").into_iter().find(|s| s.name == name) {
                    Some(s) => json!({"name": s.name, "kind": js(&s.kind),
                        "containerName": s.container_name, "location": js(&s.location)}),
                    None => params.clone(),
                }
            }
            _ => json!("\u{0}unhandled"),
        }
    }

    /// Completions; the word being typed (`current`) is not one of them.
    fn completion(&self, params: &Value, current: Option<&String>) -> CompletionList {
        let dot = params["context"]["triggerCharacter"] == ".";
        let mut items = Vec::new();
        if dot {
            for m in ["len", "push", "pop"] {
                items.push(CompletionItem {
                    label: m.into(),
                    kind: Some(CompletionItemKind::METHOD),
                    detail: Some(format!("fn {m}(&self)")),
                    commit_characters: Some(vec!["(".into()]),
                    ..Default::default()
                });
            }
            return CompletionList {
                is_incomplete: false,
                items,
            };
        }
        for k in KEYWORDS {
            items.push(CompletionItem {
                label: k.into(),
                kind: Some(CompletionItemKind::KEYWORD),
                ..Default::default()
            });
        }
        let kinds = self.defined_kinds();
        let mut seen: Vec<String> = Vec::new();
        for doc in self.docs.values() {
            for (w, _) in words(&doc.text) {
                if KEYWORDS.contains(&w.as_str())
                    || seen.contains(&w)
                    || (current == Some(&w) && !self.options.include_current)
                {
                    continue;
                }
                seen.push(w.clone());
                let kind = match kinds.get(&w).map(String::as_str) {
                    Some("fn") => CompletionItemKind::FUNCTION,
                    Some("type" | "struct") => CompletionItemKind::STRUCT,
                    _ => CompletionItemKind::VARIABLE,
                };
                items.push(CompletionItem {
                    label: w.clone(),
                    kind: Some(kind),
                    detail: Some("fake".into()),
                    data: Some(json!({"label": w})),
                    ..Default::default()
                });
            }
        }
        // Nothing to show in the details panel, before or after resolving.
        items.push(CompletionItem {
            label: "plainitem".into(),
            kind: Some(CompletionItemKind::VARIABLE),
            data: Some(json!({"nodocs": true})),
            ..Default::default()
        });
        // A detail and documentation far bigger than anyone reads.
        items.push(CompletionItem {
            label: "hugedoc".into(),
            kind: Some(CompletionItemKind::VARIABLE),
            detail: Some("d".repeat(300_000)),
            documentation: Some(Documentation::String("x".repeat(300_000))),
            ..Default::default()
        });
        // Resolving it adds an import at the top.
        items.push(CompletionItem {
            label: "Imported".into(),
            kind: Some(CompletionItemKind::STRUCT),
            data: Some(json!({"import": true})),
            ..Default::default()
        });
        items.push(CompletionItem {
            label: "fnsnip".into(),
            kind: Some(CompletionItemKind::SNIPPET),
            detail: Some("function snippet".into()),
            insert_text: Some("fn ${1:name}(${2}) {\n\t$0\n}".into()),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..Default::default()
        });
        // A snippet with a choice tabstop, then a plain one.
        items.push(CompletionItem {
            label: "choicesnip".into(),
            kind: Some(CompletionItemKind::SNIPPET),
            insert_text: Some("pick ${1|alpha,beta,gamma|} then ${2:x}$0".into()),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..Default::default()
        });
        CompletionList {
            is_incomplete: false,
            items,
        }
    }

    /// Word → the keyword that defines it (`fn`, `let`, `type`, `struct`), across documents.
    fn defined_kinds(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for doc in self.docs.values() {
            let ws = words(&doc.text);
            for pair in ws.windows(2) {
                if DEFINERS.contains(&pair[0].0.as_str()) {
                    out.entry(pair[1].0.clone())
                        .or_insert_with(|| pair[0].0.clone());
                }
            }
        }
        out
    }

    /// Where `word` follows one of `keywords`, in every document.
    /// `inlayHint/resolve`: a tooltip, and the location of the type a label part names.
    fn resolve_inlay_hint(&self, mut hint: Value) -> Value {
        let name = hint["data"]["name"].as_str().unwrap_or("hint").to_string();
        let uri = hint["data"]["uri"].clone();
        hint["tooltip"] = json!({"kind": "markdown", "value": format!("resolved {name}")});
        if let Some(parts) = hint["label"].as_array_mut() {
            for part in parts {
                let Some(word) = part["value"].as_str().map(str::to_string) else {
                    continue;
                };
                if let Some(def) = self.definitions(&word, &["struct", "type"]).first() {
                    part["location"] = js(def);
                    part["tooltip"] = json!(format!("{word} type"));
                } else if word != ": " {
                    // No definition to go to: a command, one that the server executes
                    // (`fake.applyEdit`), or for a hint named `bad` one nobody has.
                    part["command"] = if name == "bad" {
                        json!({"title": "Nope", "command": "no.such.command"})
                    } else {
                        json!({"title": "Apply", "command": "fake.applyEdit", "arguments": [uri]})
                    };
                }
            }
        }
        hint
    }

    /// One unresolved lens on the name of every `fn`.
    fn code_lenses(&self, uri: &str, text: &str) -> Vec<Value> {
        let ws = words(text);
        ws.windows(2)
            .filter(|p| p[0].0 == "fn")
            .map(|p| {
                json!({"range": js(&range_of(text, p[1].1.clone())),
                    "data": {"name": p[1].0, "uri": uri}})
            })
            .collect()
    }

    /// `codeLens/resolve`: `N references`, a command the server executes.
    fn resolve_code_lens(&self, mut lens: Value) -> Value {
        let name = lens["data"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let uri = lens["data"]["uri"].clone();
        let refs: usize = self
            .docs
            .values()
            .map(|d| words(&d.text).iter().filter(|w| w.0 == name).count())
            .sum();
        match name.as_str() {
            "empty" => {}
            "plain" => lens["command"] = json!({"title": "plain", "command": ""}),
            // A command the server lists and then fails.
            "fail" => {
                lens["command"] =
                    json!({"title": "Fail", "command": "fake.fail", "arguments": [uri]})
            }
            "bad" => {
                lens["command"] =
                    json!({"title": "Nope", "command": "no.such.command", "arguments": [uri]})
            }
            _ => {
                lens["command"] = json!({"title": format!("{refs} references"),
                    "command": "fake.applyEdit", "arguments": [uri]})
            }
        }
        lens
    }

    fn definitions(&self, word: &str, keywords: &[&str]) -> Vec<Location> {
        let mut out = Vec::new();
        for (uri, doc) in &self.docs {
            let ws = words(&doc.text);
            for pair in ws.windows(2) {
                if keywords.contains(&pair[0].0.as_str()) && pair[1].0 == word {
                    out.push(location(uri, &doc.text, pair[1].1.clone()));
                }
            }
        }
        out
    }

    fn occurrences(&self, word: &str) -> Vec<Location> {
        let mut out = Vec::new();
        for (uri, doc) in &self.docs {
            for (w, r) in words(&doc.text) {
                if w == word {
                    out.push(location(uri, &doc.text, r));
                }
            }
        }
        if self.options.scan_siblings {
            let mut dirs: Vec<std::path::PathBuf> = self
                .docs
                .keys()
                .filter_map(|u| u.strip_prefix("file://"))
                .filter_map(|p| {
                    std::path::Path::new(&percent_decode(p))
                        .parent()
                        .map(Into::into)
                })
                .collect();
            dirs.sort();
            dirs.dedup();
            let mut files: Vec<std::path::PathBuf> = dirs
                .iter()
                .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            files.sort();
            for path in files {
                let uri = file_uri(&path);
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if self.docs.contains_key(&uri) {
                    continue;
                }
                for (w, r) in words(&text) {
                    if w == word {
                        out.push(location(&uri, &text, r));
                    }
                }
            }
        }
        out
    }

    #[allow(deprecated)]
    fn symbols(&self, query: &str) -> Vec<SymbolInformation> {
        let mut out = Vec::new();
        for (uri, doc) in &self.docs {
            let ws = words(&doc.text);
            for pair in ws.windows(2) {
                let kind = match pair[0].0.as_str() {
                    "fn" => SymbolKind::FUNCTION,
                    "type" | "struct" => SymbolKind::STRUCT,
                    "let" => SymbolKind::VARIABLE,
                    _ => continue,
                };
                let name = &pair[1].0;
                if !is_subsequence(query, &name.to_lowercase()) {
                    continue;
                }
                out.push(SymbolInformation {
                    name: name.clone(),
                    kind,
                    tags: None,
                    deprecated: None,
                    location: location(uri, &doc.text, pair[1].1.clone()),
                    container_name: uri.rsplit('/').next().map(str::to_string),
                });
            }
        }
        out
    }
}

/// `textDocument/documentSymbol`: a line `fn name`, `struct name`, `type name` or
/// `let name` is a symbol; an indented one belongs to the last unindented symbol above it
/// (a `fn` there is a method). A top-level symbol spans its line and the indented lines
/// that follow it.
fn document_symbols(text: &str) -> Value {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut tops: Vec<Value> = Vec::new();
    let mut last_children: Option<usize> = None;
    for (row, line) in lines.iter().enumerate() {
        let indent = line.len() - line.trim_start().len();
        let mut words = line[indent..].split_whitespace();
        let (Some(kw), Some(name)) = (words.next(), words.next()) else {
            continue;
        };
        let name: String = name
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let nested = indent > 0 && last_children.is_some();
        let kind = match (kw, nested) {
            ("fn", true) => 6,
            ("fn", false) => 12,
            ("type" | "struct", _) => 23,
            ("let", _) => 13,
            _ => continue,
        };
        let name_col = line.find(name.as_str()).unwrap_or(0);
        let col16 = |col: usize| line[..col].encode_utf16().count();
        let selection = json!({"start": {"line": row, "character": col16(name_col)},
            "end": {"line": row, "character": col16(name_col + name.len())}});
        let end = json!({"line": row, "character": line.encode_utf16().count()});
        let symbol = json!({"name": name, "kind": kind,
            "range": {"start": {"line": row, "character": 0}, "end": end},
            "selectionRange": selection, "children": []});
        match (nested, last_children) {
            (true, Some(at)) => {
                tops[at]["range"]["end"] = end;
                tops[at]["children"].as_array_mut().unwrap().push(symbol);
            }
            _ => {
                tops.push(symbol);
                last_children = Some(tops.len() - 1);
            }
        }
    }
    json!(tops)
}

/// Every `link:WORD` token as a document link.
fn document_links(uri: &str, text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("link:") {
        let start = from + at;
        let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |e| start + e);
        from = end;
        let word = &text[start + 5..end];
        let mut link =
            json!({"range": js(&range_of(text, start..end)), "data": {"word": word, "uri": uri}});
        match word {
            "file" => {
                link["target"] = json!(format!("{uri}#L3,2"));
                link["tooltip"] = json!("Open the file");
            }
            "web" => link["target"] = json!("https://example.com/"),
            "cmd" => link["target"] = json!("command:fake.args?%5B1%2C%22a%22%5D"),
            "bad" => link["target"] = json!("not a uri"),
            _ => {}
        }
        out.push(link);
    }
    out
}

/// `documentLink/resolve`: `link:lazy` gets its target; `link:gone` never does.
fn resolve_link(mut link: Value) -> Value {
    if link["data"]["word"] == "lazy" {
        let uri = link["data"]["uri"].as_str().unwrap_or_default().to_string();
        link["target"] = json!(format!("{uri}#L1"));
    }
    link
}

/// The inlay hints inside `range` (the whole text when `None`).
fn inlay_hints(
    uri: &str,
    text: &str,
    range: Option<Range>,
    renamed: &std::collections::BTreeSet<u32>,
) -> Vec<Value> {
    let ws = words(text);
    let mut out = Vec::new();
    for (ix, (w, r)) in ws.iter().enumerate() {
        let before = ix.checked_sub(1).map(|i| ws[i].0.as_str());
        if before == Some("let") {
            let at = position(text, r.end);
            let ty = if renamed.contains(&at.line) {
                "Num2"
            } else {
                "Num"
            };
            out.push((
                at,
                json!({
                    "position": at,
                    "label": [{"value": ": "}, {"value": ty}],
                    "kind": 1,
                    "paddingLeft": false,
                    "textEdits": [{"range": {"start": at, "end": at}, "newText": format!(": {ty}")}],
                    "data": {"name": w, "uri": uri},
                }),
            ));
        } else if text[r.end..].starts_with('(') && !DEFINERS.contains(&before.unwrap_or("")) {
            let at = position(text, r.end + 1);
            out.push((
                at,
                json!({"position": at, "label": "arg:", "kind": 2, "paddingRight": true,
                    "data": {"name": w, "uri": uri}}),
            ));
        }
    }
    out.into_iter()
        .filter(|(at, _)| {
            range.is_none_or(|r| {
                (r.start.line, r.start.character) <= (at.line, at.character)
                    && (at.line, at.character) <= (r.end.line, r.end.character)
            })
        })
        .map(|(_, v)| v)
        .collect()
}

fn js<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// `file://` plus the path, percent-encoded like `URI.file().toString()`.
fn file_uri(path: &std::path::Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn location(uri: &str, text: &str, r: std::ops::Range<usize>) -> Location {
    Location {
        uri: Uri::from_str(uri).expect("the client's URI parses"),
        range: range_of(text, r),
    }
}

/// Every word and its byte range.
pub fn words(text: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        let is_word = c.is_ascii_alphanumeric() || c == '_';
        match (start, is_word) {
            (None, true) if !c.is_ascii_digit() => start = Some(i),
            (Some(s), false) => {
                out.push((text[s..i].to_string(), s..i));
                start = None;
            }
            _ => {}
        }
    }
    out
}

fn previous_word(text: &str, before: usize) -> Option<String> {
    words(&text[..before]).pop().map(|(w, _)| w)
}

fn word_at(text: &str, p: Position) -> Option<(String, std::ops::Range<usize>)> {
    let at = offset(text, p);
    words(text)
        .into_iter()
        .find(|(_, r)| r.start <= at && at <= r.end)
}

/// Byte offset of an LSP position, with the server's own UTF-16 arithmetic.
pub fn offset(text: &str, p: Position) -> usize {
    let bytes = text.as_bytes();
    let mut line = 0;
    let mut i = 0;
    while line < p.line {
        match bytes.get(i) {
            None => return text.len(),
            Some(b'\n') => line += 1,
            Some(b'\r') if bytes.get(i + 1) != Some(&b'\n') => line += 1,
            _ => {}
        }
        i += 1;
    }
    let mut units = 0;
    for (j, ch) in text[i..].char_indices() {
        if units >= p.character || ch == '\n' || ch == '\r' {
            return i + j;
        }
        units += ch.len_utf16() as u32;
    }
    text.len()
}

pub fn position(text: &str, byte: usize) -> Position {
    let mut line = 0;
    let mut line_start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < byte.min(text.len()) {
        match bytes[i] {
            b'\n' => {
                line += 1;
                line_start = i + 1;
            }
            b'\r' if bytes.get(i + 1) != Some(&b'\n') => {
                line += 1;
                line_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let character: usize = text[line_start..byte.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum();
    Position::new(line, character as u32)
}

fn range_of(text: &str, r: std::ops::Range<usize>) -> Range {
    Range::new(position(text, r.start), position(text, r.end))
}

fn diagnostics(text: &str) -> Vec<Diagnostic> {
    words(text)
        .into_iter()
        .filter_map(|(w, r)| {
            let (severity, tags) = match w.as_str() {
                "error" => (DiagnosticSeverity::ERROR, None),
                "warning" => (DiagnosticSeverity::WARNING, None),
                "info" => (DiagnosticSeverity::INFORMATION, None),
                "hint" => (DiagnosticSeverity::HINT, None),
                "unused" => (
                    DiagnosticSeverity::HINT,
                    Some(vec![DiagnosticTag::UNNECESSARY]),
                ),
                "deprecated" => (
                    DiagnosticSeverity::WARNING,
                    Some(vec![DiagnosticTag::DEPRECATED]),
                ),
                _ => return None,
            };
            Some(Diagnostic {
                range: range_of(text, r),
                severity: Some(severity),
                code: Some(NumberOrString::String(w.clone())),
                source: Some("fake".into()),
                message: format!("found {w}"),
                tags,
                ..Default::default()
            })
        })
        .collect()
}

fn signature_help(text: &str, p: Position) -> Option<SignatureHelp> {
    let at = offset(text, p);
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let before = &text[line_start..at];
    // The innermost `NAME(` that is not closed before the cursor.
    let mut depth = 0i32;
    let mut commas = 0u32;
    for (i, c) in before.char_indices().rev() {
        match c {
            ')' => depth += 1,
            ',' if depth == 0 => commas += 1,
            '(' if depth > 0 => depth -= 1,
            '(' => {
                let name = words(&before[..i]).pop().filter(|(_, r)| r.end == i)?.0;
                let signature = |params: &[&str]| SignatureInformation {
                    label: format!("{name}({}) -> i32", params.join(", ")),
                    documentation: Some(Documentation::String(format!("Calls {name}"))),
                    parameters: Some(
                        params
                            .iter()
                            .map(|p| ParameterInformation {
                                label: ParameterLabel::Simple(p.to_string()),
                                documentation: p
                                    .starts_with("a:")
                                    .then(|| Documentation::String("the first".into())),
                            })
                            .collect(),
                    ),
                    active_parameter: None,
                };
                // `over…` has two overloads.
                let signatures = if name.starts_with("over") {
                    vec![signature(&["a: i32"]), signature(&["a: i32", "b: i32"])]
                } else {
                    vec![signature(&["a: i32", "b: i32"])]
                };
                return Some(SignatureHelp {
                    signatures,
                    active_signature: Some(0),
                    active_parameter: Some(commas),
                });
            }
            _ => {}
        }
    }
    None
}

fn format_edits(text: &str, range: Option<Range>) -> Vec<TextEdit> {
    let mut out = Vec::new();
    let mut start = 0;
    for (n, line) in text.split('\n').enumerate() {
        let n = n as u32;
        let content = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = content.trim_end_matches([' ', '\t']);
        let in_range = range.is_none_or(|r| r.start.line <= n && n <= r.end.line);
        if in_range && trimmed.len() < content.len() {
            let a = start + trimmed.len();
            let b = start + content.len();
            out.push(TextEdit {
                range: range_of(text, a..b),
                new_text: String::new(),
            });
        }
        start += line.len() + 1;
    }
    out
}

/// Folding ranges: a `{` to the line before its `}`, and runs of `//` lines.
fn folding_ranges(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut comment_start: Option<usize> = None;
    let lines: Vec<&str> = text.split('\n').collect();
    let flush = |start: &mut Option<usize>, end: usize, out: &mut Vec<Value>| {
        if let Some(s) = start.take()
            && end > s
        {
            out.push(json!({"startLine": s, "endLine": end, "kind": "comment"}));
        }
    };
    for (n, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("//") {
            comment_start.get_or_insert(n);
        } else {
            flush(&mut comment_start, n.saturating_sub(1), &mut out);
        }
        for c in line.chars() {
            match c {
                '{' => stack.push(n),
                '}' => {
                    if let Some(s) = stack.pop()
                        && n > s + 1
                    {
                        out.push(json!({"startLine": s, "endLine": n - 1}));
                    }
                }
                _ => {}
            }
        }
    }
    flush(&mut comment_start, lines.len().saturating_sub(1), &mut out);
    out
}

/// The word at `p`, then its line, then the whole document.
fn selection_chain(text: &str, p: Position) -> Value {
    let at = offset(text, p);
    let line = Position::new(p.line, 0);
    let line_start = offset(text, line);
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |i| line_start + i);
    let doc = json!({"range": js(&range_of(text, 0..text.len()))});
    let line_node = json!({"range": js(&range_of(text, line_start..line_end)), "parent": doc});
    match word_at(text, p) {
        Some((_, r)) if r.start <= at => {
            json!({"range": js(&range_of(text, r)), "parent": line_node})
        }
        _ => line_node,
    }
}

/// On-type formatting: the spaces right before the typed character go.
fn on_type_edits(text: &str, position: Option<Position>) -> Vec<TextEdit> {
    let Some(p) = position else {
        return Vec::new();
    };
    let at = offset(text, p);
    let typed = at.saturating_sub(1);
    let before = text[..typed].trim_end_matches([' ', '\t']);
    if before.len() == typed {
        return Vec::new();
    }
    vec![TextEdit {
        range: range_of(text, before.len()..typed),
        new_text: String::new(),
    }]
}

fn code_actions(uri: &str, text: &str, params: &Value, extra: usize) -> Vec<CodeActionOrCommand> {
    let mut out = Vec::new();
    for i in 1..=extra {
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: format!("Extra {i}"),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            ..Default::default()
        }));
    }
    let diags: Vec<Diagnostic> =
        serde_json::from_value(params["context"]["diagnostics"].clone()).unwrap_or_default();
    let uri_parsed = Uri::from_str(uri).expect("the client's URI parses");
    // On the word `stuck`, the only refactoring is one the server cannot offer here.
    if let Ok(range) = serde_json::from_value::<Range>(params["range"].clone())
        && word_at(text, range.start).is_some_and(|(w, _)| w == "stuck")
    {
        return vec![CodeActionOrCommand::CodeAction(CodeAction {
            title: "Extract 'stuck'".into(),
            kind: Some(CodeActionKind::REFACTOR_EXTRACT),
            disabled: Some(lsp_types::CodeActionDisabled {
                reason: "Nothing to extract".into(),
            }),
            ..Default::default()
        })];
    }
    for d in diags
        .iter()
        .filter(|d| d.code == Some(NumberOrString::String("error".into())))
    {
        let mut changes = HashMap::new();
        changes.insert(
            uri_parsed.clone(),
            vec![TextEdit {
                range: d.range,
                new_text: "fixed".into(),
            }],
        );
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: "Replace 'error' with 'fixed'".into(),
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![d.clone()]),
            edit: Some(WorkspaceEdit {
                changes: Some(changes),
                ..Default::default()
            }),
            is_preferred: Some(true),
            ..Default::default()
        }));
    }
    if let Ok(range) = serde_json::from_value::<Range>(params["range"].clone())
        && let Some((w, r)) = word_at(text, range.start)
    {
        let mut changes = HashMap::new();
        changes.insert(
            uri_parsed.clone(),
            vec![TextEdit {
                range: range_of(text, r),
                new_text: w.to_uppercase(),
            }],
        );
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: format!("Uppercase '{w}'"),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            edit: Some(WorkspaceEdit {
                changes: Some(changes),
                ..Default::default()
            }),
            ..Default::default()
        }));
    }
    if let Ok(range) = serde_json::from_value::<Range>(params["range"].clone())
        && let Some((w, r)) = word_at(text, range.start)
        && w == "lazy"
    {
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: "Extract 'lazy'".into(),
            kind: Some(CodeActionKind::REFACTOR_EXTRACT),
            data: Some(json!({"uri": uri, "range": range_of(text, r)})),
            ..Default::default()
        }));
    }
    // On the word `broken`, a quick fix whose edits overlap, which the client refuses.
    if let Ok(range) = serde_json::from_value::<Range>(params["range"].clone())
        && let Some((w, r)) = word_at(text, range.start)
        && w == "broken"
    {
        let edit = TextEdit {
            range: range_of(text, r),
            new_text: "fixed".into(),
        };
        let mut changes = HashMap::new();
        changes.insert(uri_parsed.clone(), vec![edit.clone(), edit]);
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: "Fix 'broken'".into(),
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(WorkspaceEdit {
                changes: Some(changes),
                ..Default::default()
            }),
            ..Default::default()
        }));
    }
    // On `bad` and `fail`, a quick fix that is only a command: one nobody has, and one the
    // server lists and answers with an error.
    if let Ok(range) = serde_json::from_value::<Range>(params["range"].clone())
        && let Some((w, _)) = word_at(text, range.start)
        && let Some(command) = match w.as_str() {
            "bad" => Some("no.such.command"),
            "fail" => Some("fake.fail"),
            _ => None,
        }
    {
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: format!("Run '{command}'"),
            kind: Some(CodeActionKind::QUICKFIX),
            command: Some(Command {
                title: format!("Run '{command}'"),
                command: command.into(),
                arguments: Some(vec![json!(uri)]),
            }),
            ..Default::default()
        }));
    }
    out.push(CodeActionOrCommand::CodeAction(CodeAction {
        title: "Run Fake Command".into(),
        kind: Some(CodeActionKind::SOURCE),
        command: Some(Command {
            title: "Run Fake Command".into(),
            command: "fake.applyEdit".into(),
            arguments: Some(vec![json!(uri)]),
        }),
        ..Default::default()
    }));
    out
}

/// `codeAction/resolve`: the edit of an action that left it out (it replaces the word
/// in its `data` with `extracted`).
fn resolve_code_action(params: &Value) -> Value {
    let mut action = params.clone();
    let data = &params["data"];
    if let Some(uri) = data["uri"].as_str() {
        action["edit"] =
            json!({"changes": {uri: [{"range": data["range"], "newText": "extracted"}]}});
    }
    action
}

/// One edit turning `old` into `new`: the tokens between their common prefix and suffix
/// (in the five-number units of `SemanticTokensEdit`).
fn token_edits(old: &[SemanticToken], new: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if prefix == old.len() && prefix == new.len() {
        return Vec::new();
    }
    vec![SemanticTokensEdit {
        start: (prefix * 5) as u32,
        delete_count: ((old.len() - prefix - suffix) * 5) as u32,
        data: Some(new[prefix..new.len() - suffix].to_vec()),
    }]
}

/// Tokens in LSP's relative encoding: keywords, defined words (declaration where defined).
fn semantic_tokens(text: &str, kinds: &HashMap<String, String>) -> Vec<SemanticToken> {
    let ws = words(text);
    let mut out = Vec::new();
    let (mut last_line, mut last_start) = (0u32, 0u32);
    for (i, (w, r)) in ws.iter().enumerate() {
        let after = i.checked_sub(1).map(|j| ws[j].0.as_str());
        let (ty, declaration) = if KEYWORDS.contains(&w.as_str()) {
            (0, false)
        } else {
            let definer = match after {
                Some(k) if DEFINERS.contains(&k) => Some((k, true)),
                _ => kinds.get(w).map(|k| (k.as_str(), false)),
            };
            match definer {
                Some(("fn", d)) => (1, d),
                Some(("let", d)) => (2, d),
                Some(("type" | "struct", d)) => (3, d),
                _ => continue,
            }
        };
        let p = position(text, r.start);
        let length: usize = text[r.clone()].chars().map(char::len_utf16).sum();
        let delta_line = p.line - last_line;
        let delta_start = if delta_line == 0 {
            p.character - last_start
        } else {
            p.character
        };
        out.push(SemanticToken {
            delta_line,
            delta_start,
            length: length as u32,
            token_type: ty,
            token_modifiers_bitset: u32::from(declaration),
        });
        last_line = p.line;
        last_start = p.character;
    }
    out
}
