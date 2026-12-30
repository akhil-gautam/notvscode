//! No test starts the user's real agent CLIs (P7-SAFE-1). The fuse (`NV_TEST_NO_REAL_AGENTS`)
//! refuses them at run time; this reads every test source under `crates/` and fails on a
//! pattern that reaches the machine's own lookup: it is caught in review, not on a machine
//! that has an agent installed. `agent_host/tests/live.rs` (ignored, `NV_LIVE_AGENTS=1`) is
//! the one file allowed to.
//!
//! It also fails a test text (under `tests/`, `examples/` or `benches/`, Rust or a JSON
//! fixture, and a `#[cfg(test)]` module in `src/`) whose terminal request (a fake agent's
//! `terminal` step, a `CreateTerminalRequest` or a recorded `terminal/create`) the armed
//! terminal fuse would refuse (P7-FU-1): it makes the fuse's own allowlist decision
//! (`nv_agents::terminal_fuse::refused_request`) on the request's command and arguments. A
//! command may be a literal, a `let`, `const` or `static` holding one, or a parameter of the
//! helper `fn` the request sits in, read at the helper's call sites; one the guard cannot read
//! so is a failure too. The runtime fuse refuses such a request; this catches it in review.
use nv_agents::terminal_fuse::{ALLOWED_PROGRAMS, refused_request};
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
/// `live.rs` is outside the terminal rule too.
const LIVE: &str = "core/agent_host/tests/live.rs";

/// The test that shows the lift disarms the terminal fuse: a binary of its own that starts
/// nothing. It may lift; nothing else in it is exempt.
const LIFT_TEST: &str = "core/agent_host/tests/fuse_lift.rs";
const GUARD: &str = "core/agents/tests/guard.rs";

/// Where the lift is defined and re-exported.
const LIFT_HOMES: &[&str] = &["core/shell_env/src/agent_fuse.rs", "core/agents/src/lib.rs"];

/// The one test allowed to make terminal requests the fuse refuses: the terminal fuse's own,
/// whose refused programs are marker scripts under the temp dir. Only the literals in
/// [`ALLOWED_IN_FUSE_TEST`] are allowed there, and commands built at run time (the markers'
/// paths): a new literal (a real path) is caught.
const TERMINAL_ALLOWED: &str = "core/acp/tests/terminal_fuse.rs";

/// The refused literals the fuse's own test may use, as a command or an argument: bare names
/// and `sh -c` lines that reach only its markers (its `PATH` is the markers' dir and the
/// system dirs).
const ALLOWED_IN_FUSE_TEST: &[&str] = &[
    "claude --version",
    "sh -c 'x; claude'",
    "x; claude",
    "helper",
    "env helper",
    "echo hi; helper",
];

/// The start of a Rust terminal request whose arguments follow in brackets.
const TERMINAL_CALLS: &[(&str, Form)] = &[
    ("CreateTerminalRequest::new(", Form::Create),
    ("Step::Terminal {", Form::Step),
];

/// How a terminal request is written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    /// `CreateTerminalRequest::new(session, command)`, then `.args(…)` in its builder chain.
    Create,
    /// `Step::Terminal { command: …, args: … }`.
    Step,
    /// A JSON object with `"command"` and `"args"` (a fake agent's step, a recorded request).
    Json,
}

/// What the guard reads of one terminal request.
#[derive(Debug, PartialEq)]
enum Read {
    /// What the fuse would get: the command, its arguments and the variables it sets.
    Request(String, Vec<String>, Vec<(String, String)>),
    /// A request whose command or arguments are not literals the guard can find (the text).
    Unreadable(String),
    /// A request that runs past the bounds the guard reads within (its start).
    TooLong(String),
}

/// The text files a test may hold a fake agent's script or a recording in.
const TEST_TEXT: &[&str] = &["rs", "json", "jsonl", "sh"];

/// Maximum total bytes scanned across `#[cfg(test)]` modules in a single `src` file.
const MAX_CFG_TEST_SCAN_BYTES: usize = 1_000_000;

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
    if is_test && rel != Path::new(LIVE) {
        out.extend(terminal_violations(
            rel,
            &code,
            rel == Path::new(TERMINAL_ALLOWED),
        ));
    }
    if !is_test {
        // A `#[cfg(test)]` module in `src` is a test too: read the whole module (no 4000-byte
        // cap), bounded in total per file. Past the bound, the file fails.
        let b = code.as_bytes();
        let mut remaining = MAX_CFG_TEST_SCAN_BYTES;
        let mut scanned_until = 0usize;
        for (at, _) in code.match_indices("#[cfg(test)]") {
            if at < scanned_until {
                continue;
            }
            let Some(open) = code[at..].find('{') else {
                continue;
            };
            let Some(end) = closing_within(b, at + open + 1, remaining.saturating_sub(open + 1))
            else {
                out.push(format!(
                    "{}: a `#[cfg(test)]` module runs past the guard's scan budget \
                     ({MAX_CFG_TEST_SCAN_BYTES} bytes per file), so it is not read in full",
                    rel.display()
                ));
                break;
            };
            remaining -= end - at;
            scanned_until = end;
            if rel != Path::new("core/workspace/tests/trash_guard.rs")
                && code[at..end].contains("env_clear(")
            {
                out.push(
                    "`env_clear(` in a `#[cfg(test)]` module (it drops the fuse's variable)"
                        .to_string(),
                );
            }
            out.extend(terminal_violations(rel, &code[at..end], false));
        }
    }
    if rel != Path::new(LIVE) && rel != Path::new(LIFT_TEST) && !in_set(LIFT_HOMES) {
        for p in LIFT.iter().filter(|p| code.contains(**p)) {
            out.push(format!(
                "`{p}` (only live.rs and fuse_lift.rs may lift the fuse)"
            ));
        }
    }
    if rel == Path::new(LIFT_TEST) {
        for p in ["Command::new", "nv_process::spawn", "AgentSession"] {
            if code.contains(p) {
                out.push(format!(
                    "`{p}` (fuse_lift.rs may not spawn or start a session)"
                ));
            }
        }
        out.extend(lift_test_calls(&code));
    }
    // The lift is process-wide: a second test in its binary would run while it is lifted.
    let lifts = rel == Path::new(LIFT_TEST) || LIFT.iter().any(|p| code.contains(p));
    if is_test && rel != Path::new(LIVE) && lifts {
        let tests = test_attributes(&code).len();
        if tests > 1 {
            out.push(format!(
                "more than one test ({tests}) in a file that lifts the fuse"
            ));
        }
    }
    if rel == Path::new(LIVE) {
        for at in test_attributes(&code) {
            if !attributes_around(&code, at).contains("#[ignore") {
                out.push(format!(
                    "a test in live.rs that is not `#[ignore]` ({:?}): it would run, lifted, \
                     with the rest",
                    code[at..].chars().take(80).collect::<String>()
                ));
            }
        }
    }
    if is_test
        && rel != Path::new("core/workspace/tests/trash_guard.rs")
        && code.contains("env_clear(")
    {
        out.push("`env_clear(` in a test (it drops the fuse's variable)".to_string());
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

/// The terminal requests in `code` that the armed fuse would refuse, or whose command the
/// guard cannot read, as violations. `fuse_test`: the fuse's own test, which may make the
/// requests in [`ALLOWED_IN_FUSE_TEST`] and ones built at run time (its markers' paths).
fn terminal_violations(rel: &Path, code: &str, fuse_test: bool) -> Vec<String> {
    let named = |s: &String| ALLOWED_IN_FUSE_TEST.contains(&s.as_str());
    let mut out = Vec::new();
    for read in terminal_requests(code) {
        match read {
            Read::TooLong(text) => out.push(format!(
                "{}: a terminal request longer than the guard reads ({REQUEST_SCAN_BYTES} bytes \
                 on, {REQUEST_LOOKBACK_BYTES} back) ({text:?}), so it is not read in full",
                rel.display()
            )),
            Read::Request(command, args, env) => {
                if fuse_test && (named(&command) || args.iter().any(named)) {
                    continue;
                }
                let env = env.iter().map(|(n, v)| (n.as_str(), v.as_str()));
                if let Some(why) = refused_request(&command, &args, env) {
                    out.push(format!(
                        "the test fuse refuses the terminal request {command:?} {args:?}: {why}; \
                         a test runs only {ALLOWED_PROGRAMS:?} (markers under the temp dir in \
                         {TERMINAL_ALLOWED} only)"
                    ));
                }
            }
            Read::Unreadable(text) if !fuse_test => out.push(format!(
                "a terminal request whose command the guard cannot read ({text:?}): write it as a \
                 literal (or a `let`/`const` of one) so the fuse's decision can be checked"
            )),
            Read::Unreadable(_) => {}
        }
    }
    out
}

/// What `fuse_lift.rs` may call, by the path it writes: the fuse's queries, the lift, the
/// re-arm and what asserting on them needs (and closures it binds with `let NAME = |…|`).
const LIFT_TEST_CALLS: &[&str] = &[
    "nv_agents::terminal_fuse::refused_terminal",
    "nv_agents::refuses_real_agent",
    "nv_agents::allow_real_agents_for_live_tests",
    "nv_agents::rearm_real_agents_fuse",
    "std::path::Path::new",
    "assert!",
    "assert_eq!",
    ".is_some",
];

/// Items that would let `fuse_lift.rs` rename or bring in what it calls.
const LIFT_TEST_ITEMS: &[&str] = &["mod ", "use ", "extern crate", "macro_rules!"];

/// Words before a `(` that are not calls.
const KEYWORDS: &[&str] = &[
    "if", "while", "match", "return", "in", "for", "let", "mut", "ref", "move", "as", "else",
    "where", "impl", "dyn", "unsafe", "fn",
];

/// The calls and items in `fuse_lift.rs` beyond [`LIFT_TEST_CALLS`] and its own closures. Every
/// call is named (a path, a `.method` or a `macro!`); one through an expression (`(f)(x)`,
/// `f()(x)`, `f::<T>(x)`) is a failure too.
fn lift_test_calls(code: &str) -> Vec<String> {
    let b = code.as_bytes();
    let starts_word = |at: usize| at == 0 || !is_ident_byte(b[at - 1]);
    let mut out: Vec<String> = LIFT_TEST_ITEMS
        .iter()
        .filter(|item| code.match_indices(**item).any(|(at, _)| starts_word(at)))
        .map(|item| format!("`{item}` (fuse_lift.rs may not rename or bring in code)"))
        .collect();
    let closures: Vec<&str> = code
        .match_indices("let ")
        .filter_map(|(at, m)| {
            let rest = &code[at + m.len()..];
            let name_len = rest.bytes().take_while(|&c| is_ident_byte(c)).count();
            let value = rest[name_len..]
                .trim_start()
                .strip_prefix('=')?
                .trim_start();
            let value = value.strip_prefix("move").unwrap_or(value).trim_start();
            value.starts_with('|').then_some(&rest[..name_len])
        })
        .filter(|name| !name.is_empty())
        .collect();
    let mut i = 0;
    while i < b.len() {
        if let Some(end) = literal_end(b, i) {
            i = end + 1;
            continue;
        }
        let open = b[i];
        if !matches!(open, b'(' | b'[' | b'{') {
            i += 1;
            continue;
        }
        let before = code[..i].trim_end();
        let macro_name = before.strip_suffix('!');
        let path_of = |s: &str| {
            let from = s
                .char_indices()
                .rev()
                .find(|&(_, c)| !(c.is_alphanumeric() || c == '_' || c == ':'))
                .map_or(0, |(p, c)| p + c.len_utf8());
            (s[..from].to_string(), s[from..].to_string())
        };
        let call = match macro_name {
            // `!(…)`: a negation.
            Some(m) if path_of(m).1.is_empty() => None,
            Some(m) => Some(format!("{}!", path_of(m).1)),
            None if open != b'(' => None,
            None if before.ends_with([')', ']', '>']) => {
                Some(String::from("a call the guard cannot name"))
            }
            None => {
                let (lead, path) = path_of(before);
                let definition = lead.trim_end().ends_with("fn");
                if path.is_empty() || definition || KEYWORDS.contains(&path.as_str()) {
                    None
                } else if lead.ends_with('.') {
                    Some(format!(".{path}"))
                } else {
                    Some(path)
                }
            }
        };
        if let Some(call) = call
            && !LIFT_TEST_CALLS.contains(&call.as_str())
            && !closures.contains(&call.as_str())
        {
            let msg = if call.contains(' ') {
                call
            } else {
                format!("`{call}`")
            };
            out.push(format!(
                "{msg} (fuse_lift.rs may call only {LIFT_TEST_CALLS:?} and its own closures)"
            ));
        }
        i += 1;
    }
    out
}

/// Where each test attribute in `code` is (its `#`): `#[test]`, or one whose path ends in
/// `::test` (with arguments or not), however it is spaced (`# [ test ]`, `#[gpui :: test]`).
fn test_attributes(code: &str) -> Vec<usize> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    for (at, _) in code.match_indices('#') {
        let Some(body) = code[at + 1..].trim_start().strip_prefix('[') else {
            continue;
        };
        let open = code.len() - body.len();
        let Some(end) = closing(b, open) else {
            continue;
        };
        let attribute: String = code[open..end - 1]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let path = attribute.split('(').next().unwrap_or_default();
        if path == "test" || path.ends_with("::test") {
            out.push(at);
        }
    }
    out
}

/// The attributes on the item whose attribute is at `at`: those before it and up to its `fn`.
fn attributes_around(code: &str, at: usize) -> &str {
    let b = code.as_bytes();
    let mut start = at;
    loop {
        let before = code[..start].trim_end();
        if !before.ends_with(']') {
            break;
        }
        let Some(open) = before.rfind("#[") else {
            break;
        };
        let Some(end) = closing(b, open + 2) else {
            break;
        };
        if end != before.len() {
            break;
        }
        start = open;
    }
    let end = code[at..].find("fn ").map_or(code.len(), |f| at + f);
    &code[start..end]
}

/// Every terminal request in `code`, as the fuse would get it: its command and arguments, each
/// resolved to the literals it can hold.
fn terminal_requests(code: &str) -> Vec<Read> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    for span in terminal_request_spans(code) {
        let (start, end, form) = match span {
            Ok(span) => span,
            Err(at) => {
                out.push(Read::TooLong(code[at..].chars().take(120).collect()));
                continue;
            }
        };
        let span = &code[start..end];
        // The end of the bracket open at `span[from]`, which closes within the span.
        let inside = |from: usize| closing(b, start + from).map_or(span.len(), |c| c - start);
        let (command, args, env) = match form {
            Form::Create => {
                let open = span.find('(').map_or(span.len(), |o| o + 1);
                let close = inside(open);
                let inner = &span[open..close.saturating_sub(1).max(open)];
                let chained = |call: &str| {
                    span[close..].find(call).map(|a| {
                        let from = close + a + call.len();
                        &span[from..inside(from).saturating_sub(1).max(from)]
                    })
                };
                (
                    split_top(inner).get(1).copied(),
                    chained(".args("),
                    chained(".env("),
                )
            }
            Form::Step => (
                field(span, "command", false),
                field(span, "args", false),
                None,
            ),
            Form::Json => match field(span, "command", true) {
                // A mention (`log.contains("terminal/create")`): no request without a command.
                None => continue,
                command => (command, field(span, "args", true), field(span, "env", true)),
            },
        };
        let commands = command.and_then(|c| resolve(c, code, start, 0));
        let args = args.map_or(Some(Vec::new()), |a| resolve_list(a, code, start));
        let mut env = env.map_or(Some(Vec::new()), |e| {
            resolve_env(e, code, start, form == Form::Json)
        });
        if form == Form::Create {
            apply_post_env(&mut env, code, start, end);
        }
        match (commands, args, env) {
            (Some(commands), Some(args), Some(env)) => out.extend(
                commands
                    .into_iter()
                    .map(|c| Read::Request(c, args.clone(), env.clone())),
            ),
            _ => out.push(Read::Unreadable(span.chars().take(120).collect())),
        }
    }
    out
}

/// `let mut r = CreateTerminalRequest::new(…); r.env = …; r.env.push(…)` sets variables after
/// construction too: apply those statements (after the builder chain, in code order) to the
/// request's `env`, or mark it unreadable when a statement's list or entry cannot be read.
fn apply_post_env(env: &mut Option<Vec<(String, String)>>, code: &str, start: usize, end: usize) {
    let Some(var) = bound_var_before(code, start) else {
        return;
    };
    enum Op<'a> {
        Assign(&'a str),
        Push(&'a str),
        Extend(&'a str),
    }
    let b = code.as_bytes();
    let pat = format!("{var}.env");
    let mut ops: Vec<(usize, Op<'_>)> = Vec::new();
    for (at, _) in code.match_indices(&pat) {
        if at < end {
            continue;
        }
        if at > 0 && is_ident_byte(b[at - 1]) {
            continue;
        }
        let after_at = at + pat.len();
        let rest = code[after_at..].trim_start();
        if let Some(after_eq) = rest.strip_prefix('=').filter(|r| !r.starts_with('=')) {
            let trimmed = after_eq.trim_start();
            let val_from = code.len() - trimmed.len();
            if let Some(stmt_end) = statement_end(b, val_from) {
                let expr = code[val_from..stmt_end].trim().trim_end_matches(';').trim();
                ops.push((at, Op::Assign(expr)));
            }
        } else if let Some(call) = rest.strip_prefix('.') {
            for (name, push) in [("push(", true), ("extend(", false)] {
                if let Some(inner) = call.strip_prefix(name) {
                    let open = code.len() - inner.len() - 1;
                    let from_inner = open + 1;
                    if let Some(close) = closing(b, from_inner) {
                        let expr = code[from_inner..close - 1].trim();
                        ops.push((
                            at,
                            if push {
                                Op::Push(expr)
                            } else {
                                Op::Extend(expr)
                            },
                        ));
                    }
                }
            }
        }
    }
    ops.sort_by_key(|(at, _)| *at);
    for (_, op) in ops {
        match op {
            Op::Assign(expr) => *env = resolve_env(expr, code, start, false),
            Op::Push(expr) => {
                let wrapped = format!("vec![{expr}]");
                let one = resolve_env(&wrapped, code, start, false);
                match (env.as_mut(), one) {
                    (Some(cur), Some(one)) => cur.extend(one),
                    _ => *env = None,
                }
            }
            Op::Extend(expr) => {
                let more = resolve_env(expr, code, start, false);
                match (env.as_mut(), more) {
                    (Some(cur), Some(more)) => cur.extend(more),
                    _ => *env = None,
                }
            }
        }
    }
}

/// For a request starting at `start` in `let mut name = CreateTerminalRequest…`, the bound
/// variable name (`None` when the expression is not bound to a simple identifier).
fn bound_var_before(code: &str, start: usize) -> Option<&str> {
    let rest = code[..start].trim_end().strip_suffix('=')?;
    if rest.ends_with(['=', '!', '<', '>']) {
        return None;
    }
    let rest = rest.trim_end();
    let from = rest
        .char_indices()
        .rev()
        .find(|&(_, c)| !c.is_alphanumeric() && c != '_')
        .map_or(0, |(i, c)| i + c.len_utf8());
    let name = &rest[from..];
    (!name.is_empty()).then_some(name)
}

/// The value of `key` in the request `span`: `"key": …` in JSON, `key: …` in a Rust struct.
fn field<'a>(span: &'a str, key: &str, json: bool) -> Option<&'a str> {
    let b = span.as_bytes();
    let pattern = if json {
        format!("\"{key}\"")
    } else {
        key.to_string()
    };
    for (at, m) in span.match_indices(&pattern) {
        if !json
            && (at > 0 && is_ident_byte(b[at - 1])
                || b.get(at + m.len()).is_some_and(|&c| is_ident_byte(c)))
        {
            continue;
        }
        let rest = span[at + m.len()..].trim_start();
        let Some(value) = rest.strip_prefix(':').filter(|v| !v.starts_with(':')) else {
            continue;
        };
        let from = span.len() - value.len();
        return Some(span[from..value_end(b, from)].trim());
    }
    None
}

/// The index of the `,` or closing bracket that ends the value starting at `from`.
fn value_end(b: &[u8], from: usize) -> usize {
    let mut depth = 0usize;
    let mut i = from;
    while i < b.len() {
        if let Some(end) = literal_end(b, i) {
            i = end + 1;
            continue;
        }
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return i,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// `s` split at its top-level commas (strings and brackets skipped), each part trimmed.
fn split_top(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut parts = Vec::new();
    let mut from = 0;
    while from < b.len() {
        let end = value_end(b, from);
        parts.push(s[from..end].trim());
        from = end + 1;
    }
    if parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
}

/// The index of the last byte of the string literal (`"…"` or raw `r#"…"#`) that starts at
/// `b[i]`, if one does.
fn literal_end(b: &[u8], i: usize) -> Option<usize> {
    if b[i] == b'"' {
        return Some(string_end(b, i));
    }
    if b[i] != b'r' || (i > 0 && is_ident_byte(b[i - 1])) {
        return None;
    }
    let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
    if b.get(i + 1 + hashes) != Some(&b'"') {
        return None;
    }
    let body = i + 2 + hashes;
    let close: Vec<u8> = std::iter::once(b'"')
        .chain(std::iter::repeat_n(b'#', hashes))
        .collect();
    Some(
        b[body..]
            .windows(close.len())
            .position(|w| w == close.as_slice())
            .map_or(b.len() - 1, |p| body + p + close.len() - 1),
    )
}

/// `expr` as the one string literal it is (unescaped), if it is one.
fn literal(expr: &str) -> Option<String> {
    let b = expr.as_bytes();
    if b.is_empty() || literal_end(b, 0)? != b.len() - 1 {
        return None;
    }
    if b[0] == b'"' {
        return Some(unescape(&expr[1..expr.len() - 1]));
    }
    let hashes = b[1..].iter().take_while(|&&c| c == b'#').count();
    Some(expr[2 + hashes..expr.len() - 1 - hashes].to_string())
}

/// `expr` without the conversions that keep its text (`.into()`, `String::from(…)`, `&`, …).
fn unwrapped(mut expr: &str) -> &str {
    const SUFFIXES: &[&str] = &[
        ".into()",
        ".to_string()",
        ".to_owned()",
        ".into_owned()",
        ".clone()",
    ];
    const WRAPPERS: &[&str] = &[
        "String::from(",
        "PathBuf::from(",
        "Path::new(",
        "std::path::PathBuf::from(",
        "std::path::Path::new(",
    ];
    loop {
        let before = expr;
        expr = expr.trim().trim_start_matches('&');
        for s in SUFFIXES {
            expr = expr.strip_suffix(s).unwrap_or(expr);
        }
        for w in WRAPPERS {
            if let Some(inner) = expr.strip_prefix(w).and_then(|e| e.strip_suffix(')')) {
                expr = inner;
            }
        }
        if expr == before {
            return expr;
        }
    }
}

/// The literals the expression `expr` (in a request at `code[at]`) can hold: a literal, a
/// `let`/`const`/`static` of one, or a parameter of the `fn` it sits in, at that helper's call
/// sites. `None` when one of them is not a literal the guard can find.
fn resolve(expr: &str, code: &str, at: usize, depth: usize) -> Option<Vec<String>> {
    let expr = unwrapped(expr);
    if let Some(lit) = literal(expr) {
        return Some(vec![lit]);
    }
    if depth > 3 || !is_ident(expr) {
        return None;
    }
    let mut found = false;
    let mut out = Vec::new();
    for value in bindings(code, expr) {
        found = true;
        out.extend(resolve(value?, code, at, depth + 1)?);
    }
    if let Some(calls) = helper_arguments(code, at, expr) {
        found = true;
        for (call, value) in calls {
            out.extend(resolve(value?, code, call, depth + 1)?);
        }
    }
    found.then_some(out)
}

/// The literals of an argument list: `vec![…]`, `[…]` or `Vec::new()`, each element one
/// literal. `None` when it is not one the guard can read.
fn resolve_list(expr: &str, code: &str, at: usize) -> Option<Vec<String>> {
    let expr = unwrapped(expr);
    if expr == "Vec::new()" {
        return Some(Vec::new());
    }
    let inner = expr
        .strip_prefix("vec!")
        .unwrap_or(expr)
        .strip_prefix('[')?
        .strip_suffix(']')?;
    split_top(inner)
        .into_iter()
        .map(|e| match resolve(e, code, at, 0)?.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
        .collect()
}

/// The variables (name, value) of a request's `env`: `vec![EnvVariable::new(name, value), …]`
/// in Rust, `[{"name": …, "value": …}, …]` in JSON (`json`). Each name must be a literal the
/// guard can find, since the fuse decides on names; a value it cannot find is kept as written.
/// `None` when the list is not one the guard can read.
fn resolve_env(expr: &str, code: &str, at: usize, json: bool) -> Option<Vec<(String, String)>> {
    let expr = unwrapped(expr);
    if expr == "Vec::new()" {
        return Some(Vec::new());
    }
    let inner = expr
        .strip_prefix("vec!")
        .unwrap_or(expr)
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let one = |e: &str| match resolve(e, code, at, 0)?.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    };
    split_top(inner)
        .into_iter()
        .map(|e| {
            let (name, value) = if json {
                let object = e.strip_prefix('{')?.strip_suffix('}')?;
                (
                    field(object, "name", true)?,
                    field(object, "value", true).unwrap_or_default(),
                )
            } else {
                let pair = unwrapped(e)
                    .strip_prefix("EnvVariable::new(")?
                    .strip_suffix(')')?;
                match split_top(pair).as_slice() {
                    [name, value] => (*name, *value),
                    _ => return None,
                }
            };
            Some((one(name)?, one(value).unwrap_or_else(|| value.to_string())))
        })
        .collect()
}

/// The values bound to `name` by `let`, `let mut`, `const` or `static` in `code` (`None`: a
/// statement longer than the guard reads).
fn bindings<'a>(code: &'a str, name: &str) -> Vec<Option<&'a str>> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    for keyword in ["let ", "let mut ", "const ", "static "] {
        let binding = format!("{keyword}{name}");
        for (at, m) in code.match_indices(&binding) {
            let after = at + m.len();
            if (at > 0 && is_ident_byte(b[at - 1]))
                || b.get(after).is_some_and(|&c| is_ident_byte(c))
            {
                continue;
            }
            let rest = &code[after..];
            let Some(eq) = rest.find('=') else {
                continue;
            };
            if rest[..eq].contains(';') || rest[eq + 1..].starts_with('=') {
                continue;
            }
            let from = after + eq + 1;
            out.push(
                statement_end(b, from)
                    .map(|end| code[from..end].trim().trim_end_matches(';').trim()),
            );
        }
    }
    out
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn is_ident(s: &str) -> bool {
    s.bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && s.bytes().all(is_ident_byte)
}

/// The index after the `;` that ends the statement going on at `from` (brackets and strings
/// skipped), if it is within [`REQUEST_SCAN_BYTES`].
fn statement_end(b: &[u8], from: usize) -> Option<usize> {
    let cap = from.saturating_add(REQUEST_SCAN_BYTES).min(b.len());
    let mut depth = 0usize;
    let mut i = from;
    while i < cap {
        match b[i] {
            b'"' => i = string_end(b, i),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// When `name` is a parameter of the `fn` the request at `code[at]` sits in (the nearest `fn`
/// before it), that argument at each of the helper's calls, with where the call is (`None`:
/// a call longer than the guard reads).
fn helper_arguments<'a>(
    code: &'a str,
    at: usize,
    name: &str,
) -> Option<Vec<(usize, Option<&'a str>)>> {
    let b = code.as_bytes();
    let def = code[..at]
        .match_indices("fn ")
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || !is_ident_byte(b[i - 1]))
        .last()?;
    let helper: String = code[def + 3..]
        .bytes()
        .take_while(|&c| is_ident_byte(c))
        .map(char::from)
        .collect();
    let open = def + 3 + helper.len();
    if helper.is_empty() || b.get(open) != Some(&b'(') {
        return None;
    }
    let params = &code[open + 1..closing(b, open + 1)?.saturating_sub(1).max(open + 1)];
    let index = split_top(params).iter().position(|p| {
        let pattern = p.split(':').next().unwrap_or("").trim();
        pattern.strip_prefix("mut ").unwrap_or(pattern).trim() == name
    })?;
    let call = format!("{helper}(");
    Some(
        code.match_indices(&call)
            .map(|(i, _)| i)
            .filter(|&i| i != def + 3 && (i == 0 || !is_ident_byte(b[i - 1])))
            .filter_map(|i| {
                let from = i + call.len();
                let Some(close) = closing(b, from) else {
                    return Some((i, None));
                };
                let args = &code[from..close.saturating_sub(1).max(from)];
                split_top(args).get(index).map(|a| (i, Some(*a)))
            })
            .collect(),
    )
}

/// Byte spans of the terminal requests in `code`, with how each is written: a Rust call or
/// struct with its brackets (and a builder chain after it, `.args(..)`), or the JSON object
/// around `"do": "terminal"` or `"terminal/create"`. `Err(at)`: the request at `at` runs past
/// the bounds the guard reads within.
fn terminal_request_spans(code: &str) -> Vec<Result<(usize, usize, Form), usize>> {
    let b = code.as_bytes();
    let mut spans = Vec::new();
    for &(call, form) in TERMINAL_CALLS {
        for (at, _) in code.match_indices(call) {
            let mut end = closing(b, at + call.len());
            // `.args(vec![..])`, `.env(..)`: the rest of the request.
            while let Some(e) = end {
                let rest = &code[e..];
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
                end = closing(b, e + (rest.len() - chain.len()) + open + 1);
            }
            spans.push(end.map(|end| (at, end, form)).ok_or(at));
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
        // `"terminal/create"` is the inside of a string: its object goes on after the quote.
        let after =
            at + m.len() + usize::from(b.get(at + m.len()) == Some(&b'"') && m != "\"terminal\"");
        spans.push(match (opening(b, at), closing(b, after)) {
            (Some(start), Some(end)) => Ok((start, end, Form::Json)),
            _ => Err(at),
        });
    }
    spans
}

/// How far the guard reads for one terminal request or statement: past it, the text fails.
const REQUEST_SCAN_BYTES: usize = 4000;

/// How far back the guard looks for the start of a JSON request.
const REQUEST_LOOKBACK_BYTES: usize = 2000;

/// The index just after the bracket that closes the one open at `from` (strings skipped), if
/// it is within [`REQUEST_SCAN_BYTES`].
fn closing(b: &[u8], from: usize) -> Option<usize> {
    closing_within(b, from, REQUEST_SCAN_BYTES)
}

/// Like [`closing`], within `max_bytes` bytes after `from`.
fn closing_within(b: &[u8], from: usize, max_bytes: usize) -> Option<usize> {
    let cap = from.saturating_add(max_bytes).min(b.len());
    let mut depth = 0usize;
    let mut i = from;
    while i < cap {
        match b[i] {
            b'"' => i = string_end(b, i),
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
            b'\'' if b.get(i + 1) == Some(&b'\\') && b.get(i + 3) == Some(&b'\'') => i += 3,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return Some(i + 1);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The index of the bracket open around `at`, if it is within [`REQUEST_LOOKBACK_BYTES`].
fn opening(b: &[u8], at: usize) -> Option<usize> {
    let floor = at.saturating_sub(REQUEST_LOOKBACK_BYTES);
    let mut depth = 0usize;
    let mut i = at;
    while i > floor {
        i -= 1;
        match b[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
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

/// The violations of every file [`walk`] finds under `crates`, each prefixed with its path.
fn scan(crates: &Path) -> Vec<String> {
    let (tests, src) = walk(crates);
    let mut bad = Vec::new();
    for (files, is_test) in [(tests, true), (src, false)] {
        for f in files {
            let rel = f.strip_prefix(crates).unwrap_or(&f).to_path_buf();
            let text = match std::fs::read_to_string(&f) {
                Ok(text) => text,
                Err(e) => {
                    bad.push(format!(
                        "{}: not UTF-8 text the guard can read ({e}), so it is not checked",
                        rel.display()
                    ));
                    continue;
                }
            };
            for v in violations(&rel, &text, is_test) {
                bad.push(format!("{}: {v}", rel.display()));
            }
        }
    }
    bad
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
    let bad = scan(&crates);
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
        // Wrapped package runners and inline interpreters (review I1).
        r#"json!([{"do": "terminal", "id": "t", "command": "env npx @anthropic-ai/claude-code"}])"#,
        r#"CreateTerminalRequest::new("s", "nohup node -e \"spawnSync('codex',[])\"")"#,
        // `open` (LaunchServices) and `git -c` / `ssh` launchers (review m4).
        r#"CreateTerminalRequest::new("s", "open -a Terminal")"#,
        r#"json!([{"do": "terminal", "id": "t", "command": "git -c alias.x='!claude' x"}])"#,
    ] {
        assert!(!t("core/x/tests/x.rs", planted).is_empty(), "{planted}");
    }
    // A recorded `terminal/create` in a JSON fixture.
    let recorded = r#"{"jsonrpc":"2.0","id":3,"method":"terminal/create","params":{"sessionId":"s","command":"claude","args":["--version"]}}"#;
    assert!(!t("core/x/tests/fixtures/run.jsonl", recorded).is_empty());
    // Examples and benches are scanned as tests.
    let step = r#"json!([{"do": "terminal", "id": "t", "command": "claude"}])"#;
    assert!(!t("core/x/examples/x.rs", step).is_empty());
    // Only the fuse's own test may, and only with the literals it is allowed (Fix 1, M5).
    let allowed = r#"CreateTerminalRequest::new("s", "claude --version")"#;
    assert!(t("core/acp/tests/terminal_fuse.rs", allowed).is_empty());
    assert!(!t("core/acp/tests/terminal_fuse.rs.bak/x.rs", allowed).is_empty());
    assert!(!t("core/acp/tests/terminal_fuse.rs", step).is_empty());
}

#[test]
fn a_harmless_terminal_request_or_an_agent_name_elsewhere_is_not_flagged() {
    let t = |text| plant("core/x/tests/x.rs", text, true);
    assert!(
        t(r#"json!([{"do": "terminal", "id": "t", "command": "pwd", "echo": true}])"#).is_empty()
    );
    // The request is read as the fuse reads it: an argv request's arguments are data.
    assert!(
        t(r#"json!([{"do": "terminal", "id": "t", "command": "echo", "args": ["claude"]}])"#)
            .is_empty()
    );
    assert!(t(r#"CreateTerminalRequest::new("s", "echo 'claude'")"#).is_empty());
    // "claude" outside a terminal request is another matter (the agent id of a spec).
    assert!(t(r#"let spec = registry.get("claude"); panel_view: "terminal".into()"#).is_empty());
}

/// Fix 3: the guard makes the fuse's allowlist decision, so a request off the allowlist is
/// caught whatever it runs, and so is one whose command it cannot read as a literal.
#[test]
fn a_terminal_request_off_the_allowlist_or_unreadable_is_caught() {
    let t = |text| plant("core/x/tests/x.rs", text, true);
    for planted in [
        r#"json!([{"do": "terminal", "id": "t", "command": "cat x"}])"#,
        r#"json!([{"do": "terminal", "id": "t", "command": "sh", "args": ["-c", "true"]}])"#,
        r#"CreateTerminalRequest::new("s", "env echo hi")"#,
        r#"CreateTerminalRequest::new("s", "echo hi > out")"#,
        r#"Step::Terminal { id: "t".into(), command: "ls".into(), args: vec![] }"#,
        // The request's environment, read as the fuse reads it (review m2).
        r#"CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new("BASH_ENV", "/x")])"#,
        r#"CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new("GREETING", "hi"), EnvVariable::new("PATH", "/bin")])"#,
        r#"CreateTerminalRequest::new("s", "echo hi").env(vars)"#,
        r#"CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new(name, "x")])"#,
        r#"{"method":"terminal/create","params":{"sessionId":"s","command":"echo","args":["hi"],"env":[{"name":"BASH_ENV","value":"/x"}]}}"#,
        r#"{"method":"terminal/create","params":{"command":"echo hi","env":[{"value":"/x"}]}}"#,
        // The grammar (fix 4): `&`, `$!`, a variable off the list, `$[…]`.
        r#"json!([{"do": "terminal", "id": "t", "command": "sleep 30 & echo $!"}])"#,
        r#"CreateTerminalRequest::new("s", "echo $PATH")"#,
        r#"CreateTerminalRequest::new("s", "/bin/sh").args(vec!["-c".into(), "echo $[x]".into()])"#,
        // Not readable as a literal: write the command as one.
        r#"json!([{"do": "terminal", "id": "t", "command": format!("echo {}", x)}])"#,
        r#"CreateTerminalRequest::new("s", cmd)"#,
        "let c = make();\nsteps(json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": c}]))",
        r#"CreateTerminalRequest::new("s", "/bin/sh").args(script)"#,
        "let term = |c| json!({\"do\": \"terminal\", \"id\": \"t\", \"command\": c});\nterm(\"claude\")",
    ] {
        assert!(!t(planted).is_empty(), "{planted}");
    }
    for harmless in [
        r#"json!([{"do": "terminal", "id": "t", "command": "echo", "args": ["hello from the shell"]}])"#,
        r#"CreateTerminalRequest::new("s", "/bin/sh").args(vec!["-c".into(), "echo out; exit 3".into()])"#,
        r#"CreateTerminalRequest::new("s", "/nonexistent/tool").args(vec!["x".into()])"#,
        r#"json!([{"do": "terminal", "id": "t", "command": "pwd", "cwd": out, "echo": true}])"#,
        "let nested = \"sh -c 'echo started; sleep 30'; :\";\nsteps(json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": nested}]))",
        "const RUN: &str = \"sh -c 'echo started; sleep 30'; :\";\nsteps(json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": RUN}]))",
        r#"CreateTerminalRequest::new("s", "echo $GREETING").env(vec![EnvVariable::new("GREETING", "hi")])"#,
        r#"CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new("GREETING", value)])"#,
        r#"{"method":"terminal/create","params":{"command":"echo $GREETING","env":[{"name":"GREETING","value":"hi"}]}}"#,
        // A helper's parameter, read at each of its calls.
        "fn term(c: &str) -> CreateTerminalRequest { CreateTerminalRequest::new(\"s\", c) }\nlet a = term(\"pwd\");\nlet b = term(\"echo hi\");",
    ] {
        assert!(t(harmless).is_empty(), "{harmless}: {:?}", t(harmless));
    }
    let helper = t(
        "fn term(c: &str) -> CreateTerminalRequest { CreateTerminalRequest::new(\"s\", c) }\nlet a = term(\"pwd\");\nlet b = term(\"cat x\");",
    );
    assert!(helper.iter().any(|v| v.contains("\"cat x\"")), "{helper:?}");
    let env = t(
        r#"CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new("BASH_ENV", "/x")])"#,
    );
    assert!(
        env.iter().any(|v| v.contains("it sets `BASH_ENV`")),
        "{env:?}"
    );
}

/// A test text the guard cannot read is a failure naming the file (review m5), not an empty
/// file: a JSON fixture with a byte that is not UTF-8 could hold a request.
#[test]
fn a_test_text_that_is_not_utf8_fails_naming_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = dir.path().join("core/x/tests/fixtures");
    std::fs::create_dir_all(&fixtures).unwrap();
    std::fs::write(
        fixtures.join("bad.json"),
        b"[{\"do\": \"terminal\", \"id\": \"t\", \"command\": \"claude\"}] \xff",
    )
    .unwrap();
    std::fs::write(fixtures.join("good.json"), b"[]").unwrap();
    let bad = scan(dir.path());
    assert!(
        bad.len() == 1
            && bad[0].contains("core/x/tests/fixtures/bad.json")
            && bad[0].contains("not UTF-8"),
        "{bad:?}"
    );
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

/// Fix 1 (review M3, M4, M5): `#[cfg(test)]` modules in `src`, a command held in a variable
/// or passed to a helper, and the fuse test's exemption narrowed to its own literals.
#[test]
fn a_terminal_request_in_a_src_test_module_a_variable_or_a_helper_is_caught() {
    let in_src = |text| plant("core/x/src/lib.rs", text, false);
    let module = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let s = json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": \"claude\"}]);\n    }\n}\n";
    assert!(!in_src(module).is_empty());
    // A terminal request in plain src code (the fake agent's own handling) is not a test.
    assert!(
        in_src("Step::Terminal { id, command, args, cwd, echo } => { run(\"claude\") }").is_empty()
    );
    let t = |text| plant("core/x/tests/x.rs", text, true);
    assert!(
        !t("let nested = \"x; claude\";\nsteps(json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": nested}]))")
            .is_empty()
    );
    assert!(
        !t("fn term(cmd: &str) -> Value {\n    json!({\"do\": \"terminal\", \"id\": \"t\", \"command\": cmd})\n}\nfn go() { run(term(\"claude --version\")); }")
            .is_empty()
    );
    // The same names elsewhere are not read.
    assert!(
        t("let nested = \"x; claude\";\nsteps(json!([{\"do\": \"terminal\", \"id\": \"t\", \"command\": \"pwd\"}]))")
            .is_empty()
    );
}

/// Fix 2 (review m2): a `#[cfg(test)]` module in `src` longer than 4000 bytes is still
/// scanned in full (no 4000-byte cap, bounded total).
#[test]
fn a_src_test_module_longer_than_4000_bytes_is_scanned_in_full() {
    let padding = "    fn pad() { let _ = 1; }\n".repeat(200);
    assert!(padding.len() > 4000);
    let module = format!(
        "#[cfg(test)]\nmod tests {{\n{padding}    fn late() {{\n        let s = json!([{{\"do\": \"terminal\", \"id\": \"t\", \"command\": \"claude\"}}]);\n    }}\n}}\n"
    );
    assert!(!plant("core/x/src/lib.rs", &module, false).is_empty());
}

/// A bound the guard reads within is never a silent skip (review I2): past it, the file fails,
/// named, whatever follows.
#[test]
fn a_text_past_the_guards_bounds_fails_naming_the_file() {
    let budget = |v: &[String]| {
        v.iter()
            .any(|v| v.contains("core/x/src/lib.rs") && v.contains("scan budget"))
    };
    let module = |pad: &str| format!("#[cfg(test)]\nmod tests {{\n{pad}    fn ok() {{}}\n}}\n");
    let pad = "    fn pad() { let _ = 1; }\n".repeat(40_000);
    assert!(pad.len() > 1_000_000);
    // One module longer than the budget, harmless: still a failure.
    assert!(budget(&plant("core/x/src/lib.rs", &module(&pad), false)));
    // Two modules that fit alone, but not together.
    let half = &pad[..600_000 - 600_000 % 28];
    let two = format!("{}{}", module(half), module(half));
    assert!(budget(&plant("core/x/src/lib.rs", &two, false)));
    // Within the budget: no failure.
    assert!(plant("core/x/src/lib.rs", &module(half), false).is_empty());

    let request = |v: &[String]| {
        v.iter()
            .any(|v| v.contains("core/x/tests/x.rs") && v.contains("longer than the guard reads"))
    };
    let t = |text: &str| plant("core/x/tests/x.rs", text, true);
    let filler = format!("\"pad\": \"{}\"", "x".repeat(5000));
    // Cut after its start: its command is past the cap.
    assert!(request(&t(&format!(
        r#"json!([{{"do": "terminal", {filler}, "command": "cat x"}}])"#
    ))));
    // Its start is too far before the `"do"`.
    assert!(request(&t(&format!(
        r#"json!([{{"command": "cat x", {filler}, "do": "terminal"}}])"#
    ))));
    assert!(request(&t(&format!(
        r#"{{"method": "terminal/create", {filler}, "params": {{"command": "cat x"}}}}"#
    ))));
    assert!(request(&t(&format!(
        r#"CreateTerminalRequest::new("s", "echo").args(vec![{}"cat".into()])"#,
        " ".repeat(5000)
    ))));
    // A long harmless request within the cap is read.
    let short = format!("\"pad\": \"{}\"", "x".repeat(1000));
    assert!(
        t(&format!(
            r#"json!([{{"do": "terminal", {short}, "command": "pwd"}}])"#
        ))
        .is_empty()
    );
}

#[test]
fn ids_session_ids_and_cwds_in_a_terminal_request_are_not_read_as_commands() {
    let t = |text| plant("core/x/tests/x.rs", text, true);
    assert!(
        t(r#"json!([{"do": "terminal", "id": "claude", "command": "pwd", "cwd": "/x/claude"}])"#)
            .is_empty()
    );
    assert!(t(r#"CreateTerminalRequest::new("claude", "echo hi")"#).is_empty());
    assert!(t(r#"Step::Terminal { id: "codex".into(), command: "pwd".into(), cwd: Some("/x/codex".into()) }"#).is_empty());
    // The command itself still is.
    assert!(!t(r#"CreateTerminalRequest::new("claude", "codex")"#).is_empty());
}

#[test]
fn the_fuse_test_may_name_only_its_own_literals_and_never_a_real_path() {
    let fuse = |text| plant("core/acp/tests/terminal_fuse.rs", text, true);
    assert!(fuse(r#"CreateTerminalRequest::new("s", "sh -c 'x; claude'")"#).is_empty());
    assert!(
        fuse(
            r#"CreateTerminalRequest::new("s", "sh").args(vec!["-c".into(), "x; claude".into()])"#
        )
        .is_empty()
    );
    assert!(!fuse(r#"CreateTerminalRequest::new("s", "/opt/homebrew/bin/claude")"#).is_empty());
    assert!(!fuse(r#"CreateTerminalRequest::new("s", "codex")"#).is_empty());
    // A marker path is relative to the temp root; an absolute one is a real binary.
    assert!(
        fuse("let c = root.join(\"bin/claude\");\nCreateTerminalRequest::new(\"s\", c)").is_empty()
    );
    assert!(
        !fuse(
            "let c = PathBuf::from(\"/usr/local/bin/codex\");\nCreateTerminalRequest::new(\"s\", c)"
        )
        .is_empty()
    );
    // Its requests off the allowlist are named one by one too; another one is caught.
    assert!(fuse(r#"CreateTerminalRequest::new("s", "env helper")"#).is_empty());
    assert!(!fuse(r#"CreateTerminalRequest::new("s", "env other")"#).is_empty());
    // A command built at run time there is a marker's path.
    assert!(
        fuse("CreateTerminalRequest::new(\"s\", format!(\"'{}' --version\", claude.display()))")
            .is_empty()
    );
    // live.rs, the opt-in real-agent file, is outside the terminal rule.
    assert!(
        plant(
            "core/agent_host/tests/live.rs",
            r#"CreateTerminalRequest::new("s", "claude")"#,
            true
        )
        .is_empty()
    );
}

#[test]
fn the_lift_test_may_lift_and_a_lookalike_may_not() {
    let call = "nv_agents::allow_real_agents_for_live_tests();";
    assert!(plant("core/agent_host/tests/fuse_lift.rs", call, true).is_empty());
    assert!(!plant("core/agent_host/tests/fuse_lift.rs.bak/x.rs", call, true).is_empty());
    assert!(!plant("core/other/tests/fuse_lift.rs", call, true).is_empty());
    // `fuse_lift.rs` may only query the fuse, never spawn a process or start a session.
    assert!(
        !plant(
            "core/agent_host/tests/fuse_lift.rs",
            "std::process::Command::new(\"true\");",
            true
        )
        .is_empty()
    );
    assert!(
        !plant(
            "core/agent_host/tests/fuse_lift.rs",
            "let _ = AgentSession::start();",
            true
        )
        .is_empty()
    );
}

/// The lift turns both fuses off for the process (review I3): the file that lifts holds one
/// test, and that test calls only the fuse's queries, the lift and the re-arm.
#[test]
fn the_lift_test_is_one_test_that_calls_only_the_fuse() {
    const REAL: &str = include_str!("../../agent_host/tests/fuse_lift.rs");
    let lift = |text: &str| plant("core/agent_host/tests/fuse_lift.rs", text, true);
    let flagged = |text: &str, what: &str| {
        let v = lift(text);
        assert!(v.iter().any(|v| v.contains(what)), "{text:?} -> {v:?}");
    };
    assert!(lift(REAL).is_empty(), "{:?}", lift(REAL));
    // A second test runs while the first has lifted.
    flagged(
        &format!("{REAL}\n#[test]\nfn other() {{}}\n"),
        "more than one test",
    );
    flagged(
        "#[test] fn a() {}\n#[test]\nfn b() {}",
        "more than one test",
    );
    // However the attribute is spaced (review m4): Rust reads them all as `#[test]`.
    for attribute in [
        "#[ test ]",
        "#[test ]",
        "#[ test]",
        "# [test]",
        "#\t[\ttest\t]",
        "#[\ntest\n]",
        "#[ tokio :: test ]",
        "#[gpui :: test( iterations = 2 )]",
        "#[ ::core::prelude::v1::test ]",
    ] {
        flagged(
            &format!("{REAL}\n{attribute}\nfn other() {{}}\n"),
            "more than one test",
        );
    }
    // Not a test: an inner attribute, a `#[testing]`, a test-like word inside a path.
    for other in ["#![test]", "#[testing]", "#[cfg(test)]", "#[my_test]"] {
        let v = lift(&format!("{REAL}\n{other}\nconst X: u8 = 0;\n"));
        assert!(
            !v.iter().any(|v| v.contains("more than one test")),
            "{other}: {v:?}"
        );
    }
    // The review's second tests (G, H, I), each next to the real one.
    for other in [
        r#"#[test] fn other() { nv_agents::probe_version(Path::new("claude"), Duration::from_secs(1)); }"#,
        r#"fn other() { use std::process::Command as C; C::new("claude"); }"#,
        r#"fn other(c: String) { nv_acp::Terminals::new().create(&CreateTerminalRequest::new("s", c), &dir); }"#,
    ] {
        assert!(!lift(&format!("{REAL}\n{other}\n")).is_empty(), "{other}");
    }
    for (text, what) in [
        ("nv_agents::probe_version(p);", "`nv_agents::probe_version`"),
        ("C::new(\"claude\");", "`C::new`"),
        ("refused().unwrap();", "`.unwrap`"),
        ("println!(\"x\");", "`println!`"),
        ("let v = vec![1];", "`vec!`"),
        (
            "(nv_agents::probe_version)(p);",
            "a call the guard cannot name",
        ),
        ("let f = nv_agents::probe_version; f(p);", "`f`"),
        ("include!(\"other.rs\");", "`include!`"),
        ("mod m { }", "`mod `"),
        ("use std::process::Command;", "`use `"),
        ("extern crate nv_acp as nv_agents;", "`extern crate`"),
        ("macro_rules! m { () => {} }", "`macro_rules!`"),
    ] {
        flagged(text, what);
    }
    // Its own closures and the fuse's calls are fine.
    assert!(lift("let q = || nv_agents::refuses_real_agent(std::path::Path::new(\"claude\")); assert!(q());").is_empty());
    // Any other file that lifts holds one test at most too (and is flagged for lifting).
    let other = plant(
        "core/x/tests/x.rs",
        "#[test] fn a() { nv_agents::allow_real_agents_for_live_tests(); }\n#[test] fn b() {}",
        true,
    );
    assert!(
        other.iter().any(|v| v.contains("more than one test")),
        "{other:?}"
    );
}

/// `live.rs` lifts the fuse for its own process when asked: every test in it is `#[ignore]`, so
/// none runs with the rest.
#[test]
fn every_test_in_live_rs_is_ignored() {
    let live = |text: &str| plant("core/agent_host/tests/live.rs", text, true);
    assert!(live(include_str!("../../agent_host/tests/live.rs")).is_empty());
    assert!(live("#[test]\n#[ignore = \"live\"]\nfn a() {}").is_empty());
    let v = live("#[test]\n#[ignore = \"live\"]\nfn a() {}\n#[test]\nfn b() {}");
    assert!(v.iter().any(|v| v.contains("not `#[ignore]`")), "{v:?}");
    let v = live("#[ignore]\n#[test]\nfn a() {}\n#[test]\n// #[ignore]\nfn b() {}");
    assert!(v.iter().any(|v| v.contains("not `#[ignore]`")), "{v:?}");
}

#[test]
fn a_planted_post_construction_env_or_env_clear_is_caught() {
    let t = |text| plant("core/x/tests/x.rs", text, true);
    for planted in [
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env = vec![EnvVariable::new("BASH_ENV", "/x")];"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env.push(EnvVariable::new("BASH_ENV", "/x"));"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo $GREETING"); r.env.push(EnvVariable::new("PATH", "/tmp"));"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi").args(vec!["a".into()]); r.env.push(EnvVariable::new("PATH", "/tmp"));"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env = vars;"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env.push(v);"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env.extend(vec![EnvVariable::new("BASH_ENV", "/x")]);"#,
        r#"std::process::Command::new("/bin/sh").env_clear();"#,
    ] {
        assert!(!t(planted).is_empty(), "{planted}");
    }
    for harmless in [
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env = vec![EnvVariable::new("GREETING", "hi")];"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); r.env.push(EnvVariable::new("GREETING", "hi"));"#,
        r#"let mut r = CreateTerminalRequest::new("s", "echo hi"); let other = 1; other_env(r);"#,
        r#"let mut a = 1; let mut b = 2; a.env_other = 2; b = 3;"#,
    ] {
        assert!(t(harmless).is_empty(), "{harmless}: {:?}", t(harmless));
    }
    assert!(
        plant(
            "core/x/src/terminals.rs",
            "let mut cmd = Command::new(\"/bin/sh\"); cmd.env_clear().envs(env);",
            false,
        )
        .is_empty(),
        "src non-test confined spawn is allowed"
    );
    assert!(
        !plant(
            "core/x/src/lib.rs",
            r#"#[cfg(test)]
mod t { #[test] fn x() { Command::new("sh").env_clear(); } }"#,
            false,
        )
        .is_empty(),
        "cfg(test) module env_clear is caught"
    );
}
