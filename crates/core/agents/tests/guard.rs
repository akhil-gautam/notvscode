//! No test starts the user's real agent CLIs (P7-SAFE-1). The fuse (`NV_TEST_NO_REAL_AGENTS`)
//! refuses them at run time; this reads every test source under `crates/` and fails on a
//! pattern that reaches the machine's own lookup: it is caught in review, not on a machine
//! that has an agent installed. `agent_host/tests/live.rs` (ignored, `NV_LIVE_AGENTS=1`) is
//! the one file allowed to.
//!
//! It also fails a test text (under `tests/`, `examples/` or `benches/`, Rust or a JSON
//! fixture) whose terminal request (a fake agent's `terminal` step, a `CreateTerminalRequest`
//! or a recorded `terminal/create`) may start a builtin agent's CLI (P7-FU-1). The runtime
//! fuse in `nv_agents::terminal_fuse` refuses such a request; this catches it in review.
use nv_agents::terminal_fuse::{Refusal, agent_in_command_line, agent_programs};
use std::path::{Path, PathBuf};

/// Patterns that reach the default lookup or the real launcher (test sources only).
const FORBIDDEN: &[&str] = &[
    "AgentHostGlobal::installed",
    "agents: None",
    "Agents::detect(",
    "SearchPath::detect(",
    "SearchPath::detect_with(",
    "Detection::default()",
];

/// Forbidden unless the same file has a `set_detection` or an injected probe: they take a
/// lookup in the caller's hands, which a test must give.
const NEEDS_OWN_LOOKUP: &[&str] = &[
    "detect_agents(",
    "Agents::detect_with(",
    "Agents::detect_after_capture(",
];

/// The fuse's off switch, in `src` and tests: it disarms the fuse for the whole process.
const LIFT: &[&str] = &["allow_real_agents_for_live_tests", "lift_for_live_tests"];

/// A pattern that is fine in one named file (by path under `crates/`, component-wise).
/// `SearchPath::detect_from(` only builds a search path from a script's shell and resolves
/// nothing.
const FILE_ALLOWED: &[(&str, &str)] =
    &[("SearchPath::detect_from(", "core/agents/tests/registry.rs")];

/// The files allowed to use the real agents, and the one allowed to name the patterns.
const LIVE: &str = "core/agent_host/tests/live.rs";
const GUARD: &str = "core/agents/tests/guard.rs";

/// Where the lift is defined and re-exported.
const LIFT_HOMES: &[&str] = &["core/shell_env/src/agent_fuse.rs", "core/agents/src/lib.rs"];

/// The one test allowed to name an agent CLI in a terminal request: the terminal fuse's own,
/// whose agent-named programs are marker scripts under the temp dir.
const TERMINAL_ALLOWED: &str = "core/acp/tests/terminal_fuse.rs";

/// The start of a terminal request whose arguments follow in brackets (Rust).
const TERMINAL_CALLS: &[&str] = &["CreateTerminalRequest::new(", "Step::Terminal {"];

/// The text files a test may hold a fake agent's script or a recording in.
const TEST_TEXT: &[&str] = &["rs", "json", "jsonl", "sh"];

/// What in `text` (the source at `rel`, a path under `crates/`) starts or may start a real
/// agent. Comments are skipped. `is_test` is a file under `tests/`.
fn violations(rel: &Path, text: &str, is_test: bool) -> Vec<String> {
    let in_set = |paths: &[&str]| paths.iter().any(|p| rel == Path::new(p));
    if rel == Path::new(GUARD) {
        return Vec::new();
    }
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    if is_test && rel != Path::new(LIVE) && rel != Path::new(TERMINAL_ALLOWED) {
        out.extend(agent_terminal_requests(&code));
    }
    if rel != Path::new(LIVE) && !in_set(LIFT_HOMES) {
        for p in LIFT.iter().filter(|p| code.contains(**p)) {
            out.push(format!("`{p}` (only live.rs may lift the fuse)"));
        }
    }
    if !is_test || rel == Path::new(LIVE) {
        return out;
    }
    for p in FORBIDDEN {
        if code.contains(p) {
            out.push(format!("`{p}`"));
        }
    }
    for (p, file) in FILE_ALLOWED {
        if code.contains(p) && rel != Path::new(file) {
            out.push(format!("`{p}` (allowed only in {file})"));
        }
    }
    // An injected probe is `probe: Some(..)`: a bare "probe" also matches `probe: None`, the
    // real `--version` lookup, and unrelated names.
    let own_lookup = code.contains("set_detection") || code.contains("probe: Some(");
    for p in NEEDS_OWN_LOOKUP {
        if code.contains(p) && !own_lookup {
            out.push(format!(
                "`{p}` without `set_detection` or an injected probe"
            ));
        }
    }
    out
}

/// The terminal requests in `code` that may start an agent CLI: each string literal of a
/// request is read as a command line (so `"sh", "-c", "x; claude"` and `"env", "claude"` are
/// caught by their last literal).
fn agent_terminal_requests(code: &str) -> Vec<String> {
    let names = agent_programs();
    let mut out = Vec::new();
    for (start, end) in terminal_request_spans(code) {
        for lit in string_literals(&code[start..end]) {
            if let Some(Refusal::Agent(name)) = agent_in_command_line(&lit, &names) {
                out.push(format!(
                    "a terminal request runs the agent CLI `{name}` ({lit:?}); a test runs \
                     a marker under the temp dir, by path, in {TERMINAL_ALLOWED} only"
                ));
            }
        }
    }
    out
}

/// Byte spans of the terminal requests in `code`: a Rust call or struct with its brackets
/// (and a builder chain after it, `.args(..)`), or the JSON object around `"do": "terminal"`
/// or `"terminal/create"`.
fn terminal_request_spans(code: &str) -> Vec<(usize, usize)> {
    let b = code.as_bytes();
    let mut spans = Vec::new();
    for call in TERMINAL_CALLS {
        for (at, _) in code.match_indices(call) {
            let mut end = closing(b, at + call.len());
            // `.args(vec![..])`, `.env(..)`: the rest of the request.
            loop {
                let rest = &code[end..];
                let trimmed = rest.trim_start();
                let Some(chain) = trimmed.strip_prefix('.') else {
                    break;
                };
                let Some(open) = chain.find('(') else {
                    break;
                };
                if !chain[..open]
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_')
                {
                    break;
                }
                end = closing(b, end + (rest.len() - chain.len()) + open + 1);
            }
            spans.push((at, end));
        }
    }
    for (at, m) in code
        .match_indices("\"terminal\"")
        .chain(code.match_indices("terminal/create"))
    {
        if m == "\"terminal\"" {
            // Only as the value of `"do"`.
            let before = code[..at].trim_end();
            let Some(before) = before.strip_suffix(':') else {
                continue;
            };
            if !before.trim_end().ends_with("\"do\"") {
                continue;
            }
        }
        spans.push((opening(b, at), closing(b, at + m.len())));
    }
    spans
}

/// The index just after the bracket that closes the one open at `from` (strings skipped), or
/// `from` + 4000 at most.
fn closing(b: &[u8], from: usize) -> usize {
    let cap = (from + 4000).min(b.len());
    let mut depth = 0usize;
    let mut i = from;
    while i < cap {
        match b[i] {
            b'"' => i = string_end(b, i),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return i + 1;
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    cap
}

/// The index of the bracket open around `at` (2000 bytes back at most).
fn opening(b: &[u8], at: usize) -> usize {
    let floor = at.saturating_sub(2000);
    let mut depth = 0usize;
    let mut i = at;
    while i > floor {
        i -= 1;
        match b[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    floor
}

/// The index of the `"` that ends the string starting at `b[start]` (or the last index).
fn string_end(b: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'"' => return i,
            _ => {}
        }
        i += 1;
    }
    b.len().saturating_sub(1)
}

/// The string literals in `code`, unescaped: Rust and JSON `"…"` and Rust raw `r#"…"#`.
fn string_literals(code: &str) -> Vec<String> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'r' && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
            if b.get(i + 1 + hashes) == Some(&b'"') {
                let body = i + 2 + hashes;
                let close = format!("\"{}", "#".repeat(hashes));
                let end = code[body..].find(&close).map_or(b.len(), |e| body + e);
                out.push(code[body..end].to_string());
                i = end + close.len();
                continue;
            }
        }
        if b[i] == b'\'' {
            // A char literal (`'"'`, `'\''`) is not a string's start.
            if b.get(i + 2) == Some(&b'\'') {
                i += 3;
                continue;
            }
            if b.get(i + 1) == Some(&b'\\') && b.get(i + 3) == Some(&b'\'') {
                i += 4;
                continue;
            }
        }
        if b[i] == b'"' {
            let end = string_end(b, i);
            out.push(unescape(&code[i + 1..end.max(i + 1)]));
            i = end + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn sources(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, exts, out);
        } else if p.extension().is_some_and(|x| exts.iter().any(|e| x == *e)) {
            out.push(p);
        }
    }
}

/// The test texts and the `src` files of every crate under `crates` (`<group>/<crate>/`).
fn walk(crates: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut tests, mut src) = (Vec::new(), Vec::new());
    for group in std::fs::read_dir(crates).into_iter().flatten().flatten() {
        for krate in std::fs::read_dir(group.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            // Examples and benches are dev builds like tests: scanned as tests.
            // JSON fixtures and scripts too: a fake agent's script may live in one.
            for dir in ["tests", "examples", "benches"] {
                sources(&krate.path().join(dir), TEST_TEXT, &mut tests);
            }
            sources(&krate.path().join("src"), &["rs"], &mut src);
        }
    }
    (tests, src)
}

#[test]
fn no_source_reaches_the_real_agents() {
    // crates/core/agents -> crates
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates dir")
        .to_path_buf();
    let (tests, src) = walk(&crates);
    assert!(tests.len() > 100, "found only {} test files", tests.len());
    assert!(src.len() > 100, "found only {} src files", src.len());
    let mut bad = Vec::new();
    for (files, is_test) in [(tests, true), (src, false)] {
        for f in files {
            let rel = f.strip_prefix(&crates).unwrap_or(&f).to_path_buf();
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            for v in violations(&rel, &text, is_test) {
                bad.push(format!("{}: {v}", rel.display()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "sources that may run a real agent:\n{}",
        bad.join("\n")
    );
}

fn plant(rel: &str, text: &str, is_test: bool) -> Vec<String> {
    violations(Path::new(rel), text, is_test)
}

#[test]
fn a_planted_pattern_is_caught() {
    for planted in [
        "let g = AgentHostGlobal::installed();",
        "AgentHostGlobal { launcher, agents: None, cwd }",
        "let a = Agents::detect();",
        "let s = SearchPath::detect(Duration::from_secs(1));",
        "let s = SearchPath::detect_with(Duration::from_secs(1), None);",
        "let s = SearchPath::detect_from(shell, timeout);",
        "p.detect_agents(cx);",
        "let a = Agents::detect_with(&d);",
        "let a = Agents::detect_after_capture(&d);",
        "let d = Detection::default();",
    ] {
        assert!(
            !plant("ui/shell/tests/shell/x.rs", planted, true).is_empty(),
            "{planted}"
        );
    }
}

#[test]
fn a_planted_lift_outside_the_allowlist_is_caught_in_src_and_tests() {
    let call = "nv_agents::allow_real_agents_for_live_tests();";
    assert!(!plant("ui/shell/src/x.rs", call, false).is_empty());
    assert!(!plant("ui/shell/tests/shell/x.rs", call, true).is_empty());
    assert!(!plant("ui/shell/src/x.rs", "lift_for_live_tests();", false).is_empty());
    // Its definition, its re-export and live.rs are allowed.
    assert!(plant("core/agents/src/lib.rs", call, false).is_empty());
    assert!(
        plant(
            "core/shell_env/src/agent_fuse.rs",
            "pub fn lift_for_live_tests() {}",
            false
        )
        .is_empty()
    );
    assert!(plant("core/agent_host/tests/live.rs", call, true).is_empty());
}

#[test]
fn paths_match_component_wise_not_by_suffix() {
    let call = "nv_agents::allow_real_agents_for_live_tests();";
    // A lookalike path is not the allowed one.
    assert!(!plant("core/fake_agent_host/tests/live.rs", call, true).is_empty());
    assert!(!plant("core/agent_host/tests/live.rs.bak/x.rs", call, true).is_empty());
    assert!(!plant("ui/x/core/agents/src/lib.rs", call, false).is_empty());
    assert!(
        !plant(
            "core/other/tests/registry.rs",
            "SearchPath::detect_from(s, t)",
            true
        )
        .is_empty()
    );
    assert!(
        plant(
            "core/agents/tests/registry.rs",
            "SearchPath::detect_from(s, t)",
            true
        )
        .is_empty()
    );
}

#[test]
fn a_detection_whose_probe_is_none_or_only_a_name_is_caught() {
    let t = |text| plant("ui/shell/tests/shell/x.rs", text, true);
    assert!(
        !t("Agents::detect_with(&Detection { probe: None, fallback: None, config: None })")
            .is_empty()
    );
    assert!(!t("fn busy_update_probe_for_test() {}\nAgents::detect_with(&d);").is_empty());
}

#[test]
fn a_detection_with_its_own_lookup_and_a_comment_are_not_flagged() {
    let t = |text| plant("ui/shell/tests/shell/x.rs", text, true);
    assert!(t("p.set_detection(d);\np.detect_agents(cx);").is_empty());
    assert!(t("Agents::detect_with(&Detection { probe: Some(probe), ..d })").is_empty());
    assert!(t("// Agents::detect( is what the app does\nlet x = 1;").is_empty());
    assert!(t("d.installed()").is_empty());
}

#[test]
fn a_terminal_request_that_runs_an_agent_cli_is_caught() {
    let t = |rel, text| plant(rel, text, true);
    for planted in [
        // A fake agent's terminal step, as JSON in Rust and as a script fixture.
        r#"steps(json!([{"do": "terminal", "id": "t", "command": "claude --version"}]))"#,
        r#"json!([{"id": "t", "command": "sh -c 'x; claude'", "do": "terminal"}])"#,
        r#"json!([{"do":"terminal","id":"t","command":"sh","args":["-c","x; claude"]}])"#,
        r#"json!([{"do": "terminal", "id": "t", "command": "/usr/local/bin/codex"}])"#,
        r#"json!([{"do": "terminal", "id": "t", "command": "env", "args": ["gemini"]}])"#,
        // The step type and the request built by hand.
        r#"Step::Terminal { id: "t".into(), command: "opencode".into(), args: vec![] }"#,
        r#"CreateTerminalRequest::new("s", "claude -p hi")"#,
        r#"CreateTerminalRequest::new("s", "/bin/sh").args(vec!["-c".into(), "exec codex".into()])"#,
        r##"CreateTerminalRequest::new("s", r#"echo "$(claude)""#)"##,
    ] {
        assert!(!t("core/x/tests/x.rs", planted).is_empty(), "{planted}");
    }
    // A recorded `terminal/create` in a JSON fixture.
    let recorded = r#"{"jsonrpc":"2.0","id":3,"method":"terminal/create","params":{"sessionId":"s","command":"claude","args":["--version"]}}"#;
    assert!(!t("core/x/tests/fixtures/run.jsonl", recorded).is_empty());
    // Examples and benches are scanned as tests.
    let step = r#"json!([{"do": "terminal", "id": "t", "command": "claude"}])"#;
    assert!(!t("core/x/examples/x.rs", step).is_empty());
    // Only the fuse's own test may.
    assert!(t("core/acp/tests/terminal_fuse.rs", step).is_empty());
    assert!(!t("core/acp/tests/terminal_fuse.rs.bak/x.rs", step).is_empty());
}

#[test]
fn a_harmless_terminal_request_or_an_agent_name_elsewhere_is_not_flagged() {
    let t = |text| plant("core/x/tests/x.rs", text, true);
    assert!(
        t(r#"json!([{"do": "terminal", "id": "t", "command": "pwd", "echo": true}])"#).is_empty()
    );
    // Each literal is read alone, so an agent's name as a lone argument is flagged too: the
    // lint errs towards flagging.
    assert!(
        !t(r#"json!([{"do": "terminal", "id": "t", "command": "echo", "args": ["claude"]}])"#)
            .is_empty()
    );
    assert!(t(r#"CreateTerminalRequest::new("s", "echo 'claude'")"#).is_empty());
    // "claude" outside a terminal request is another matter (the agent id of a spec).
    assert!(t(r#"let spec = registry.get("claude"); panel_view: "terminal".into()"#).is_empty());
}

#[test]
fn json_fixtures_and_scripts_under_tests_are_read() {
    let acp_tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../acp/tests");
    let mut found = Vec::new();
    sources(&acp_tests, TEST_TEXT, &mut found);
    assert!(
        found
            .iter()
            .any(|p| p.ends_with("fixtures/opencode-edit.jsonl")),
        "{found:?}"
    );
    assert!(found.iter().any(|p| p.ends_with("terminals.rs")));
    for ext in ["json", "sh"] {
        assert!(TEST_TEXT.contains(&ext), "{ext}");
    }
}

#[test]
fn examples_and_benches_are_walked_as_tests() {
    let dir = tempfile::tempdir().unwrap();
    let krate = dir.path().join("core/x");
    for (sub, file) in [
        ("tests", "t.rs"),
        ("examples", "e.rs"),
        ("benches", "b.rs"),
        ("tests/fixtures", "f.jsonl"),
        ("src", "lib.rs"),
    ] {
        std::fs::create_dir_all(krate.join(sub)).unwrap();
        std::fs::write(krate.join(sub).join(file), "").unwrap();
    }
    let (tests, src) = walk(dir.path());
    let names = |v: &[PathBuf]| {
        let mut n: Vec<String> = v
            .iter()
            .map(|p| p.strip_prefix(&krate).unwrap().display().to_string())
            .collect();
        n.sort();
        n
    };
    assert_eq!(
        names(&tests),
        [
            "benches/b.rs",
            "examples/e.rs",
            "tests/fixtures/f.jsonl",
            "tests/t.rs"
        ]
    );
    assert_eq!(names(&src), ["src/lib.rs"]);
}
