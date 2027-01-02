//! Extensions at work in a window: a stand-in for VS Code's extension host (in Perl, which macOS
//! and Linux both have) writes down what it is told and plays what an extension would do. The
//! last test runs the real host and real extensions, by hand.
use crate::support::{
    Harness,
    fake::{counts, marked, set_text, setup},
};
use gpui::TestAppContext;
use nv_extensions::{Build, Fetch, FetchError, Gallery, Store, Version};
use nv_process::CancelToken;
use nv_shell::extensions::{Extensions, load_extensions, reload_extensions};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use zip::{ZipWriter, write::SimpleFileOptions};

/// Writes each message it gets as a line to `log`, sends what the test puts into `do`, and
/// answers a formatter's request with what the test put into `answer`.
const STAND_IN: &str = r##"
use strict; use IO::Socket::UNIX; use IO::Select; use JSON::PP; use File::Basename;
my $dir = dirname(dirname($0)); my $json = JSON::PP->new->canonical->allow_nonref;
my $s = IO::Socket::UNIX->new(Peer => $ENV{VSCODE_EXTHOST_IPC_HOOK}) or die "no socket";
open(my $log, '>>', "$dir/log"); $log->autoflush(1);
my $id = 0; my $n = 0; my $sel = IO::Select->new($s);
sub put { my $d = shift; syswrite($s, pack('CNNN', 1, ++$id, 0, length $d) . $d); }
sub raw { my $n = shift; my $b = ''; while (length $b < $n) { my $r = sysread($s, $b, $n - length $b, length $b); exit 0 unless $r; } $b }
sub get { my ($k, $i, $a, $n) = unpack('CNNN', raw(13)); my $d = $n ? raw($n) : ''; return $k == 1 ? $d : undef; }
sub note { print $log $json->encode($_[0]), "\n"; }
sub mixed {
    my $n = ord $_[0]; my $b = substr($_[0], 1); my @all;
    for (1 .. $n) {
        my $t = ord $b; $b = substr($b, 1);
        $b = substr($b, 4) if $t == 3; # how many byte arrays follow: none in these tests
        if ($t == 4) { push @all, undef; next; }
        my $l = unpack('N', $b); push @all, $json->decode(substr($b, 4, $l)); $b = substr($b, 4 + $l);
    }
    return \@all;
}
sub slurp { open(my $f, '<', $_[0]) or return undef; local $/; <$f> }
put("\x02"); my $init; $init = get() until defined $init; note({method => 'init', args => [$json->decode($init)]}); put("\x01");
while (1) {
    my $next = "$dir/do/" . ($n + 1);
    if (-e $next) {
        $n++; my ($actor, $method, $args) = @{$json->decode(slurp($next))};
        my $a = $json->encode($args);
        put(pack('CNCC', 1, $n, $actor, length $method) . $method . pack('N', length $a) . $a);
    }
    next unless $sel->can_read(0.01);
    my $m = get(); next unless defined $m;
    my ($k, $req) = unpack('CN', $m);
    if ($k >= 1 && $k <= 4) {
        my ($actor, $len) = unpack('CC', substr($m, 5));
        my $method = substr($m, 7, $len);
        my $args = $k < 3 ? $json->decode(substr($m, 11 + $len)) : mixed(substr($m, 7 + $len));
        note({method => $method, args => $args, actor => $actor});
        my $a = $method =~ /^\$provide|^\$resolve|^\$execute|^\$validate|^\$getCh|^\$getSess|^\$createSess/ ? slurp("$dir/answer") : undef;
        put(defined $a ? pack('CNN', 9, $req, length $a) . $a : pack('CN', 7, $req));
    } elsif ($k >= 7) {
        my $v = $k == 9 || $k == 11 ? $json->decode(substr($m, 9)) : undef;
        note({method => "reply", to => $req, kind => $k, value => $v});
    }
}
"##;

/// Nothing is ever fetched.
struct NoNet;

impl Fetch for NoNet {
    fn get(&self, _: &str, _: &CancelToken) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Failed("no net".into()))
    }
    fn download(&self, _: &str, _: &Path, _: u64, _: &CancelToken) -> Result<(), FetchError> {
        Err(FetchError::Failed("no net".into()))
    }
}

const BUILD: Build = Build {
    target: "test",
    version: "1",
    sha256: "",
};

struct Play {
    h: Harness,
    root: PathBuf,
    asked: std::cell::Cell<u32>,
}

/// Puts an extension with `manifest` into the store at `dir`.
fn add(dir: &Path, name: &str, manifest: Value) {
    let mut m = json!({"publisher": "a", "name": name, "version": "1.0.0", "main": "./main.js",
        "engines": {"vscode": "^1.90.0"}, "displayName": name});
    for (k, v) in manifest.as_object().unwrap() {
        m[k] = v.clone();
    }
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("extension/package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(m.to_string().as_bytes()).unwrap();
    let file = dir.join("package.vsix");
    std::fs::write(&file, zip.finish().unwrap().into_inner()).unwrap();
    let store = Store::new(dir.join("extensions"));
    store
        .install(&file, None, &Version::new(1, 143, 0))
        .unwrap();
}

fn load(h: &Harness, cx: &mut TestAppContext, build: Build) {
    let dir = h.dir.join("app");
    cx.update(|cx| {
        let gallery = Gallery::new(Box::new(NoNet), "darwin-arm64", Version::new(1, 143, 0));
        let all = Extensions::new(
            Store::new(dir.join("extensions")),
            gallery,
            dir.join("pictures"),
        );
        load_extensions(all.with_runtime(dir.join("data"), Some(build)), cx);
    });
    cx.run_until_parked();
}

impl Play {
    /// A window with extension `a.tool`, for JavaScript unless `manifest` says otherwise.
    fn new(cx: &mut TestAppContext, manifest: Value) -> Play {
        let h = setup(cx, &[]);
        let root = h.dir.join("app/data/runtime/1");
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::fs::create_dir_all(root.join("do")).unwrap();
        std::os::unix::fs::symlink("/usr/bin/perl", root.join("node")).unwrap();
        std::fs::write(root.join("out/bootstrap-fork.js"), STAND_IN).unwrap();
        add(&h.dir.join("app"), "tool", manifest);
        load(&h, cx, BUILD);
        Play {
            h,
            root,
            asked: 0.into(),
        }
    }

    fn javascript(cx: &mut TestAppContext) -> Play {
        Play::new(cx, json!({"activationEvents": ["onLanguage:javascript"]}))
    }

    fn log(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.root.join("log")).unwrap_or_default();
        // The last line may be half there.
        text.lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The arguments of every call of `method` so far.
    fn told(&self, method: &str) -> Vec<Value> {
        let all = self.log().into_iter().filter(|l| l["method"] == method);
        all.map(|l| l["args"].clone()).collect()
    }

    fn wait(&self, cx: &mut TestAppContext, method: &str, times: usize) -> Value {
        until(cx, method, |_| self.told(method).len() >= times);
        self.told(method)[times - 1].clone()
    }

    /// Has an extension call `method` of the editor.
    fn ask(&self, actor: &str, method: &str, args: Value) -> u32 {
        let id = (1..=87u8)
            .find(|i| nv_exthost::main_actor(*i) == Some(actor))
            .unwrap();
        self.asked.set(self.asked.get() + 1);
        let n = self.asked.get();
        let half = self.root.join("half");
        std::fs::write(&half, json!([id, method, args]).to_string()).unwrap();
        std::fs::rename(half, self.root.join(format!("do/{n}"))).unwrap();
        n
    }

    fn reply(&self, cx: &mut TestAppContext, to: u32) -> Value {
        let find = || {
            let mut log = self.log().into_iter();
            log.find(|l| l["method"] == "reply" && l["to"] == to)
        };
        until(cx, "the editor's answer", |_| find().is_some());
        find().unwrap()
    }

    fn answers(&self, answer: Value) {
        std::fs::write(self.root.join("answer"), answer.to_string()).unwrap();
    }

    /// Opens a JavaScript file and waits until the extensions have it.
    fn open(&self, cx: &mut TestAppContext, name: &str, text: &str) -> PathBuf {
        let p = self.h.file(name, text);
        self.h.open(cx, &p);
        until(cx, "the document", |_| {
            let all = self.told("$acceptDocumentsAndEditorsDelta");
            let of = |d: &Value| d[0]["addedDocuments"][0]["uri"]["path"].as_str() == p.to_str();
            all.iter().any(of)
        });
        p
    }

    fn running(&self) -> usize {
        self.told("init").len()
    }
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

/// Runs the app until `done` holds. The stand-in answers within milliseconds.
fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(std::time::Instant::now() < limit, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Lets the other programs run for a while: nothing is to happen.
fn pause(cx: &mut TestAppContext, ms: u64) {
    for _ in 0..ms / 10 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn range(a: u32, b: u32, c: u32, d: u32) -> Value {
    json!({"startLineNumber": a, "startColumn": b, "endLineNumber": c, "endColumn": d})
}

fn with(mut a: Value, b: Value) -> Value {
    for (k, v) in b.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

#[gpui::test]
fn nothing_runs_until_a_file_needs_it_and_then_it_hears_every_edit(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let other = p.h.file("a.txt", "x");
    p.h.open(cx, &other);
    pause(cx, 100);
    assert_eq!(p.running(), 0, "nobody waits for plain text");

    let js = p.open(cx, "a.js", "one\r\ntwo ü𝄞\r\n");
    let init = p.wait(cx, "init", 1);
    let all = init[0]["extensions"]["allExtensions"].as_array().unwrap();
    assert_eq!(all[0]["id"], "a.tool");
    let events = p.told("$activateByEvent");
    assert!(
        events.contains(&json!(["onLanguage:javascript", 0])),
        "{events:?}"
    );
    let docs = p.told("$acceptDocumentsAndEditorsDelta");
    let doc = docs
        .iter()
        .map(|d| &d[0]["addedDocuments"][0])
        .find(|d| d["languageId"] == "javascript")
        .unwrap();
    assert_eq!(doc["lines"], json!(["one", "two ü𝄞", ""]));
    assert_eq!(
        (&doc["EOL"], &doc["versionId"]),
        (&json!("\r\n"), &json!(1))
    );
    until(cx, "the editor", |_| {
        let all = p.told("$acceptDocumentsAndEditorsDelta");
        let id = all
            .iter()
            .rev()
            .find_map(|d| d[0]["newActiveEditor"].as_str().map(String::from));
        all.iter().any(|d| {
            let e = &d[0]["addedEditors"][0];
            e["documentUri"]["path"].as_str() == js.to_str() && e["id"].as_str() == id.as_deref()
        })
    });

    cx.simulate_input(p.h.any, "ab");
    let change = p.wait(cx, "$acceptModelChanged", 2);
    assert_eq!(change[1]["versionId"], 3);
    assert_eq!(change[1]["changes"][0]["text"], "b");
    assert_eq!(change[1]["changes"][0]["rangeOffset"], 1);
    assert_eq!(change[2], true, "it has unsaved changes");
    keys(&p.h, cx, "cmd-s");
    p.wait(cx, "$acceptModelSaved", 1);
    keys(&p.h, cx, "cmd-w");
    until(cx, "the document to close", |_| {
        let all = p.told("$acceptDocumentsAndEditorsDelta");
        all.iter()
            .any(|d| d[0]["removedDocuments"][0]["path"].as_str() == js.to_str())
    });
}

#[gpui::test]
fn problems_show_until_their_owner_or_its_host_is_gone(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let js = p.open(cx, "a.js", "let x\n");
    let uri = json!({"scheme": "file", "path": js});
    let one = with(
        range(1, 5, 1, 6),
        json!({"message": "unused", "severity": 4}),
    );
    let two = with(
        range(1, 1, 1, 4),
        json!({"message": "no let", "severity": 8}),
    );
    let n = p.ask(
        "MainThreadDiagnostics",
        "$changeMany",
        json!(["lint", [[uri, [one, two]]]]),
    );
    p.reply(cx, n);
    let shown = |cx: &mut TestAppContext| (counts(&p.h, cx).errors, counts(&p.h, cx).warnings);
    until(cx, "the problems", |cx| shown(cx) == (1, 1));
    p.ask(
        "MainThreadDiagnostics",
        "$changeMany",
        json!(["lint", [[uri, [one]]]]),
    );
    until(cx, "one to go", |cx| shown(cx) == (0, 1));
    p.ask("MainThreadDiagnostics", "$clear", json!(["lint"]));
    until(cx, "the other to go", |cx| shown(cx) == (0, 0));
    p.ask(
        "MainThreadDiagnostics",
        "$changeMany",
        json!(["lint", [[uri, [two]]]]),
    );
    until(cx, "it to come back", |cx| shown(cx) == (1, 0));
    // Switched off, an extension takes what it shows with it.
    let store = Store::new(p.h.dir.join("app/extensions"));
    let id = nv_extensions::ExtensionId::parse("a.tool").unwrap();
    store.set_enabled(&id, false).unwrap();
    cx.update(reload_extensions);
    until(cx, "all to go", |cx| shown(cx) == (0, 0));
}

#[gpui::test]
fn an_extension_formats_and_the_setting_says_which_one(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "a  =  1\n");
    let of = |who: &str| json!({"value": who, "_lower": who});
    let js = json!([{"$serialized": true, "language": "javascript"}]);
    let css = json!([{"$serialized": true, "language": "css"}]);
    for (n, filter, who) in [(1, &js, "a.tool"), (2, &js, "b.other"), (3, &css, "a.tool")] {
        let args = json!([n, filter, of(who), "x"]);
        let asked = p.ask(
            "MainThreadLanguageFeatures",
            "$registerDocumentFormattingSupport",
            args,
        );
        p.reply(cx, asked);
    }
    p.answers(json!([{"range": range(1, 1, 1, 8), "text": "a = 1"}]));
    let settings =
        p.h.file("user.json", r#"{"[javascript]": {"editor.tabSize": 2}}"#);
    cx.update(|cx| nv_shell::load_user_settings(cx, settings.clone()));
    cx.run_until_parked();
    // Two could: the user says which, and that is kept.
    keys(&p.h, cx, "shift-alt-f");
    let rows: Vec<String> = quick(&p, cx).into_iter().map(|r| r.0).collect();
    assert_eq!(rows, ["b.other", "tool"], "the latest first");
    keys(&p.h, cx, "down enter");
    until(cx, "the formatting", |cx| {
        marked(&p.h, cx).replace('|', "") == "a = 1\n"
    });
    let asked = p.wait(cx, "$provideDocumentFormattingEdits", 1);
    assert_eq!(asked[0], 1, "the one that was picked");
    assert_eq!(asked[2], json!({"tabSize": 2, "insertSpaces": true}));
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    let block = json!({"editor.tabSize": 2, "editor.defaultFormatter": "a.tool"});
    assert_eq!(kept["[javascript]"], block);

    // Another one just for now.
    p.h.window
        .update(cx, |wb, window, cx| wb.format_document_with(window, cx))
        .unwrap();
    let rows = quick(&p, cx);
    assert_eq!(rows[1].1.as_deref(), Some("(default)"));
    assert_eq!(rows[2].0, "Configure Default Formatter...");
    keys(&p.h, cx, "enter");
    let asked = p.wait(cx, "$provideDocumentFormattingEdits", 2);
    assert_eq!(asked[0], 2);

    std::fs::write(
        &settings,
        r#"{"[javascript]": {"editor.defaultFormatter": "a.tool"}, "editor.formatOnSave": true}"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, settings.clone()));
    cx.run_until_parked();
    set_text(&p.h, cx, "a  =  1\n");
    keys(&p.h, cx, "cmd-s");
    let asked = p.wait(cx, "$provideDocumentFormattingEdits", 3);
    assert_eq!(asked[0], 1, "the one that was chosen");
    let file = p.h.dir.join("a.js");
    until(cx, "the save", |_| {
        std::fs::read_to_string(&file).unwrap() == "a = 1\n"
    });
}

/// The titles of the quick fix list.
fn fixes(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let list = wb.code_action_widget();
            list.map_or_else(Vec::new, |w| w.read(cx).rows())
        })
        .unwrap()
}

#[gpui::test]
fn a_quick_fix_is_completed_applied_and_its_command_run(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let js = p.open(cx, "a.js", "let x\n");
    let js_only = json!([{"language": "javascript"}]);
    let kinds = |k: &str| json!({"providedKinds": [k]});
    let args = json!([4, js_only, kinds("quickfix"), "x", "a.tool", true]);
    let n = p.ask(
        "MainThreadLanguageFeatures",
        "$registerCodeActionSupport",
        args,
    );
    p.reply(cx, n);
    let n = p.ask(
        "MainThreadCommands",
        "$registerCommand",
        json!(["tool.fixed"]),
    );
    p.reply(cx, n);
    let edit = json!({"edits": [{"resource": {"scheme": "file", "path": js}, "versionId": 1,
        "textEdit": {"range": range(1, 1, 1, 4), "text": "const"}}]});
    // One answer for both questions: the list, and what the chosen one left out.
    let command = json!({"id": "tool.fixed", "title": "", "arguments": [5]});
    p.answers(json!({
        "cacheId": 9, "edit": edit, "command": command,
        "actions": [{"cacheId": [9, 0], "title": "Use const", "kind": "quickfix"},
            {"cacheId": [9, 1], "title": "Not now", "kind": "quickfix", "disabled": "no"}],
    }));
    until(cx, "the list", |cx| {
        keys(&p.h, cx, "cmd-.");
        !fixes(&p.h, cx).is_empty()
    });
    assert_eq!(fixes(&p.h, cx), ["# Quick Fix", "Use const"]);
    keys(&p.h, cx, "enter");
    until(cx, "the fix", |cx| {
        marked(&p.h, cx).replace('|', "") == "const x\n"
    });
    let asked = p.wait(cx, "$resolveCodeAction", 1);
    assert_eq!((&asked[0], &asked[1]), (&json!(4), &json!([9, 0])));
    let ran = p.wait(cx, "$executeContributedCommand", 1);
    assert_eq!(ran, json!(["tool.fixed", 5]));
}

#[gpui::test]
fn saving_runs_the_fixes_of_extensions_first(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let js = p.open(cx, "a.js", "let x\n");
    let args = json!([4, [{"language": "javascript"}], {"providedKinds": ["source.fixAll.tool"]},
        "x", "a.tool", false]);
    let n = p.ask(
        "MainThreadLanguageFeatures",
        "$registerCodeActionSupport",
        args,
    );
    p.reply(cx, n);
    let edit = json!({"edits": [{"resource": {"scheme": "file", "path": js}, "versionId": 2,
        "textEdit": {"range": range(1, 2, 1, 5), "text": "const"}}]});
    p.answers(json!({"cacheId": 1, "actions": [
        {"cacheId": [1, 0], "title": "Fix all", "kind": "source.fixAll.tool", "edit": edit}]}));
    p.h.window
        .update(cx, |wb, _, _| {
            let text = r#"{"editor.codeActionsOnSave": {"source.fixAll.tool": "explicit"}}"#;
            wb.settings.set_user(Some(text)).unwrap();
        })
        .unwrap();
    cx.simulate_input(p.h.any, "y");
    keys(&p.h, cx, "cmd-s");
    until(cx, "the save", |_| {
        std::fs::read_to_string(&js).unwrap() == "yconst x\n"
    });
}

#[gpui::test]
fn a_message_waits_for_its_button_and_a_closed_one_answers_too(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    let buttons = json!([
        {"title": "Yes", "isCloseAffordance": false, "handle": 7},
        {"title": "No", "isCloseAffordance": false, "handle": 8},
    ]);
    let args = json!([2, "Use the folder's ESLint?", {}, buttons]);
    let find = |cx: &mut TestAppContext| {
        p.h.window
            .update(cx, |wb, _, _| {
                let all = wb.notifications().items().iter();
                all.filter(|n| n.text().contains("ESLint"))
                    .map(|n| n.id())
                    .next()
            })
            .unwrap()
    };
    let first = p.ask("MainThreadMessageService", "$showMessage", args.clone());
    until(cx, "the message", |cx| find(cx).is_some());
    let id = find(cx).unwrap();
    p.h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(id, 1, window, cx)
        })
        .unwrap();
    assert_eq!(p.reply(cx, first)["value"], 8);

    until(cx, "it to close", |cx| find(cx).is_none());
    let second = p.ask("MainThreadMessageService", "$showMessage", args);
    until(cx, "the message", |cx| find(cx).is_some());
    let id = find(cx).unwrap();
    p.h.window
        .update(cx, |wb, window, cx| wb.close_notification(id, window, cx))
        .unwrap();
    assert_eq!(p.reply(cx, second)["kind"], 7, "an empty answer");
}

/// An extension with commands, which starts for nothing else.
fn commander(cx: &mut TestAppContext) -> Play {
    Play::new(
        cx,
        json!({"contributes": {
            "commands": [
                {"command": "tool.go", "title": "Go", "category": "Tool"},
                {"command": "tool.hidden", "title": "Hidden"},
                {"command": "tool.ready", "title": "Ready", "enablement": "tool.isReady"},
            ],
            "menus": {"commandPalette": [{"command": "tool.hidden", "when": "false"}]},
        }}),
    )
}

fn listed(p: &Play, cx: &mut TestAppContext, title: &str) -> bool {
    keys(&p.h, cx, "cmd-shift-p");
    cx.simulate_input(p.h.any, title);
    cx.run_until_parked();
    let rows =
        p.h.window
            .update(cx, |wb, _, cx| {
                let quick = wb.quick.as_ref().unwrap();
                let items = quick.picker.read(cx).items().iter();
                items.map(|i| i.label.clone()).collect::<Vec<String>>()
            })
            .unwrap();
    keys(&p.h, cx, "escape");
    rows.iter().any(|r| r == title)
}

#[gpui::test]
fn a_command_is_listed_before_its_extension_runs_and_starts_it(cx: &mut TestAppContext) {
    let p = commander(cx);
    let file = p.h.file("a.txt", "x");
    p.h.open(cx, &file);
    assert!(listed(&p, cx, "Tool: Go"));
    assert!(!listed(&p, cx, "Hidden") && !listed(&p, cx, "Ready"));
    assert_eq!(p.running(), 0);
    let run = |cx: &mut TestAppContext| {
        p.h.window
            .update(cx, |wb, window, cx| wb.run_command("tool.go", window, cx))
            .unwrap();
    };
    run(cx);
    assert_eq!(
        p.wait(cx, "$executeContributedCommand", 1),
        json!(["tool.go"])
    );
    assert!(
        p.told("$activateByEvent")
            .contains(&json!(["onCommand:tool.go", 0]))
    );
    run(cx);
    p.wait(cx, "$executeContributedCommand", 2);
    assert_eq!(p.running(), 1);

    let n = p.ask(
        "MainThreadCommands",
        "$executeCommand",
        json!(["setContext", ["tool.isReady", true], false]),
    );
    p.reply(cx, n);
    assert!(listed(&p, cx, "Ready"));

    // Without the extension there is no command.
    let store = Store::new(p.h.dir.join("app/extensions"));
    let id = nv_extensions::ExtensionId::parse("a.tool").unwrap();
    store.set_enabled(&id, false).unwrap();
    cx.update(reload_extensions);
    until(cx, "the command to go", |cx| !listed(&p, cx, "Tool: Go"));
}

#[gpui::test]
fn a_status_bar_item_shows_and_runs_its_command(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    let command = json!({"id": "tool.status", "title": "", "arguments": [1, "two"]});
    let set = |text: &str| {
        json!(["7", "a.tool.state", "a.tool", "Tool", text, {"value": "All **well**"}, false,
            command, null, {"id": "statusBarItem.errorBackground"}, false, 100, null])
    };
    let shown = |cx: &mut TestAppContext| {
        p.h.window
            .update(cx, |wb, _, cx| {
                let model = wb.status_entries(cx);
                let all = model.visible(nv_shell::statusbar::Align::Right);
                let mut of = all.into_iter().filter(|e| e.name == "Tool");
                of.next().map(|e| (e.id, e.text.clone(), e.kind))
            })
            .unwrap()
    };
    p.ask("MainThreadStatusBar", "$setEntry", set("$(check) Tool"));
    until(cx, "the item", |cx| shown(cx).is_some());
    p.ask("MainThreadStatusBar", "$setEntry", set("$(error) Tool"));
    until(cx, "its new text", |cx| {
        shown(cx).unwrap().1 == "$(error) Tool"
    });
    let (id, _, kind) = shown(cx).unwrap();
    assert_eq!(kind, nv_shell::statusbar::Kind::Error);
    p.h.window
        .update(cx, |wb, window, cx| wb.click_status_entry(id, window, cx))
        .unwrap();
    let ran = p.wait(cx, "$executeContributedCommand", 1);
    assert_eq!(ran, json!(["tool.status", 1, "two"]));
    p.ask("MainThreadStatusBar", "$disposeEntry", json!(["7"]));
    until(cx, "it to go", |cx| shown(cx).is_none());
}

/// The open picker's rows: label, description, ticked.
fn quick(p: &Play, cx: &mut TestAppContext) -> Vec<(String, Option<String>, bool)> {
    let of = |wb: &mut nv_shell::workbench::Workbench, cx: &gpui::App| {
        let quick = wb.quick.as_ref()?;
        let items = quick.picker.read(cx).items().iter();
        let row =
            |i: &nv_palette::QuickPickItem| (i.label.clone(), i.description.clone(), i.checked);
        Some(items.map(row).collect())
    };
    let rows = p.h.window.update(cx, |wb, _, cx| of(wb, cx)).unwrap();
    rows.unwrap_or_default()
}

fn note(p: &Play, cx: &mut TestAppContext) -> Option<String> {
    let of = |wb: &mut nv_shell::workbench::Workbench, cx: &gpui::App| {
        let quick = wb.quick.as_ref()?;
        quick.picker.read(cx).message().map(str::to_string)
    };
    p.h.window.update(cx, |wb, _, cx| of(wb, cx)).unwrap()
}

#[gpui::test]
fn an_extension_asks_with_a_list(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    let items = json!([
        {"type": "separator", "label": "engines"},
        {"handle": 0, "label": "$(database) Postgres", "description": "5432"},
        {"handle": 1, "label": "MySQL", "description": "3306", "detail": "Oracle's"},
        {"handle": 2, "label": "SQLite"},
    ]);
    let show = |many: bool, n: i64| {
        let options = json!({"placeHolder": "Engine", "title": "New connection",
            "matchOnDescription": true, "canPickMany": many});
        let asked = p.ask("MainThreadQuickOpen", "$show", json!([n, options]));
        p.ask("MainThreadQuickOpen", "$setItems", json!([n, items]));
        asked
    };
    let n = show(false, 1);
    until(cx, "the rows", |cx| quick(&p, cx).len() == 3);
    assert_eq!(
        quick(&p, cx)[0],
        ("Postgres".into(), Some("5432".into()), false)
    );
    cx.simulate_input(p.h.any, "3306");
    assert_eq!(quick(&p, cx).len(), 1, "a match in the description");
    keys(&p.h, cx, "enter");
    assert_eq!(p.reply(cx, n)["value"], json!(1));
    assert!(quick(&p, cx).is_empty());

    // Closed without a choice.
    let n = show(false, 2);
    until(cx, "the rows", |cx| quick(&p, cx).len() == 3);
    keys(&p.h, cx, "escape");
    assert_eq!(p.reply(cx, n)["value"], Value::Null);

    // Several.
    let n = show(true, 3);
    until(cx, "the rows", |cx| quick(&p, cx).len() == 3);
    keys(&p.h, cx, "ctrl-space down down ctrl-space");
    assert_eq!(note(&p, cx).as_deref(), Some("2 Selected"));
    keys(&p.h, cx, "up ctrl-space ctrl-space");
    let ticked: Vec<bool> = quick(&p, cx).into_iter().map(|r| r.2).collect();
    assert_eq!(ticked, [true, false, true]);
    keys(&p.h, cx, "enter");
    assert_eq!(p.reply(cx, n)["value"], json!([0, 2]));
}

#[gpui::test]
fn an_extension_asks_for_text_and_checks_it(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    p.answers(json!({"content": "Too short", "severity": 3}));
    let options = json!({"prompt": "Password", "password": true, "ignoreFocusOut": true});
    let n = p.ask("MainThreadQuickOpen", "$input", json!([options, true]));
    until(cx, "the box", |cx| note(&p, cx).is_some());
    assert!(note(&p, cx).unwrap().starts_with("Password (Press"));
    cx.simulate_input(p.h.any, "pw");
    until(cx, "the verdict", |cx| {
        note(&p, cx).as_deref() == Some("Too short")
    });
    keys(&p.h, cx, "enter");
    assert!(note(&p, cx).is_some(), "a wrong text is not taken");
    // It is not readable, on screen or in the clipboard.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    keys(&p.h, cx, "cmd-a cmd-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("before"));
    p.answers(Value::Null);
    cx.simulate_input(p.h.any, "secret");
    until(cx, "the verdict", |cx| {
        note(&p, cx).unwrap().starts_with("Password")
    });
    keys(&p.h, cx, "enter");
    assert_eq!(p.reply(cx, n)["value"], json!("secret"));
}

#[gpui::test]
fn an_extension_keeps_and_changes_a_picker(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    let update = |v: Value| p.ask("MainThreadQuickOpen", "$createOrUpdate", json!([v]));
    update(json!({"id": 5, "type": "quickPick", "items": [{"handle": 0, "label": "One"}]}));
    update(
        json!({"id": 5, "visible": true, "title": "Pick", "buttons": [
        {"handle": -1, "iconPathDto": {"id": "arrow-left"}, "tooltip": "Back"}]}),
    );
    until(cx, "the picker", |cx| quick(&p, cx).len() == 1);
    cx.simulate_input(p.h.any, "t");
    assert_eq!(p.wait(cx, "$onDidChangeValue", 1), json!([5, "t"]));
    update(
        json!({"id": 5, "items": [{"handle": 0, "label": "Two"}, {"handle": 1, "label": "Three"}]}),
    );
    until(cx, "the new rows", |cx| quick(&p, cx).len() == 2);
    keys(&p.h, cx, "down enter");
    p.wait(cx, "$onDidAccept", 1);
    assert_eq!(p.told("$onDidChangeSelection"), [json!([5, [1]])]);
    assert_eq!(
        quick(&p, cx).len(),
        2,
        "it stays until its extension hides it"
    );
    assert!(p.told("$onDidHide").is_empty());
    update(json!({"id": 5, "visible": false}));
    assert_eq!(p.wait(cx, "$onDidHide", 1), json!([5]));
    assert!(quick(&p, cx).is_empty());
    // Shown again, and closed by the user.
    update(json!({"id": 5, "visible": true}));
    until(cx, "the picker", |cx| quick(&p, cx).len() == 2);
    keys(&p.h, cx, "escape");
    p.wait(cx, "$onDidHide", 2);
}

/// An extension with lists of its own in the side bar.
fn lister(cx: &mut TestAppContext) -> Play {
    Play::new(
        cx,
        json!({"contributes": {
            "viewsContainers": {"activitybar": [{"id": "box", "title": "Box", "icon": "b.svg"}]},
            "views": {"box": [
                {"id": "box.things", "name": "Things"},
                {"id": "box.more", "name": "More", "visibility": "collapsed"},
                {"id": "box.never", "name": "Never", "when": "box.never"},
            ]},
            "viewsWelcome": [{"view": "box.things", "contents": "None.\n[Add](command:box.add)"}],
            "commands": [
                {"command": "box.add", "title": "Add", "icon": "$(add)"},
                {"command": "box.stop", "title": "Stop", "icon": "$(debug-stop)"},
                {"command": "box.remove", "title": "Remove"},
            ],
            "menus": {
                "view/title": [
                    {"command": "box.add", "when": "view == box.things", "group": "navigation"},
                ],
                "view/item/context": [
                    {"command": "box.stop", "when": "viewItem == running", "group": "inline"},
                    {"command": "box.remove", "when": "viewItem =~ /run/", "group": "9_end"},
                ],
            },
        }}),
    )
}

fn seen(cx: &mut TestAppContext, p: &Play, selector: &'static str) -> bool {
    let mut cx = gpui::VisualTestContext::from_window(p.h.any, cx);
    cx.run_until_parked();
    cx.debug_bounds(selector).is_some()
}

fn right_click(cx: &mut TestAppContext, p: &Play, selector: &'static str) {
    let mut cx = gpui::VisualTestContext::from_window(p.h.any, cx);
    let at = cx.debug_bounds(selector).unwrap().center();
    let button = gpui::MouseButton::Right;
    cx.simulate_mouse_down(at, button, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, button, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn an_extension_fills_a_view_of_the_side_bar(cx: &mut TestAppContext) {
    let p = lister(cx);
    assert_eq!(p.running(), 0);
    p.h.click(cx, "activity-box");
    assert!(seen(cx, &p, "box.things-header") && seen(cx, &p, "box.more-header"));
    assert!(
        !seen(cx, &p, "box.never-header"),
        "its clause does not hold"
    );
    until(cx, "the host", |_| {
        p.told("$activateByEvent")
            .contains(&json!(["onView:box.things", 0]))
    });
    assert!(
        !p.told("$activateByEvent")
            .contains(&json!(["onView:box.more", 0]))
    );

    let item = |handle: &str, state: i64, context: &str| {
        json!({"handle": handle, "label": {"label": handle}, "collapsibleState": state,
            "contextValue": context, "themeIcon": {"id": "vm"}})
    };
    p.answers(json!([[0]]));
    p.ask(
        "MainThreadTreeViews",
        "$registerTreeViewDataProvider",
        json!(["box.things", {}]),
    );
    assert_eq!(p.wait(cx, "$getChildren", 1), json!(["box.things"]));
    assert_eq!(p.told("$setVisible"), [json!(["box.things", true])]);
    until(cx, "the welcome", |cx| seen(cx, &p, "box.things-welcome-1"));
    p.h.click(cx, "box.things-welcome-1");
    assert_eq!(
        p.wait(cx, "$executeContributedCommand", 1),
        json!(["box.add"])
    );

    p.answers(json!([[0, item("one", 1, "running"), item("two", 0, "")]]));
    p.ask("MainThreadTreeViews", "$refresh", json!(["box.things"]));
    until(cx, "the rows", |cx| seen(cx, &p, "box.things-row-1"));
    assert!(!seen(cx, &p, "box.things-welcome"));
    p.answers(json!([[0, item("inner", 0, "")]]));
    p.h.click(cx, "box.things-row-0");
    until(cx, "what is in it", |cx| seen(cx, &p, "box.things-row-2"));
    assert_eq!(p.told("$setExpanded"), [json!(["box.things", "one", true])]);
    assert_eq!(
        p.told("$getChildren").last().unwrap(),
        &json!(["box.things", ["one"]])
    );

    // The keyboard goes on from the click.
    keys(&p.h, cx, "down");
    assert_eq!(
        p.wait(cx, "$setSelectionAndFocus", 2),
        json!(["box.things", ["inner"], "inner"])
    );
    keys(&p.h, cx, "left left");
    until(cx, "it to close", |cx| !seen(cx, &p, "box.things-row-2"));

    // The button on a row and the row's menu get the row.
    let arg = json!({"$treeViewId": "box.things", "$treeItemHandle": "one"});
    p.h.click(cx, "box.stop");
    assert_eq!(
        p.wait(cx, "$executeContributedCommand", 2),
        json!(["box.stop", arg])
    );
    right_click(cx, &p, "box.things-row-0");
    keys(&p.h, cx, "down enter");
    assert_eq!(
        p.wait(cx, "$executeContributedCommand", 3),
        json!(["box.remove", arg])
    );

    // Away and back: it is asked for anew.
    p.answers(json!([[0, item("one", 1, "running"), item("two", 0, "")]]));
    p.h.click(cx, "activity-files");
    assert_eq!(p.wait(cx, "$setVisible", 2), json!(["box.things", false]));
    p.h.click(cx, "activity-box");
    p.wait(cx, "$setVisible", 3);
    until(cx, "the rows", |cx| seen(cx, &p, "box.things-row-1"));
}

#[gpui::test]
fn an_extension_has_a_tab_in_the_panel(cx: &mut TestAppContext) {
    let manifest = json!({"activationEvents": ["*"], "contributes": {
        "viewsContainers": {"panel": [{"id": "logs", "title": "The Logs", "icon": "l.svg"}]},
        "views": {"logs": [{"id": "logs.list", "name": "List", "when": "logs.on"}]},
        "commands": [{"command": "logs.clear", "title": "Clear", "icon": "$(clear-all)"}],
        "menus": {"view/title": [
            {"command": "logs.clear", "when": "view == logs.list", "group": "navigation"}]},
    }});
    let p = Play::new(cx, manifest);
    let tabs = |cx: &mut TestAppContext| {
        let all = p.h.window.update(cx, |wb, _, _| wb.panel_tabs());
        all.unwrap().len()
    };
    let run = |cx: &mut TestAppContext, id: &'static str| {
        p.h.window
            .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
            .unwrap();
        cx.run_until_parked();
    };
    run(cx, "workbench.action.togglePanel");
    assert_eq!(tabs(cx), 5, "none of its views shows yet");
    until(cx, "the host", |_| p.running() == 1);
    p.ask(
        "MainThreadCommands",
        "$executeCommand",
        json!(["setContext", ["logs.on", true], false]),
    );
    until(cx, "the tab", |cx| tabs(cx) == 6);
    p.answers(json!([[0, {"handle": "1", "label": {"label": "first"}, "collapsibleState": 0}]]));
    let args = json!(["logs.list", {"dropMimeTypes": [], "dragMimeTypes": []}]);
    p.ask("MainThreadTreeViews", "$registerTreeViewDataProvider", args);
    assert!(p.told("$getChildren").is_empty());

    p.h.click(cx, "panel-tab-logs");
    until(cx, "its rows", |cx| {
        let rows = |wb: &mut nv_shell::Workbench| wb.extension_tree_rows("logs.list");
        p.h.window.update(cx, |wb, _, _| rows(wb)).unwrap() == ["first"]
    });
    assert!(seen(cx, &p, "logs.list-body"));
    p.h.click(cx, "logs.clear");
    p.wait(cx, "$executeContributedCommand", 1);

    // Another tab, and back by its command, which also gives it the keyboard.
    p.h.click(cx, "panel-tab-ports");
    assert!(!seen(cx, &p, "logs.list-body"));
    p.wait(cx, "$setVisible", 2);
    run(cx, "logs.list.focus");
    assert!(seen(cx, &p, "logs.list-body"));
    assert_eq!(p.wait(cx, "$setVisible", 3), json!(["logs.list", true]));

    // Its tab can be hidden and brought back.
    right_click(cx, &p, "panel-tab-logs");
    assert!(menu_labels(&p, cx).contains(&"The Logs".to_string()));
    keys(&p.h, cx, "escape");
    run(cx, "logs");
    p.h.click(cx, "panel-tab-ports");
    assert_eq!(tabs(cx), 5);
    run(cx, "logs");
    assert!(seen(cx, &p, "logs.list-body"));
    p.ask(
        "MainThreadCommands",
        "$executeCommand",
        json!(["setContext", ["logs.on", false], false]),
    );
    until(cx, "the tab to go", |cx| tabs(cx) == 5);
    assert!(!seen(cx, &p, "logs.list-body"));
}

#[gpui::test]
fn work_that_takes_a_while_shows_and_can_be_stopped(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "x\n");
    let note = |cx: &mut TestAppContext| {
        p.h.window
            .update(cx, |wb, _, _| {
                let all = wb.notifications().items().iter();
                let mut of = all.filter(|n| n.text().starts_with("Pulling"));
                of.next().map(|n| (n.id(), n.text().to_string()))
            })
            .unwrap()
    };
    let options = json!({"location": 15, "title": "Pulling", "cancellable": true});
    let n = p.ask(
        "MainThreadProgress",
        "$startProgress",
        json!([3, options, "a.tool"]),
    );
    p.reply(cx, n);
    assert!(note(cx).is_none(), "not at once");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    until(cx, "the notification", |cx| note(cx).is_some());
    p.ask(
        "MainThreadProgress",
        "$progressReport",
        json!([3, {"message": "layer 2", "increment": 40}]),
    );
    until(cx, "the message", |cx| {
        note(cx).unwrap().1 == "Pulling: layer 2"
    });
    let id = note(cx).unwrap().0;
    p.h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(id, 0, window, cx)
        })
        .unwrap();
    assert_eq!(p.wait(cx, "$acceptProgressCanceled", 1), json!([3]));
    p.ask("MainThreadProgress", "$progressEnd", json!([3]));
    until(cx, "it to go", |cx| note(cx).is_none());
}

#[gpui::test]
fn edits_apply_to_the_version_they_were_made_for(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let js = p.open(cx, "a.js", "one\n");
    let edit = |version: i32, text: &str| {
        json!([{"edits": [{"resource": {"scheme": "file", "path": js}, "versionId": version,
            "textEdit": {"range": range(1, 1, 1, 4), "text": text}}]}])
    };
    let n = p.ask(
        "MainThreadBulkEdits",
        "$tryApplyWorkspaceEdit",
        edit(1, "two"),
    );
    assert_eq!(p.reply(cx, n)["value"], true);
    assert_eq!(marked(&p.h, cx).replace('|', ""), "two\n");
    p.wait(cx, "$acceptModelChanged", 1);
    let n = p.ask(
        "MainThreadBulkEdits",
        "$tryApplyWorkspaceEdit",
        edit(1, "six"),
    );
    assert_eq!(p.reply(cx, n)["value"], false, "the text has changed since");
    assert_eq!(marked(&p.h, cx).replace('|', ""), "two\n");
}

/// The name of the active tab, if there is one.
fn front(p: &Play, cx: &mut TestAppContext) -> Option<String> {
    let name = |wb: &nv_shell::workbench::Workbench| wb.active_document().map(|d| d.short_title());
    p.h.window.update(cx, |wb, _, _| name(wb)).unwrap()
}

#[gpui::test]
fn an_extension_makes_a_document_and_shows_it(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let args = json!([{"language": "javascript", "content": "let a\nlet b\n"}]);
    let n = p.ask("MainThreadDocuments", "$tryCreateDocument", args);
    let uri = p.reply(cx, n)["value"].clone();
    assert_eq!(
        (&uri["scheme"], &uri["path"]),
        (&json!("untitled"), &json!("Untitled-1"))
    );
    assert_eq!(front(&p, cx).as_deref(), Some("a.js"), "nothing shows yet");

    let options = json!({"pinned": true, "selection": range(2, 5, 2, 6)});
    let n = p.ask(
        "MainThreadTextEditors",
        "$tryShowTextDocument",
        json!([uri, options]),
    );
    let editor = p.reply(cx, n)["value"].clone();
    assert!(editor.is_string(), "{editor}");
    let text = marked(&p.h, cx).replace('|', "");
    assert!(text.starts_with("let a\nlet"), "{text}");
    let added = p.told("$acceptDocumentsAndEditorsDelta");
    let of = |d: &&Value| d[0]["addedDocuments"][0]["uri"]["scheme"] == "untitled";
    assert_eq!(added.iter().filter(of).count(), 1, "told once");

    let edits = json!([{"range": range(1, 5, 1, 6), "text": "c"}]);
    let edit = |version: i32| json!([editor, version, edits, {}]);
    let n = p.ask("MainThreadTextEditors", "$tryApplyEdits", edit(7));
    assert_eq!(p.reply(cx, n)["value"], false, "made for another text");
    let n = p.ask("MainThreadTextEditors", "$tryApplyEdits", edit(1));
    assert_eq!(p.reply(cx, n)["value"], true);
    let text = marked(&p.h, cx).replace('|', "");
    assert!(text.starts_with("let c\n"), "{text}");
    let change = p.wait(cx, "$acceptModelChanged", 1);
    assert_eq!(change[0]["scheme"], "untitled");
    assert_eq!(change[1]["versionId"], 2);
}

#[gpui::test]
fn an_extension_opens_files_and_texts_it_makes_up(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let other = p.h.file("b.js", "two\n");
    let file = |path: &Path| json!({"scheme": "file", "path": path});
    let n = p.ask(
        "MainThreadDocuments",
        "$tryOpenDocument",
        json!([file(&other)]),
    );
    assert_eq!(p.reply(cx, n)["value"]["path"], json!(other));
    assert_eq!(front(&p, cx).as_deref(), Some("a.js"), "nothing shows");
    let missing = p.h.dir.join("none.js");
    let n = p.ask(
        "MainThreadDocuments",
        "$tryOpenDocument",
        json!([file(&missing)]),
    );
    let kind = p.reply(cx, n)["kind"].as_u64().unwrap();
    assert!(kind >= 11, "an error, not {kind}");
    // The user opens it too: it stays the same document.
    p.h.open(cx, &other);
    pause(cx, 100);
    let added = p.told("$acceptDocumentsAndEditorsDelta");
    let of = |d: &&Value| d[0]["addedDocuments"][0]["uri"]["path"] == json!(other);
    assert_eq!(added.iter().filter(of).count(), 1);

    let provider = json!([4, "made"]);
    p.ask(
        "MainThreadDocumentContentProviders",
        "$registerTextContentProvider",
        provider,
    );
    p.answers(json!("first\n"));
    let uri = json!({"scheme": "made", "authority": "", "path": "/up/list.txt"});
    let n = p.ask("MainThreadDocuments", "$tryOpenDocument", json!([uri]));
    p.reply(cx, n);
    let show = json!([uri, {"preserveFocus": false}]);
    let n = p.ask("MainThreadTextEditors", "$tryShowTextDocument", show);
    assert!(p.reply(cx, n)["value"].is_string());
    assert_eq!(front(&p, cx).as_deref(), Some("list.txt"));
    assert_eq!(marked(&p.h, cx).replace('|', ""), "first\n");
    keys(&p.h, cx, "x");
    assert_eq!(marked(&p.h, cx).replace('|', ""), "first\n", "read-only");
    let who = "MainThreadDocumentContentProviders";
    let n = p.ask(who, "$onVirtualDocumentChange", json!([uri, "second\n"]));
    p.reply(cx, n);
    assert_eq!(marked(&p.h, cx).replace('|', ""), "second\n");
}

#[gpui::test]
fn an_extension_moves_a_file_to_the_trash(cx: &mut TestAppContext) {
    assert!(
        nv_workspace::trash_fuse::trash_fuse_armed(),
        "never the real Trash"
    );
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let old = p.h.file("old.txt", "keep me");
    let gone = |path: &Path| json!([{"scheme": "file", "path": path}, {"recursive": true, "useTrash": true}]);
    let n = p.ask("MainThreadFileSystem", "$delete", gone(&old));
    p.reply(cx, n);
    assert!(!old.exists());
    let kept = nv_workspace::trash_fuse::fake_trash_location(&old).unwrap();
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "keep me");
}

#[gpui::test]
fn an_extension_uses_the_clipboard_and_writes_settings(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let settings = p.h.file("user.json", "{}\n");
    cx.update(|cx| nv_shell::load_user_settings(cx, settings.clone()));
    p.open(cx, "a.js", "one\n");
    let n = p.ask("MainThreadClipboard", "$writeText", json!(["copied"]));
    p.reply(cx, n);
    let n = p.ask("MainThreadClipboard", "$readText", json!([]));
    assert_eq!(p.reply(cx, n)["value"], "copied");

    let write = "$updateConfigurationOption";
    let args = json!([2, "tool.level", 3, {}, true]);
    let n = p.ask("MainThreadConfiguration", write, args);
    let answer = p.reply(cx, n);
    assert!(answer["kind"].as_u64().unwrap() < 11, "{answer}");
    let user = |p: &Play, cx: &mut TestAppContext| {
        let layers = |wb: &nv_shell::workbench::Workbench| wb.settings.layers_json();
        p.h.window.update(cx, |wb, _, _| layers(wb)).unwrap()[1]["tool"]["level"].clone()
    };
    assert_eq!(user(&p, cx), 3);
    let n = p.ask(
        "MainThreadConfiguration",
        "$removeConfigurationOption",
        json!([2, "tool.level", {}, true]),
    );
    p.reply(cx, n);
    let left: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(left, json!({}));
    // Without a folder there is nowhere to put a folder's setting.
    let args = json!([5, "tool.level", 3, {}, true]);
    let n = p.ask("MainThreadConfiguration", write, args);
    assert!(p.reply(cx, n)["kind"].as_u64().unwrap() >= 11);
}

/// What the terminals show, one after the other.
fn screens(p: &Play, cx: &mut TestAppContext) -> Vec<String> {
    p.h.window
        .update(cx, |wb, _, cx| {
            let text = |t: &nv_shell::terminal_panel::TerminalInstance| {
                t.view.read(cx).terminal().screen_text()
            };
            wb.terminals.all().map(text).collect()
        })
        .unwrap()
}

fn panel(p: &Play, cx: &mut TestAppContext) -> bool {
    p.h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap()
}

#[gpui::test]
fn an_extension_makes_a_terminal_and_types_into_it(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    cx.update(|cx| cx.set_global(nv_shell::terminal_panel::TerminalBackend::Pty));
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadTerminalService";
    let config = json!({"name": "web logs", "shellPath": "/bin/cat", "initialText": "logs of web",
        "cwd": p.h.dir, "env": {"A": "b"}});
    let n = p.ask(who, "$createTerminal", json!(["t-1", config]));
    p.reply(cx, n);
    assert!(!panel(&p, cx), "nothing asked to see it");
    let opened = p.wait(cx, "$acceptTerminalOpened", 1);
    assert_eq!(
        (&opened[1], &opened[2]),
        (&json!("t-1"), &json!("web logs"))
    );
    let pid = p.wait(cx, "$acceptTerminalProcessId", 1);
    assert_eq!(pid[0], opened[0]);
    assert!(pid[1].as_u64().unwrap() > 1);

    p.ask(who, "$sendText", json!(["t-1", "typed", true]));
    until(cx, "the text", |cx| {
        let all = screens(&p, cx);
        all[0].starts_with("logs of web") && all[0].matches("typed").count() == 2
    });
    p.ask(who, "$show", json!(["t-1", true]));
    until(cx, "the panel", |cx| panel(&p, cx));
    p.ask(who, "$dispose", json!(["t-1"]));
    let closed = p.wait(cx, "$acceptTerminalClosed", 1);
    assert_eq!(closed, json!([opened[0], null, 4]));
    assert!(screens(&p, cx).is_empty());
}

#[gpui::test]
fn an_extension_plays_a_terminal_itself(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadTerminalService";
    let config = json!({"name": "played", "isExtensionCustomPtyTerminal": true});
    let n = p.ask(who, "$createTerminal", json!(["t-1", config]));
    p.reply(cx, n);
    let id = p.wait(cx, "$startExtensionTerminal", 1)[0].clone();
    assert_eq!(
        p.told("$acceptTerminalOpened").len(),
        1,
        "known before it starts"
    );
    p.ask(who, "$sendProcessData", json!([id, "say: "]));
    p.ask(who, "$show", json!(["t-1", false]));
    until(cx, "the output", |cx| screens(&p, cx)[0].contains("say:"));
    keys(&p.h, cx, "h");
    assert_eq!(p.wait(cx, "$acceptProcessInput", 1), json!([id, "h"]));
    p.ask(who, "$sendProcessExit", json!([id, 0]));
    p.wait(cx, "$acceptProcessShutdown", 1);
    assert_eq!(p.wait(cx, "$acceptTerminalClosed", 1), json!([id, 0, 2]));
}

#[gpui::test]
fn a_task_runs_in_a_terminal_that_stays(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    cx.update(|cx| cx.set_global(nv_shell::terminal_panel::TerminalBackend::Pty));
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadTask";
    let shell = json!({"executable": "/bin/sh", "shellArgs": ["-c"], "cwd": p.h.dir});
    let task = |name: &str, line: &str| {
        json!([{"name": name, "definition": {"type": "build"}, "source": {"extensionId": "a.tool",
            "label": "tool", "scope": 2}, "execution": {"commandLine": line, "options": shell}}])
    };
    let n = p.ask(
        who,
        "$getTaskExecution",
        task("image", "echo built; exit 3"),
    );
    let run = p.reply(cx, n)["value"].clone();
    let n = p.ask(who, "$executeTask", task("image", "echo built; exit 3"));
    assert_eq!(p.reply(cx, n)["value"]["id"], run["id"]);
    assert!(panel(&p, cx), "a task shows what it does");
    let end = p.wait(cx, "$onDidEndTaskProcess", 1);
    assert_eq!(end, json!([{"id": run["id"], "exitCode": 3}]));
    assert_eq!(p.wait(cx, "$OnDidEndTask", 1)[0]["id"], run["id"]);
    let order: Vec<Value> = p.log().into_iter().map(|l| l["method"].clone()).collect();
    let at = |m: &str| order.iter().position(|o| *o == m).unwrap();
    assert!(at("$acceptTerminalOpened") < at("$onDidStartTask"));
    assert!(at("$onDidStartTask") < at("$onDidStartTaskProcess"));
    let all = screens(&p, cx);
    let says = |text: &str| all[0].replace('\n', "").contains(text);
    assert!(says("Executing task: echo built; exit 3"), "{}", all[0]);
    assert!(says("exit code: 3.") && says("press any key to close it."));

    // The next task takes its place; a key closes it when it is over.
    let n = p.ask(who, "$executeTask", task("other", "echo second"));
    p.reply(cx, n);
    p.wait(cx, "$OnDidEndTask", 2);
    let all = screens(&p, cx);
    assert_eq!(all.len(), 1);
    assert!(all[0].contains("second"));
    p.h.window
        .update(cx, |wb, window, cx| wb.focus_active_terminal(window, cx))
        .unwrap();
    keys(&p.h, cx, "x");
    until(cx, "it to close", |cx| screens(&p, cx).is_empty());
}

#[gpui::test]
fn a_task_can_be_stopped(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    cx.update(|cx| cx.set_global(nv_shell::terminal_panel::TerminalBackend::Pty));
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadTask";
    let task = json!([{"name": "wait", "definition": {"type": "build"},
        "source": {"extensionId": "a.tool", "label": "tool", "scope": 2},
        "execution": {"process": "/bin/sleep", "args": ["60"]},
        "presentationOptions": {"reveal": 3}}]);
    let n = p.ask(who, "$executeTask", task.clone());
    let id = p.reply(cx, n)["value"]["id"].clone();
    assert!(!panel(&p, cx), "it was to stay out of sight");
    let n = p.ask(who, "$executeTask", task);
    assert!(
        p.reply(cx, n)["kind"].as_u64().unwrap() >= 11,
        "it runs already"
    );
    let n = p.ask(who, "$terminateTask", json!([id]));
    p.reply(cx, n);
    assert_eq!(p.wait(cx, "$OnDidEndTask", 1)[0]["id"], id);
    assert!(screens(&p, cx).is_empty());
}

fn set_cursor(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    let at = nv_text::Selections::single(nv_text::SelRange::cursor(offset));
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| v.update_editor(cx, |e| e.set_selections(at)));
        })
        .unwrap();
}

#[gpui::test]
fn an_extension_draws_on_the_text(cx: &mut TestAppContext) {
    use nv_display::InjectStyle;
    use nv_shell::Workbench;
    let colors =
        json!([{"id": "tool.mark", "defaults": {"dark": "#ff000080", "light": "#00ff00"}}]);
    let manifest = json!({"activationEvents": ["onLanguage:javascript"],
        "contributes": {"colors": colors}});
    let p = Play::new(cx, manifest);
    let js = p.open(cx, "a.js", "one two\nthree\n");
    let mut editor = None;
    until(cx, "the editor", |_| {
        let all = p.told("$acceptDocumentsAndEditorsDelta");
        let mut all = all.iter().map(|d| d[0]["addedEditors"][0].clone());
        let mine = all.find(|e| e["documentUri"]["path"].as_str() == js.to_str());
        editor = mine.map(|e| e["id"].clone());
        editor.is_some()
    });
    let editor = editor.unwrap();
    const EDITORS: &str = "MainThreadTextEditors";
    let kind = |key: &str, options: Value| {
        let args = json!([{"value": "a.tool"}, key, options]);
        p.ask(EDITORS, "$registerTextEditorDecorationType", args);
    };
    kind(
        "k1",
        json!({"backgroundColor": {"id": "tool.mark"}, "border": "2px solid rgba(0, 0, 255, 1)",
        "light": {"fontWeight": "bold"}}),
    );
    kind(
        "k2",
        json!({"after": {"margin": "0 0 0 1em", "color": "red"}}),
    );
    let set = |cx: &mut TestAppContext, method: &str, key: &str, all: Value| {
        let n = p.ask(EDITORS, method, json!([editor, key, all]));
        p.reply(cx, n);
    };
    let marked = json!([{"range": range(1, 1, 1, 4), "hoverMessage": [{"value": "The *first*"}]}]);
    set(cx, "$trySetDecorations", "k1", marked);
    let label = |text: &str| {
        json!({"range": range(1, 8, 1, 8),
        "renderOptions": {"after": {"contentText": text}}})
    };
    set(cx, "$trySetDecorations", "k2", json!([label("of two")]));

    type Drawn = (
        Vec<(std::ops::Range<usize>, nv_editor_view::Paint)>,
        Vec<(usize, String)>,
    );
    let drawn = |cx: &mut TestAppContext| -> Drawn {
        let of = |wb: &mut Workbench, cx: &mut gpui::Context<Workbench>| {
            let view = wb.active_view().unwrap().read(cx);
            let (ed, paints) = (view.editor(), view.paints());
            let ranges = ed
                .painted()
                .iter()
                .map(|r| (r.range.clone(), paints[r.paint as usize]))
                .collect();
            let texts = ed
                .injections()
                .filter(|(_, i)| matches!(i.style, InjectStyle::Painted(_)));
            (
                ranges,
                texts.map(|(_, i)| (i.offset, i.text.to_string())).collect(),
            )
        };
        p.h.window.update(cx, |wb, _, cx| of(wb, cx)).unwrap()
    };
    let (ranges, texts) = drawn(cx);
    assert_eq!(ranges[0].0, 0..3);
    let look = ranges[0].1;
    assert_eq!(look.background.map(|c| (c.a * 255.0).round()), Some(128.0));
    assert_eq!(look.border, Some((gpui::blue(), [2.0; 4])));
    assert_eq!(look.text.bold, None, "only in a light theme");
    assert_eq!(texts, [(7, "  of two".to_string())]);

    // Edits move both; another type's ranges leave these alone.
    set_cursor(&p.h, cx, 0);
    cx.simulate_input(p.h.any, "ab");
    assert_eq!(drawn(cx).1[0].0, 9);
    set(cx, "$trySetDecorationsFast", "k2", json!([2, 1, 2, 6]));
    let (ranges, texts) = drawn(cx);
    let at: Vec<_> = ranges.iter().map(|r| r.0.clone()).collect();
    assert_eq!((at, texts.len()), (vec![0..5, 10..15], 0));

    // What it says of the range is in the hover, though nobody offers hovers.
    p.h.window
        .update(cx, |wb, window, cx| wb.show_hover(window, cx))
        .unwrap();
    until(cx, "the hover", |cx| {
        let text = |wb: &mut Workbench, cx: &mut gpui::Context<Workbench>| {
            wb.hover_widget().map(|w| w.read(cx).text().join("|"))
        };
        p.h.window
            .update(cx, |wb, _, cx| text(wb, cx))
            .unwrap()
            .as_deref()
            == Some("The first")
    });

    // The colours follow the theme.
    let light = std::sync::Arc::new(nv_theme::Theme::light_modern());
    cx.update(|cx| cx.set_global(nv_shell::globals::ThemeGlobal(light)));
    p.h.window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    let look = drawn(cx).0[0].1;
    assert_eq!(look.background, Some(gpui::rgb(0x00ff00).into()));
    assert_eq!(look.text.bold, Some(true));

    p.ask(EDITORS, "$removeTextEditorDecorationType", json!(["k1"]));
    until(cx, "its ranges to go", |cx| drawn(cx).0.len() == 1);
    p.h.window
        .update(cx, |wb, window, cx| {
            wb.enable_extension(
                nv_extensions::ExtensionId::parse("a.tool").unwrap(),
                false,
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "all to go", |cx| drawn(cx).0.is_empty());
}

fn menu_labels(p: &Play, cx: &mut TestAppContext) -> Vec<String> {
    let all =
        p.h.window
            .update(cx, |wb, _, cx| wb.context_menu_entries(cx));
    let name = |e: &nv_widgets::context_menu::Entry| match e {
        nv_widgets::context_menu::Entry::Item(i) => i.label.to_string(),
        nv_widgets::context_menu::Entry::Submenu(s) => format!("{} >", s.label),
        nv_widgets::context_menu::Entry::Separator => "-".to_string(),
    };
    all.unwrap().unwrap_or_default().iter().map(name).collect()
}

#[gpui::test]
fn an_extension_adds_keys_and_menu_items(cx: &mut TestAppContext) {
    let command = |id: &str, title: &str| json!({"command": id, "title": title});
    let js = "editorLangId == javascript";
    let manifest = json!({"activationEvents": ["onLanguage:javascript"], "contributes": {
        "commands": [command("tool.build", "Build It"), command("tool.more", "More of It"),
            command("tool.top", "Top")],
        "submenus": [{"id": "tool.sub", "label": "Tool"}],
        "menus": {
            "editor/context": [{"command": "tool.build", "group": "navigation", "when": js},
                {"submenu": "tool.sub", "group": "z"},
                {"command": "tool.more", "when": "editorLangId == css"}],
            "tool.sub": [{"command": "tool.more"}],
            "explorer/context": [{"command": "tool.build", "when": "resourceExtname == .js"}],
            "editor/title": [{"command": "tool.top", "group": "navigation", "when": js},
                {"command": "tool.more"}],
        },
        "keybindings": [
            {"command": "tool.build", "key": "ctrl+f12", "mac": "cmd+f12", "when": js},
            {"command": "tool.hidden", "key": "ctrl+f11", "args": {"n": 1}},
            {"command": "workbench.action.quickOpen", "key": "ctrl+f10"}],
    }});
    let p = Play::new(cx, manifest);
    let js = p.open(cx, "a.js", "one\n");
    for id in ["tool.build", "tool.more", "tool.hidden", "tool.top"] {
        let n = p.ask("MainThreadCommands", "$registerCommand", json!([id]));
        p.reply(cx, n);
    }
    let ran =
        |cx: &mut TestAppContext, times: usize| p.wait(cx, "$executeContributedCommand", times);
    let build = if cfg!(target_os = "macos") {
        "cmd-f12"
    } else {
        "ctrl-f12"
    };
    keys(&p.h, cx, build);
    assert_eq!(ran(cx, 1)[0], "tool.build");
    keys(&p.h, cx, "ctrl-f11");
    assert_eq!(ran(cx, 2), json!(["tool.hidden", {"n": 1}]));
    assert!(!listed(&p, cx, "tool.hidden"), "it has no title");
    keys(&p.h, cx, "escape ctrl-f10");
    until(cx, "the app's own command", |cx| {
        p.h.window
            .update(cx, |wb, _, _| wb.quick.is_some())
            .unwrap()
    });
    keys(&p.h, cx, "escape");

    // In the editor's menu, for this language, with a menu of its own.
    right_click(cx, &p, "editor-text");
    let labels = menu_labels(&p, cx);
    assert!(labels.contains(&"Build It".to_string()), "{labels:?}");
    assert!(labels.contains(&"Tool >".to_string()), "{labels:?}");
    assert!(!labels.contains(&"More of It".to_string()), "{labels:?}");
    keys(&p.h, cx, "escape");
    p.h.click(cx, "tool.top");
    let top = ran(cx, 3);
    assert_eq!((&top[0], &top[1]["path"]), (&json!("tool.top"), &json!(js)));
    p.h.click(cx, "editor-more");
    let labels = menu_labels(&p, cx);
    assert!(labels.contains(&"More of It".to_string()), "{labels:?}");
    assert!(!labels.contains(&"Top".to_string()), "a button: {labels:?}");
    keys(&p.h, cx, "escape");

    // Switched off, its keys and items are gone.
    let id = nv_extensions::ExtensionId::parse("a.tool").unwrap();
    p.h.window
        .update(cx, |wb, window, cx| {
            wb.enable_extension(id, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    right_click(cx, &p, "editor-text");
    let labels = menu_labels(&p, cx);
    assert!(!labels.contains(&"Build It".to_string()), "{labels:?}");
    keys(&p.h, cx, "escape");
    keys(&p.h, cx, build);
    pause(cx, 50);
    assert_eq!(p.told("$executeContributedCommand").len(), 3);
}

const LANGUAGES: &str = "MainThreadLanguageFeatures";

fn javascript_only() -> Value {
    json!([{"language": "javascript"}])
}

#[gpui::test]
fn an_extension_suggests_explains_and_inserts(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "im\n");
    let args = json!([5, javascript_only(), ["."], true, {"value": "a.tool"}]);
    let n = p.ask(LANGUAGES, "$registerCompletionsProvider", args);
    p.reply(cx, n);
    let n = p.ask(
        "MainThreadCommands",
        "$registerCommand",
        json!(["tool.used"]),
    );
    p.reply(cx, n);
    // One answer for both questions: the list, and what the chosen one left out.
    let all = range(1, 1, 1, 3);
    p.answers(json!({
        "a": {"insert": all, "replace": all}, "x": 7,
        "b": [{"a": "image", "b": 17, "h": "image: ${1:name}", "i": 4, "x": [7, 0],
            "o": "tool.used", "p": [1]}, {"a": "other", "x": [7, 1]}],
        "d": {"value": "The *image* to use"},
    }));
    set_cursor(&p.h, cx, 2);
    p.h.window
        .update(cx, |wb, window, cx| wb.trigger_suggest(window, cx))
        .unwrap();
    let list = |cx: &mut TestAppContext| {
        let list = p.h.window.update(cx, |wb, _, cx| {
            wb.suggest_widget().map(|w| w.read(cx).labels())
        });
        list.unwrap().unwrap_or_default()
    };
    until(cx, "the list", |cx| list(cx).contains(&"image".to_string()));
    let asked = p.wait(cx, "$provideCompletionItems", 1);
    assert_eq!(asked[2], json!({"lineNumber": 1, "column": 3}));
    assert_eq!(asked[3]["triggerKind"], 0);
    assert!(!list(cx).contains(&"other".to_string()), "it does not fit");
    let asked = p.wait(cx, "$resolveCompletionItem", 1);
    assert_eq!((&asked[0], &asked[1]), (&json!(5), &json!([7, 0])));
    keys(&p.h, cx, "enter");
    until(cx, "the text", |cx| {
        marked(&p.h, cx).contains("image: ") && marked(&p.h, cx).contains("name")
    });
    let ran = p.wait(cx, "$executeContributedCommand", 1);
    assert_eq!(ran, json!(["tool.used", 1]));

    // Typing what it waits for asks again, with the text as it is by then.
    keys(&p.h, cx, "escape escape");
    let before = p.told("$provideCompletionItems").len();
    cx.simulate_input(p.h.any, ".");
    let asked = p.wait(cx, "$provideCompletionItems", before + 1);
    assert_eq!(asked[3], json!({"triggerKind": 1, "triggerCharacter": "."}));
}

#[gpui::test]
fn an_extension_explains_what_is_pointed_at(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one two\n");
    let args = json!([6, javascript_only()]);
    let n = p.ask(LANGUAGES, "$registerHoverProvider", args);
    p.reply(cx, n);
    p.answers(json!({"id": 1, "range": range(1, 1, 1, 4), "contents": [
        {"value": "The first"}, {"value": "[Go](command:tool.go)", "isTrusted": true}]}));
    set_cursor(&p.h, cx, 1);
    p.h.window
        .update(cx, |wb, window, cx| wb.show_hover(window, cx))
        .unwrap();
    let said = |cx: &mut TestAppContext| {
        let text = p.h.window.update(cx, |wb, _, cx| {
            let widget = wb.hover_widget()?;
            let w = widget.read(cx);
            Some((w.text().join("|"), w.links()))
        });
        text.unwrap()
    };
    until(cx, "the hover", |cx| said(cx).is_some());
    let (text, links) = said(cx).unwrap();
    assert_eq!(text, "The first|Go");
    assert_eq!(links[0].1, nv_shell::markdown_view::LinkTrust::All);
}

#[gpui::test]
fn an_extension_puts_commands_above_lines(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\ntwo\n");
    let lens = |line: u32, n: u32| json!({"cacheId": [3, n], "range": range(line, 1, line, 2)});
    let mut first = lens(1, 0);
    first["command"] = json!({"id": "tool.run", "title": "Run", "arguments": [1]});
    p.answers(json!({
        "cacheId": 3, "lenses": [first, lens(2, 1)],
        "command": {"id": "tool.run", "title": "Run it too", "arguments": [2]},
    }));
    let command = json!(["tool.run"]);
    let n = p.ask("MainThreadCommands", "$registerCommand", command);
    p.reply(cx, n);
    p.ask(
        LANGUAGES,
        "$registerCodeLensSupport",
        json!([8, javascript_only(), 9]),
    );
    let titles = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        let all = p.h.window.update(cx, |wb, _, cx| {
            cx.notify();
            let view = wb.active_view().unwrap().read(cx);
            view.lens_texts().into_iter().map(|(_, t)| t).collect()
        });
        all.unwrap()
    };
    until(cx, "the lines", |cx| {
        let all: Vec<String> = titles(cx);
        all == ["Run", "Run it too"]
    });
    let asked = p.wait(cx, "$resolveCodeLens", 1);
    assert_eq!((&asked[0], &asked[1]), (&json!(8), &lens(2, 1)));
    p.h.click(cx, "lens-cell-1-0");
    let ran = p.wait(cx, "$executeContributedCommand", 1);
    assert_eq!(ran, json!(["tool.run", 2]));

    // It says there are others, and the ones before are given back.
    let n = p.ask(LANGUAGES, "$emitCodeLensEvent", json!([9]));
    p.reply(cx, n);
    until(cx, "another question", |cx| {
        titles(cx);
        p.told("$releaseCodeLenses").contains(&json!([8, 3]))
    });
    let n = p.ask(LANGUAGES, "$unregister", json!([8]));
    p.reply(cx, n);
    until(cx, "no lines", |cx| titles(cx).is_empty());
}

#[gpui::test]
fn an_extension_keeps_secrets(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadSecretState";
    let ask = |cx: &mut TestAppContext, method: &str, args: Value| {
        let n = p.ask(who, method, args);
        p.reply(cx, n)["value"].clone()
    };
    assert_eq!(ask(cx, "$getPassword", json!(["a.tool", "k"])), Value::Null);
    ask(cx, "$setPassword", json!(["a.tool", "k", "s3cret"]));
    let told = p.wait(cx, "$onDidChangePassword", 1);
    assert_eq!(told, json!([{"extensionId": "a.tool", "key": "k"}]));
    assert_eq!(ask(cx, "$getPassword", json!(["a.tool", "k"])), "s3cret");
    assert_eq!(ask(cx, "$getPassword", json!(["b.tool", "k"])), Value::Null);
    assert_eq!(ask(cx, "$getKeys", json!(["a.tool"])), json!(["k"]));
    ask(cx, "$deletePassword", json!(["a.tool", "k"]));
    assert_eq!(ask(cx, "$getPassword", json!(["a.tool", "k"])), Value::Null);
    assert_eq!(ask(cx, "$getKeys", json!(["a.tool"])), json!([]));
}

#[gpui::test]
fn an_extension_signs_in_and_another_has_to_ask(cx: &mut TestAppContext) {
    let p = Play::new(
        cx,
        json!({"activationEvents": ["onLanguage:javascript"],
            "contributes": {"authentication": [{"id": "db", "label": "Database"}]}}),
    );
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadAuthentication";
    let get = |provider: &str, extension: &str, create: bool| {
        let options = json!({"createIfNone": create});
        let args = json!([provider, ["server", "me"], extension, "Tool", options]);
        p.ask(who, "$getSession", args)
    };
    let n = get("none", "a.tool", true);
    assert_eq!(p.reply(cx, n)["kind"], 11, "nobody offers it");
    let details = json!({"id": "db", "label": "Database", "supportsMultipleAccounts": true});
    let n = p.ask(who, "$registerAuthenticationProvider", json!([details]));
    p.reply(cx, n);

    // None yet: only who wants a new one gets it, and the one who brought it is not asked.
    p.answers(Value::Null);
    let n = get("db", "a.tool", false);
    assert_eq!(p.reply(cx, n)["value"], Value::Null);
    assert!(p.told("$createSession").is_empty());
    let n = get("db", "a.tool", true);
    p.reply(cx, n);
    let made = p.wait(cx, "$createSession", 1);
    assert_eq!(
        (&made[0], &made[1]),
        (&json!("db"), &json!(["server", "me"]))
    );

    // Another extension waits for the user.
    let session = json!({"id": "1", "account": {"id": "me", "label": "me"}, "accessToken": "t"});
    p.answers(json!([session]));
    let n = get("db", "b.other", false);
    assert_eq!(p.reply(cx, n)["value"], Value::Null, "not even a hint");
    let n = get("db", "b.other", true);
    until(cx, "the question", |cx| {
        p.h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap()
    });
    keys(&p.h, cx, "escape");
    assert_eq!(p.reply(cx, n)["kind"], 11);
    let n = get("db", "b.other", true);
    until(cx, "the question", |cx| {
        p.h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap()
    });
    keys(&p.h, cx, "enter");
    assert_eq!(p.reply(cx, n)["value"]["accessToken"], "t");
    let n = get("db", "b.other", false);
    assert_eq!(p.reply(cx, n)["value"]["accessToken"], "t", "asked once");
}

type Seen = std::rc::Rc<std::cell::RefCell<nv_webview::Record>>;

/// The records of the window's pages.
fn pages(p: &Play, cx: &mut TestAppContext) -> Vec<Seen> {
    p.h.window.update(cx, |wb, _, _| wb.page_records()).unwrap()
}

fn page_tells(p: &Play, cx: &mut TestAppContext, event: impl Fn() -> nv_webview::PageEvent) {
    p.h.window
        .update(cx, |wb, _, _| wb.simulate_page(event))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn an_extension_shows_a_page_in_a_tab(cx: &mut TestAppContext) {
    use nv_webview::PageEvent;
    let p = Play::javascript(cx);
    p.open(cx, "a.js", "one\n");
    let who = "MainThreadWebviewPanels";
    let ui = p.h.dir.join("ui");
    std::fs::create_dir(&ui).unwrap();
    std::fs::write(ui.join("main.js"), "run()").unwrap();
    let init = json!({"title": "Settings", "panelOptions": {}, "webviewOptions": {
        "enableScripts": true, "localResourceRoots": [{"scheme": "file", "path": ui}]}});
    let extension = json!({"id": "a.tool", "location": {}});
    let args = json!([extension, "h-1", "settings", init, {"viewColumn": -1}]);
    let n = p.ask(who, "$createWebviewPanel", args);
    p.reply(cx, n);
    assert_eq!(front(&p, cx).as_deref(), Some("Settings"));
    assert!(pages(&p, cx).is_empty(), "nothing to show yet");
    let file = json!({"scheme": "file", "path": ui.join("icon.svg")});
    let n = p.ask(
        who,
        "$setIconPath",
        json!(["h-1", {"light": file, "dark": file}]),
    );
    p.reply(cx, n);
    assert!(p.h.bounds(cx, "tab-picture").is_some());
    let n = p.ask(
        "MainThreadWebviews",
        "$postMessage",
        json!(["h-1", "{\"early\":1}"]),
    );
    assert_eq!(p.reply(cx, n)["value"], true);
    let at = format!(
        "https://file%2B.vscode-resource.vscode-cdn.net{}/main.js",
        ui.display()
    );
    let html = format!("<script src=\"{at}\"></script>");
    let n = p.ask("MainThreadWebviews", "$setHtml", json!(["h-1", html]));
    p.reply(cx, n);
    let seen = pages(&p, cx).remove(0);
    assert_eq!(seen.borrow().loads, 1);
    until(cx, "the place", |cx| {
        p.h.window.update(cx, |_, _, cx| cx.notify()).unwrap();
        seen.borrow().shown
    });
    assert!(f32::from(seen.borrow().bounds.unwrap().size.width) > 100.);
    let state = p.wait(cx, "$onDidChangeWebviewPanelViewStates", 1);
    assert_eq!(state[0]["h-1"]["active"], true);

    // What the page loads comes from the extension and its folders only.
    page_tells(&p, cx, || PageEvent::Asked(1, "/".into()));
    let (_, file) = seen.borrow_mut().answers.remove(0);
    let text = String::from_utf8(file.unwrap().0).unwrap();
    assert!(
        text.contains("nv-page://") && !text.contains("vscode-cdn"),
        "{text}"
    );
    for (path, there) in [(ui.join("main.js"), true), (p.h.dir.join("a.js"), false)] {
        page_tells(&p, cx, || {
            PageEvent::Asked(2, format!("/@file{}", path.display()))
        });
        until(cx, "the file", |_| !seen.borrow().answers.is_empty());
        let (_, file) = seen.borrow_mut().answers.remove(0);
        assert_eq!(file.is_some(), there, "{}", path.display());
    }

    // Messages wait until the page is there.
    assert!(seen.borrow().scripts.is_empty());
    page_tells(&p, cx, || PageEvent::Loaded);
    assert!(seen.borrow().scripts[0].contains("{\"early\":1}"));
    page_tells(&p, cx, || PageEvent::Message("{\"save\":true}".into()));
    let told = p.wait(cx, "$onMessage", 1);
    assert_eq!(
        (&told[0], &told[1]),
        (&json!("h-1"), &json!("{\"save\":true}"))
    );

    // A picker is drawn over the page, a dialog hides it, and another tab takes its place.
    keys(&p.h, cx, "cmd-p");
    until(cx, "the hole", |_| !seen.borrow().covers.is_empty());
    keys(&p.h, cx, "escape");
    until(cx, "no hole", |_| seen.borrow().covers.is_empty());
    let js = p.h.dir.join("a.js");
    p.h.open(cx, &js);
    until(cx, "the page to go", |_| !seen.borrow().shown);
    let n = p.ask(who, "$reveal", json!(["h-1", {"preserveFocus": false}]));
    p.reply(cx, n);
    until(cx, "the page again", |_| seen.borrow().shown);
    keys(&p.h, cx, "cmd-w");
    let gone = p.wait(cx, "$onDidDisposeWebviewPanel", 1);
    assert_eq!(gone, json!(["h-1"]));
    assert!(pages(&p, cx).is_empty());
}

#[gpui::test]
fn an_extension_draws_a_view_of_the_side_bar(cx: &mut TestAppContext) {
    let contributes = json!({
        "viewsContainers": {"activitybar": [{"id": "box", "title": "Box", "icon": "$(beaker)"}]},
        "views": {"box": [{"id": "boxPage", "name": "Page", "type": "webview"}]},
    });
    let manifest = json!({"activationEvents": [], "contributes": contributes});
    let p = Play::new(cx, manifest);
    p.h.click(cx, "activity-box");
    until(cx, "the event", |_| {
        let all = p.told("$activateByEvent");
        all.iter().any(|a| a[0] == "onView:boxPage")
    });
    let who = "MainThreadWebviewViews";
    let extension = json!({"id": "a.tool", "location": {}});
    let args = json!([extension, "boxPage", {"serializeBuffersForPostMessage": true}]);
    p.ask(who, "$registerWebviewViewProvider", args);
    let asked = p.wait(cx, "$resolveWebviewView", 1);
    assert_eq!((&asked[1], &asked[2]), (&json!("boxPage"), &json!("Page")));
    let handle = asked[0].clone();
    p.ask(
        "MainThreadWebviews",
        "$setOptions",
        json!([handle, {"enableScripts": true}]),
    );
    p.ask(
        "MainThreadWebviews",
        "$setHtml",
        json!([handle, "<p>hi</p>"]),
    );
    until(cx, "the page", |cx| {
        pages(&p, cx).first().is_some_and(|s| s.borrow().shown)
    });
    page_tells(&p, cx, || nv_webview::PageEvent::State("{\"n\":1}".into()));
    let badge = |value: u32| json!([handle, {"value": value, "tooltip": "waiting"}]);
    assert!(p.h.bounds(cx, "activity-badge").is_none());
    p.ask(who, "$setWebviewViewTitle", json!([handle, "Better"]));
    let n = p.ask(who, "$setWebviewViewBadge", badge(3));
    p.reply(cx, n);
    assert!(p.h.bounds(cx, "activity-badge").is_some());
    let n = p.ask(who, "$setWebviewViewBadge", badge(0));
    p.reply(cx, n);
    assert!(p.h.bounds(cx, "activity-badge").is_none());
    p.h.click(cx, "activity-files");
    let told = p.wait(cx, "$onDidChangeWebviewViewVisibility", 1);
    assert_eq!(told, json!([handle, false]));
    let n = p.ask(who, "$unregisterWebviewViewProvider", json!(["boxPage"]));
    p.reply(cx, n);
    assert_eq!(p.wait(cx, "$disposeWebviewView", 1), json!([handle]));
    assert!(pages(&p, cx).is_empty());
}

/// Themes, snippets, kinds of files and defaults of settings: no program runs for these.
#[gpui::test]
fn an_extension_without_code_takes_effect(cx: &mut TestAppContext) {
    use nv_shell::snippets::snippets_for_language;
    let h = setup(cx, &[]);
    let app = h.dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    let settings = app.join("user/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, r#"{"workbench.colorTheme": "Plum Night"}"#).unwrap();
    add(
        &app,
        "looks",
        json!({"contributes": {
            "themes": [
                {"label": "Plum Night", "uiTheme": "vs-dark", "path": "./plum.json"},
                {"id": "plum-day", "label": "Plum Day", "uiTheme": "vs", "path": "./plum.json"},
                {"label": "Outside", "uiTheme": "vs", "path": "../../outside.json"}
            ],
            "languages": [{"id": "plum", "extensions": [".plum"]}],
            "snippets": [
                {"language": "plum", "path": "./plum.code-snippets"},
                {"path": "./any.code-snippets"}
            ],
            "configurationDefaults": {"editor.tabSize": 7, "[plum]": {"editor.tabSize": 3}}
        }}),
    );
    let folder = app.join("extensions/a.looks-1.0.0");
    for (name, text) in [
        (
            "plum.json",
            r##"{"name": "x", "colors": {"editor.background": "#301030"}}"##,
        ),
        (
            "plum.code-snippets",
            r#"{"Pit": {"prefix": "pit", "body": "stone"}}"#,
        ),
        (
            "any.code-snippets",
            r#"{"Two": {"prefix": "two", "body": "2", "scope": "rust,plum"}}"#,
        ),
    ] {
        std::fs::write(folder.join(name), text).unwrap();
    }
    let theme = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let t = cx.global::<nv_shell::ThemeGlobal>().0.clone();
            (t.name.clone(), t.kind, t.color("editor.background"))
        })
    };
    load(&h, cx, BUILD);
    cx.update(|cx| nv_shell::load_user_settings(cx, settings.clone()));
    cx.run_until_parked();
    let plum = Some(nv_theme::Rgba::rgb(0x30, 0x10, 0x30));
    let night = nv_theme::ThemeKind::Dark;
    assert_eq!(theme(cx), ("Plum Night".to_string(), night, plum));
    // Chosen in the list, by what it is called; the setting has its id.
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_input(h.any, "plum");
    let rows = h.window.update(cx, |wb, _, cx| {
        let p = wb.quick.as_ref().unwrap().picker.read(cx);
        p.items()
            .iter()
            .map(|i| i.label.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(rows.unwrap(), ["Plum Day", "Plum Night"]);
    cx.simulate_keystrokes(h.any, "up enter");
    cx.run_until_parked();
    let day = nv_theme::ThemeKind::Light;
    assert_eq!(theme(cx), ("plum-day".to_string(), day, plum));
    let saved = std::fs::read_to_string(&settings).unwrap();
    assert!(saved.contains("plum-day"), "{saved}");

    let names = |language: &str, cx: &mut TestAppContext| -> Vec<String> {
        let all = cx.read(|cx| snippets_for_language(cx, language, None, false));
        let ours = all.iter().filter(|s| s.source_label == "looks");
        ours.map(|s| s.name.clone()).collect()
    };
    assert_eq!(names("plum", cx), ["Pit", "Two"]);
    assert_eq!(names("rust", cx), ["Two"]);
    assert_eq!(names("python", cx), [""; 0]);

    let tabs = |h: &Harness, cx: &mut TestAppContext| {
        let all = h.window.update(cx, |wb, _, _| {
            let of = |language: &str| wb.settings.for_language(language).editor.tab_size;
            (of("rust"), of("plum"))
        });
        all.unwrap()
    };
    assert_eq!(tabs(&h, cx), (7, 3));
    let text = h.file("b.plum", "x");
    h.open(cx, &text);
    let known = h.context(cx);
    let plum = nv_keymap::WhenExpr::parse("resourceLangId == plum").unwrap();
    assert!(plum.eval(&known), "{known:?}");

    // Switched off, it is all gone.
    let store = Store::new(app.join("extensions"));
    let id = store.installed()[0].manifest.id.clone();
    store.set_enabled(&id, false).unwrap();
    cx.update(reload_extensions);
    cx.run_until_parked();
    assert_eq!(theme(cx).0, nv_theme::DEFAULT_THEME_ID);
    assert_eq!(names("plum", cx), [""; 0]);
    assert_eq!(tabs(&h, cx), (4, 4));
}

#[gpui::test]
fn a_host_that_dies_starts_again_but_not_forever(cx: &mut TestAppContext) {
    let p = Play::javascript(cx);
    let die = "die 'broken';";
    let main = p.root.join("out/bootstrap-fork.js");
    let text = std::fs::read_to_string(&main).unwrap();
    // It speaks, and ends with the first document it gets.
    let text = text.replace(
        "note({method => $method",
        &format!("{die} note({{method => $method"),
    );
    std::fs::write(&main, text).unwrap();
    let js = p.h.file("a.js", "x\n");
    p.h.open(cx, &js);
    until(cx, "the third start", |_| p.running() == 3);
    until(cx, "the error", |cx| {
        let text = p.h.status_message(cx);
        text.is_some_and(|t| t.contains("terminated unexpectedly 3 times"))
    });
    pause(cx, 200);
    assert_eq!(p.running(), 3);
}

/// A window on `$NV_EXTHOST_TRIAL/project` with the real extensions `names`; the folder has
/// `runtime/`, `dl/` and `project/`.
fn trial(cx: &mut TestAppContext, names: &[&str]) -> (Harness, PathBuf) {
    let trial = PathBuf::from(std::env::var_os("NV_EXTHOST_TRIAL").expect("NV_EXTHOST_TRIAL"));
    let h = setup(cx, &[]);
    let app = h.dir.join("app");
    std::fs::create_dir_all(app.join("data")).unwrap();
    std::os::unix::fs::symlink(trial.join("runtime"), app.join("data/runtime")).unwrap();
    let store = Store::new(app.join("extensions"));
    for name in names {
        let file = trial.join(format!("dl/{name}.vsix"));
        store
            .install(&file, None, &Version::new(1, 143, 0))
            .unwrap();
    }
    load(&h, cx, Build::of_this_computer().unwrap());
    // A project of its own for the database.
    let of = if names[0] == "mtxr.sqltools" {
        "dbproject"
    } else {
        "project"
    };
    let project = trial.join(of);
    cx.update(|cx| {
        let trusted = project.clone();
        nv_shell::folder::update_storage(cx, |s| {
            s.workspace_trust.set_paths_trust(&[trusted], true);
        });
    });
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(project.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    (h, project)
}

#[gpui::test]
#[ignore = "needs the extension host and extensions on disk"]
fn prettier_and_eslint_work_in_a_window(cx: &mut TestAppContext) {
    let (h, project) = trial(cx, &["esbenp.prettier-vscode", "dbaeumer.vscode-eslint"]);
    let began = std::time::Instant::now();
    h.open(cx, &project.join("src/bad.js"));
    until(cx, "ESLint's problems", |cx| counts(&h, cx).total() == 3);
    println!("problems after {:?}", began.elapsed());
    let before = marked(&h, cx);
    until(cx, "Prettier", |cx| {
        keys(&h, cx, "shift-alt-f");
        marked(&h, cx) != before
    });
    println!("formatted after {:?}", began.elapsed());
    assert!(marked(&h, cx).contains("function add(a, b) {\n  return a == b ? missing : [a, b];"));
    until(cx, "the problems of the new text", |cx| {
        counts(&h, cx).total() == 3
    });
}

#[gpui::test]
#[ignore = "needs the extension host and extensions on disk"]
fn docker_and_database_views_work_in_a_window(cx: &mut TestAppContext) {
    let names = [
        "ms-azuretools.vscode-containers",
        "mtxr.sqltools",
        "mtxr.sqltools-driver-pg",
    ];
    // A `docker` that only says things, when there is one in `bin/`.
    let bin = PathBuf::from(std::env::var_os("NV_EXTHOST_TRIAL").unwrap()).join("bin");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: this test is run on its own, and nothing else reads the environment yet.
    unsafe { std::env::set_var("PATH", path) };
    let (h, _) = trial(cx, &names);
    let rows = |cx: &mut TestAppContext, view: &str| {
        let window = h.window;
        window
            .update(cx, |wb, _, _| wb.extension_tree_rows(view))
            .unwrap()
    };
    let began = std::time::Instant::now();
    h.click(cx, "activity-containersView");
    until(cx, "the containers", |cx| {
        rows(cx, "vscode-containers.views.containers").len() > 1
    });
    println!("containers after {:?}", began.elapsed());
    for view in ["containers", "images", "registries", "help"] {
        let view = format!("vscode-containers.views.{view}");
        println!("{view}: {:#?}", rows(cx, &view));
    }
    h.click(cx, "activity-sqltoolsActivityBarContainer");
    let (began, cx2) = (
        std::time::Instant::now(),
        gpui::VisualTestContext::from_window(h.any, cx),
    );
    while began.elapsed().as_secs() < 3 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx2.run_until_parked();
    }
    for view in ["ConnectionExplorer", "BookmarksExplorer", "HistoryExplorer"] {
        let view = format!("sqltoolsView{view}");
        println!("{view}: {:#?}", rows(cx, &view));
    }
}

/// Needs a database at the address that `dbproject/.vscode/settings.json` has, with a table
/// `fruit`.
#[gpui::test]
#[ignore = "needs the extension host, extensions and a database"]
fn a_database_is_asked_from_a_window(cx: &mut TestAppContext) {
    let (h, project) = trial(cx, &["mtxr.sqltools", "mtxr.sqltools-driver-pg"]);
    h.open(cx, &project.join("q.sql"));
    h.click(cx, "activity-sqltoolsActivityBarContainer");
    let window = h.window;
    until(cx, "the connection", |cx| {
        let view = "sqltoolsViewConnectionExplorer";
        let rows = window.update(cx, |wb, _, _| wb.extension_tree_rows(view));
        rows.unwrap().iter().any(|r| r.starts_with("Shop"))
    });
    until(cx, "the lines above the query", |cx| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        let texts = window.update(cx, |wb, _, cx| {
            cx.notify();
            wb.active_view().unwrap().read(cx).lens_texts()
        });
        texts
            .unwrap()
            .iter()
            .any(|(_, t)| t.contains("Run on active connection"))
    });
    let run = "sqltools.executeQueryFromFile";
    window
        .update(cx, |wb, window, cx| wb.run_command(run, window, cx))
        .unwrap();
    until(cx, "the question which connection", |cx| {
        let asks = window.update(cx, |wb, _, cx| {
            let quick = wb.quick.as_ref();
            quick.is_some_and(|q| q.picker.read(cx).items().iter().any(|i| i.label == "Shop"))
        });
        asks.unwrap()
    });
    keys(&h, cx, "enter");
    let page = |cx: &mut TestAppContext| {
        let all = window.update(cx, |wb, _, _| wb.page_records()).unwrap();
        all.into_iter().next()
    };
    until(cx, "the page", |cx| page(cx).is_some());
    let seen = page(cx).unwrap();
    let tell = |cx: &mut TestAppContext, event: &dyn Fn() -> nv_webview::PageEvent| {
        window
            .update(cx, |wb, _, _| wb.simulate_page(event))
            .unwrap();
        cx.run_until_parked();
    };
    use nv_webview::PageEvent;
    tell(cx, &|| PageEvent::Loaded);
    let ready = r#"{"action":"NOTIFY:VIEW_READY","payload":true}"#;
    tell(cx, &|| PageEvent::Message(ready.into()));
    until(cx, "the rows", |_| {
        seen.borrow()
            .scripts
            .iter()
            .any(|s| s.contains("\"name\":\"pear\""))
    });
    tell(cx, &|| PageEvent::Asked(9, "/".into()));
    // What the page gets, for a look at it in a real one.
    let (out, seen) = (project.parent().unwrap().join("page"), seen.borrow());
    std::fs::create_dir_all(&out).unwrap();
    let html = seen.answers.last().unwrap().1.as_ref().unwrap();
    std::fs::write(out.join("page.html"), &html.0).unwrap();
    std::fs::write(out.join("after.js"), seen.scripts.join("\n")).unwrap();
}
