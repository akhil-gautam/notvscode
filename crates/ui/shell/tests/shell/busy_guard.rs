//! FW-GUARD: no update from a task may panic or be dropped because the app is busy.
//!
//! AppKit runs the main queue inside nested run loops (an activation, a window animation, a
//! sheet) while gpui is updating the app, so a task or timer can resume while the app is
//! borrowed. Then `WeakEntity::update` / `Entity::update` / `read_with` / `AsyncApp::update`
//! (and the other `AsyncApp` calls that borrow the app) panic ("RefCell already borrowed"),
//! and `update_in` / `WindowHandle::update` fail and their work is lost. Inside an `async`
//! body those go through the busy helpers (`nv_widgets::busy::*`, the shell's
//! `update_workbench*`), which wait the busy app out.
//!
//! This scans every `crates/ui/*/src` file for those calls in what runs as a task or with an
//! async context: async blocks and closures (`move` or not, braced or a bare expression, with
//! or without a return type), `async fn` bodies, and any `fn` that takes an `AsyncApp` or
//! `AsyncWindowContext`. Calls are matched across whitespace and line breaks and with a
//! turbofish. The arguments of a busy helper are not scanned (they run with the app free), but
//! an async body inside them is, on its own. A justified exception goes in
//! `busy_guard_allow.txt` (file, the trimmed source line, why); an entry that no longer
//! matches anything fails too, so the list stays true.
use std::path::{Path, PathBuf};

/// The helpers whose arguments run with the app free (or are not run at all).
const SAFE: &[&str] = &[
    "update_workbench_app",
    "update_window_workbench",
    "update_workbench",
    "update_app_when_free",
    "update_through_a_window_when_free",
    "try_update_app",
    "update_when_free",
    "update_window_when_free",
    "try_update_window",
    "try_update",
    // nv_agent_panel's own, over update_app_when_free.
    "update_panel",
];

/// Methods of the task's own context (`cx.<name>(…)`, `AsyncApp` and `AsyncWindowContext` in
/// the pinned gpui) that borrow the app: they panic while it is busy (`borrow`/`borrow_mut`)
/// or fail and lose their work (`try_borrow_mut`).
const CX_METHODS: &[&str] = &[
    // `AppContext` for both: borrow (panic).
    "new",
    "reserve_entity",
    "insert_entity",
    "update_entity",
    "read_entity",
    "read_window",
    "read_global",
    // `AppContext::as_mut`: borrow_mut (panic).
    "as_mut",
    // `AppContext` for both: try_borrow (dropped).
    "update_window",
    "with_window",
    // `AsyncApp`: borrow (panic). `update` is also `AsyncWindowContext::update` (dropped).
    "update",
    "refresh",
    "subscribe",
    "open_window",
    "has_global",
    "try_read_global",
    "read_default_global",
    "update_global",
    // `AsyncApp::on_drop`: its deferred `entity.update(&mut cx, …)` panics when dropped busy.
    "on_drop",
    // `AsyncWindowContext` and its `VisualContext`: try_borrow (dropped).
    "update_root",
    "on_next_frame",
    "prompt",
    "new_window_entity",
    "update_window_entity",
    "replace_root_view",
    "focus",
];

/// Methods of entities and window handles whose first argument is the task's context
/// (`this.update(cx, …)`): generic over `AppContext`, so they borrow through it.
const HANDLE_METHODS: &[&str] = &[
    "update",
    "update_in",
    "read_with",
    "root",
    "entity",
    "write",
];

/// The source with comments, string and char literals blanked (offsets kept).
fn strip(src: &str) -> Vec<u8> {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let n = b.len();
    let mut i = 0;
    while i < n {
        if b[i..].starts_with(b"//") {
            let j = b[i..].iter().position(|&c| c == b'\n').map_or(n, |p| i + p);
            blank(&mut out, i, j);
            i = j;
        } else if b[i..].starts_with(b"/*") {
            let j = src[i + 2..].find("*/").map_or(n, |p| i + 2 + p + 2);
            blank(&mut out, i, j);
            i = j;
        } else if b[i] == b'r' && (i == 0 || !is_ident(b[i - 1])) {
            // A raw string: r"…", r#"…"#.
            let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
            if b.get(i + 1 + hashes) == Some(&b'"') {
                let start = i + 2 + hashes;
                let end = format!("\"{}", "#".repeat(hashes));
                let j = src[start..].find(&end).map_or(n, |p| start + p);
                blank(&mut out, start, j);
                i = (j + end.len()).min(n);
            } else {
                i += 1;
            }
        } else if b[i] == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            blank(&mut out, i + 1, j.min(n));
            i = j + 1;
        } else if b[i] == b'\'' {
            // A char literal ('x', '\n', '\''), not a lifetime.
            let len = if b.get(i + 1) == Some(&b'\\') {
                b[i + 2..].iter().position(|&c| c == b'\'').map(|p| p + 3)
            } else {
                let c = src[i + 1..].chars().next().map_or(1, char::len_utf8);
                (b.get(i + 1 + c) == Some(&b'\'')).then_some(c + 2)
            };
            match len {
                Some(len) => {
                    blank(&mut out, i + 1, i + len - 1);
                    i += len;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn skip_ws(s: &[u8], mut k: usize) -> usize {
    while s.get(k).is_some_and(|c| c.is_ascii_whitespace()) {
        k += 1;
    }
    k
}

/// The identifier that starts at `k`, if any.
fn ident_at(s: &[u8], k: usize) -> Option<&[u8]> {
    let len = s[k.min(s.len())..]
        .iter()
        .take_while(|&&c| is_ident(c))
        .count();
    (len > 0 && !s[k].is_ascii_digit()).then(|| &s[k..k + len])
}

/// Whether `word` is at `k` as a whole identifier.
fn word_at(s: &[u8], k: usize, word: &str) -> bool {
    (k == 0 || !is_ident(s[k - 1])) && ident_at(s, k) == Some(word.as_bytes())
}

/// The index of the bracket that closes the one at `open`.
fn close_of(s: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (k, &ch) in s.iter().enumerate().skip(open) {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    s.len() - 1
}

/// Where an expression that starts at `k` ends (exclusive): at a `,` or `;` outside brackets,
/// or at the bracket that closes the one around it.
fn expression_end(s: &[u8], k: usize) -> usize {
    let mut depth = 0usize;
    for (j, &ch) in s.iter().enumerate().skip(k) {
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return j,
            b')' | b']' | b'}' => depth -= 1,
            b',' | b';' if depth == 0 => return j,
            _ => {}
        }
    }
    s.len()
}

/// After `(` or `<` at `k`: the index past the matching `>` of a `::<…>` turbofish (a `->`
/// inside is not a closer).
fn turbofish_end(s: &[u8], k: usize) -> usize {
    let mut depth = 0usize;
    let mut j = k;
    while j < s.len() {
        match s[j] {
            b'<' => depth += 1,
            b'>' if j > 0 && s[j - 1] == b'-' => {}
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    s.len()
}

/// If a call's argument list follows the name that ends at `k` (after optional whitespace
/// and an optional `::<…>`), the index of its `(`.
fn call_paren(s: &[u8], k: usize) -> Option<usize> {
    let mut j = skip_ws(s, k);
    if s[j..].starts_with(b"::") {
        j = skip_ws(s, j + 2);
        if s.get(j) != Some(&b'<') {
            return None;
        }
        j = skip_ws(s, turbofish_end(s, j));
    }
    (s.get(j) == Some(&b'(')).then_some(j)
}

/// A body that runs as a task, or with an async context: `start..=end` is what is scanned
/// (its brackets included), and `names` the identifiers its parameters bind (the context is
/// one of them, whatever it is called).
struct Scope {
    start: usize,
    end: usize,
    names: Vec<String>,
}

/// The identifiers a parameter list binds: each parameter's pattern, before its `: Type`
/// (`mut`, `ref` and `_` left out).
fn bound_names(params: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut in_type = false;
    let mut k = 0;
    while k < params.len() {
        match params[k] {
            b'(' | b'[' | b'{' | b'<' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'>' if k > 0 && params[k - 1] != b'-' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => in_type = false,
            b':' if depth == 0
                && params.get(k + 1) != Some(&b':')
                && (k == 0 || params[k - 1] != b':') =>
            {
                in_type = true
            }
            _ => {}
        }
        if !in_type
            && (k == 0 || !is_ident(params[k - 1]))
            && let Some(id) = ident_at(params, k)
        {
            let id = std::str::from_utf8(id).unwrap();
            if !matches!(id, "mut" | "ref" | "_") {
                names.push(id.to_string());
            }
            k += id.len();
            continue;
        }
        k += 1;
    }
    names
}

/// The bodies that run as a task, or with an async context:
///
/// - every async block and closure (`async {`, `async move {`, `async |…|`, `async move |…|`,
///   with a `-> T` return type or none, braced or a bare expression);
/// - every `async fn` body;
/// - the body of any other `fn` whose signature takes an `AsyncApp` or `AsyncWindowContext`.
///
/// A scope's context names are what its parameters bind, what the scopes around it bind
/// (an async block uses the closure's `cx`), and `cx`.
fn scopes(s: &[u8]) -> Vec<Scope> {
    let mut found: Vec<Scope> = Vec::new();
    let mut push = |found: &mut Vec<Scope>, start: usize, end: usize, names: Vec<String>| {
        found.push(Scope { start, end, names });
    };
    for k in 0..s.len() {
        if word_at(s, k, "async") {
            let mut j = skip_ws(s, k + 5);
            if word_at(s, j, "fn") {
                if let Some(body) = fn_body(s, j) {
                    push(&mut found, body, close_of(s, body), fn_params(s, j, body));
                }
                continue;
            }
            if word_at(s, j, "move") {
                j = skip_ws(s, j + 4);
            }
            let mut names = Vec::new();
            if s.get(j) == Some(&b'|') {
                match s[j + 1..].iter().position(|&c| c == b'|') {
                    Some(q) => {
                        names = bound_names(&s[j + 1..j + 1 + q]);
                        j = skip_ws(s, j + 1 + q + 1)
                    }
                    None => continue,
                }
                if s[j..].starts_with(b"->") {
                    match s[j..].iter().position(|&c| c == b'{') {
                        Some(q) => j += q,
                        None => continue,
                    }
                }
            }
            if s.get(j) == Some(&b'{') {
                push(&mut found, j, close_of(s, j), names);
            } else if j > k + 5 {
                // A closure's bare expression.
                let end = expression_end(s, j).saturating_sub(1).max(j);
                push(&mut found, j, end, names);
            }
        } else if word_at(s, k, "fn")
            && !preceded_by_async(s, k)
            && let Some(body) = fn_body(s, k)
        {
            let signature = &s[k..body];
            let takes = |name: &str| {
                signature
                    .windows(name.len())
                    .enumerate()
                    .any(|(p, w)| w == name.as_bytes() && word_at(signature, p, name))
            };
            if takes("AsyncApp") || takes("AsyncWindowContext") {
                push(&mut found, body, close_of(s, body), fn_params(s, k, body));
            }
        }
    }
    // What the scopes around a scope bind is in it too.
    let outer: Vec<Vec<String>> = found
        .iter()
        .map(|inner| {
            found
                .iter()
                .filter(|o| o.start < inner.start && o.end >= inner.end)
                .flat_map(|o| o.names.iter().cloned())
                .collect()
        })
        .collect();
    for (scope, outer) in found.iter_mut().zip(outer) {
        scope.names.extend(outer);
        scope.names.push("cx".into());
        scope.names.sort();
        scope.names.dedup();
    }
    found
}

/// The names the parameters of the `fn` at `k` (body at `body`) bind.
fn fn_params(s: &[u8], k: usize, body: usize) -> Vec<String> {
    let Some(open) = s[k..body].iter().position(|&c| c == b'(').map(|p| k + p) else {
        return Vec::new();
    };
    let close = close_of(s, open);
    bound_names(&s[open + 1..close])
}

fn preceded_by_async(s: &[u8], k: usize) -> bool {
    let mut j = k;
    while j > 0 && s[j - 1].is_ascii_whitespace() {
        j -= 1;
    }
    j >= 5 && word_at(s, j - 5, "async")
}

/// The `{` of the body of the `fn` at `k`, or `None` for a declaration without one.
fn fn_body(s: &[u8], k: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, &ch) in s.iter().enumerate().skip(k) {
        match ch {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'{' if depth == 0 => return Some(j),
            b';' if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The argument lists of the busy helpers' calls: `(call start, open paren, close paren)`.
fn helper_args(s: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for name in SAFE {
        for k in 0..s.len() {
            if word_at(s, k, name)
                && let Some(open) = call_paren(s, k + name.len())
            {
                out.push((k, open, close_of(s, open)));
            }
        }
    }
    out
}

/// Whether the argument list that opens at `open` starts with the task's context (one of
/// `names`): `cx`, `&cx`, `&mut cx`, `&*cx`, `&mut *cx`.
fn first_arg_is_cx(s: &[u8], open: usize, names: &[String]) -> bool {
    let mut j = skip_ws(s, open + 1);
    if s.get(j) == Some(&b'&') {
        j = skip_ws(s, j + 1);
        if word_at(s, j, "mut") {
            j = skip_ws(s, j + 3);
        }
    }
    if s.get(j) == Some(&b'*') {
        j = skip_ws(s, j + 1);
    }
    let Some(name) = ident_at(s, j).filter(|_| j == 0 || !is_ident(s[j - 1])) else {
        return false;
    };
    names.iter().any(|n| n.as_bytes() == name)
        && matches!(s.get(skip_ws(s, j + name.len())), Some(b',' | b')'))
}

/// The calls in `body` (blanked outside what the scope itself runs) that borrow the app
/// through the task's context (named one of `names`): the offset of each method name.
fn forbidden_calls(body: &[u8], names: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    for dot in 0..body.len() {
        if body[dot] != b'.' || body.get(dot + 1) == Some(&b'.') || dot > 0 && body[dot - 1] == b'.'
        {
            continue;
        }
        let name_at = skip_ws(body, dot + 1);
        let Some(name) = ident_at(body, name_at) else {
            continue;
        };
        let name = std::str::from_utf8(name).unwrap();
        let Some(open) = call_paren(body, name_at + name.len()) else {
            continue;
        };
        // The receiver: the identifier just before the dot.
        let mut r = dot;
        while r > 0 && body[r - 1].is_ascii_whitespace() {
            r -= 1;
        }
        let mut q = r;
        while q > 0 && is_ident(body[q - 1]) {
            q -= 1;
        }
        let receiver_is_cx = q < r
            && (q == 0 || body[q - 1] != b'.')
            && names.iter().any(|n| n.as_bytes() == &body[q..r]);
        if receiver_is_cx && CX_METHODS.contains(&name)
            || HANDLE_METHODS.contains(&name) && first_arg_is_cx(body, open, names)
        {
            out.push(name_at);
        }
    }
    out
}

/// Every app-borrowing call in a task body outside a busy helper: (line, trimmed line).
fn findings(src: &str) -> Vec<(usize, String)> {
    let s = strip(src);
    let lines: Vec<&str> = src.lines().collect();
    let scopes = scopes(&s);
    let helpers = helper_args(&s);
    // Blanks `from..to` of `body`, keeping line breaks.
    let blank = |body: &mut [u8], from: usize, to: usize| {
        for c in &mut body[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let mut out: Vec<(usize, String)> = Vec::new();
    for scope in &scopes {
        let (start, end) = (scope.start, scope.end);
        let mut body = s.clone();
        // Only this scope ...
        blank(&mut body, 0, start);
        let len = body.len();
        blank(&mut body, (end + 1).min(len), len);
        // ... without the arguments of the helpers called in it ...
        for &(call, open, close) in &helpers {
            if call >= start && call <= end {
                blank(&mut body, open, close + 1);
            }
        }
        // ... and without the scopes nested in it, which are scanned on their own.
        for inner in &scopes {
            if inner.start > start && inner.end <= end {
                blank(&mut body, inner.start, inner.end + 1);
            }
        }
        for at in forbidden_calls(&body, &scope.names) {
            let line = s[..at].iter().filter(|&&c| c == b'\n').count() + 1;
            if !out.iter().any(|(l, _)| *l == line) {
                out.push((line, lines[line - 1].trim().to_string()));
            }
        }
    }
    out.sort();
    out
}

fn ui_crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `file | trimmed line | why`, one per line; `#` starts a comment line.
fn allowlist() -> Vec<(String, String)> {
    include_str!("busy_guard_allow.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut parts = l.splitn(3, " | ");
            let file = parts.next().unwrap().to_string();
            let line = parts.next().expect("file | line | why").to_string();
            assert!(
                parts.next().is_some_and(|why| !why.trim().is_empty()),
                "an allowlist entry says why: {l}"
            );
            (file, line)
        })
        .collect()
}

#[test]
fn no_task_updates_the_app_without_the_busy_helpers() {
    let root = ui_crates();
    let mut files = Vec::new();
    for krate in std::fs::read_dir(&root).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.len() > 100, "the scan found the sources");
    let allowed = allowlist();
    // Each entry stands for exactly one finding: a second identical line needs its own.
    let mut used = vec![0usize; allowed.len()];
    let mut bad = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let src = std::fs::read_to_string(path).unwrap();
        for (line, text) in findings(&src) {
            let entries: Vec<usize> = allowed
                .iter()
                .enumerate()
                .filter(|(_, (f, l))| *f == rel && *l == text)
                .map(|(i, _)| i)
                .collect();
            match entries.iter().find(|&&i| used[i] == 0) {
                Some(&i) => used[i] += 1,
                None => bad.push(format!("crates/ui/{rel}:{line}: {text}")),
            }
        }
    }
    assert!(
        bad.is_empty(),
        "updates from a task that panic or are dropped while the app is busy; use \
         nv_widgets::busy (or the shell's update_workbench*), or allow them in \
         busy_guard_allow.txt with the reason:\n{}",
        bad.join("\n")
    );
    let stale: Vec<_> = allowed
        .iter()
        .zip(&used)
        .filter(|(_, used)| **used == 0)
        .map(|((f, l), _)| format!("{f} | {l}"))
        .collect();
    assert!(
        stale.is_empty(),
        "allowlist entries that match nothing:\n{}",
        stale.join("\n")
    );
}

#[test]
fn the_guard_finds_each_form_and_skips_the_helpers() {
    let src = r#"
fn f() {
    cx.spawn(async move |this, cx| {
        this.update(cx, |a, cx| a.go(cx)).ok();
        let x = view.read_with(cx, |v, _| v.x);
        cx.update(|cx| open(cx));
        this.update_in(cx, |wb, window, cx| wb.go(window, cx)).ok();
        update_workbench_app(&this, window, cx, |wb, cx| wb.update(cx, |_, _| ())).await;
        busy::update_app_when_free(cx, |cx| cx.update_global::<G, _>(|_, _| ())).await;
        // this.update(cx, |_, _| ()) in a comment
        let s = "this.update(cx, |_, _| ())";
        cx.background_spawn(async move { other_cx.update(|_| ()) });
    })
    .detach();
    this.update(cx, |_, _| ()); // not in a task
}
"#;
    let lines: Vec<usize> = findings(src).into_iter().map(|(l, _)| l).collect();
    assert_eq!(lines, [4, 5, 6, 7]);
}

/// The lines `findings` reports in `src`.
fn found(src: &str) -> Vec<usize> {
    findings(src).into_iter().map(|(l, _)| l).collect()
}

#[test]
fn the_guard_scans_an_async_fn_body() {
    let src = "
async fn later(this: WeakEntity<W>, cx: &mut AsyncApp) {
    timer.await;
    this.update(cx, |_, _| ()).ok();
}
";
    assert_eq!(found(src), [4]);
}

#[test]
fn the_guard_scans_a_sync_fn_that_takes_an_async_context() {
    let src = "
fn now(window: AnyWindowHandle, cx: &mut AsyncWindowContext) -> bool {
    cx.update_window(window, |_, _, _| ()).is_ok()
}
fn other(cx: &mut App) {
    cx.update_window(window, |_, _, _| ());
}
";
    assert_eq!(found(src), [3]);
}

#[test]
fn the_guard_scans_a_brace_less_async_closure() {
    let src = "
fn f() {
    cx.spawn(async move |this, cx| this.update(cx, |_, _| ()))
        .detach();
    cx.update(|_| ());
}
";
    assert_eq!(found(src), [3]);
}

#[test]
fn the_guard_scans_an_async_closure_with_a_return_type() {
    let src = "
fn f() {
    cx.spawn(async move |this, cx| -> anyhow::Result<()> {
        this.update(cx, |_, _| ())?;
        Ok(())
    })
    .detach();
}
";
    assert_eq!(found(src), [4]);
}

#[test]
fn the_guard_scans_async_bodies_without_move() {
    let src = "
fn f() {
    cx.spawn(async |cx| {
        cx.update(|_| ());
    })
    .detach();
    let task = async {
        view.read_with(cx, |_, _| ())
    };
}
";
    assert_eq!(found(src), [4, 8]);
}

#[test]
fn the_guard_finds_calls_split_over_lines_and_turbofish() {
    let src = "
fn f() {
    cx.spawn(async move |this, cx| {
        this.update(
            cx,
            |_, _| (),
        )
        .ok();
        cx . update_global :: < G , _ > (|_, _| ());
        cx.read_global::<G, _>(|_, _| ());
    })
    .detach();
}
";
    assert_eq!(found(src), [4, 9, 10]);
}

/// G2F1 M-10: the context is found by what the closure or fn binds, whatever its name.
#[test]
fn the_guard_finds_a_context_with_another_name() {
    let src = "
fn f() {
    cx.spawn(async move |this, acx| {
        acx.update(|_| ());
        this.update(acx, |_, _| ()).ok();
        async move { acx.refresh() }.await;
        update_workbench(&this, acx, |_, _, _| ()).await;
        other.update(|_| ());
    })
    .detach();
}
async fn later(handle: WeakEntity<W>, async_cx: &mut AsyncApp) {
    handle.read_with(&mut *async_cx, |_, _| ()).ok();
}
fn now(app: &mut AsyncWindowContext) {
    app.as_mut();
}
";
    assert_eq!(found(src), [4, 5, 6, 13, 16]);
}

#[test]
fn the_guard_finds_every_borrowing_async_context_call() {
    let calls = [
        "cx.has_global::<G>()",
        "cx.try_read_global::<G, _>(|_, _| ())",
        "cx.read_default_global::<G, _>(|_, _| ())",
        "cx.read_entity(&e, |_, _| ())",
        "cx.read_window(&w, |_, _| ())",
        "cx.update_window(w, |_, _, _| ())",
        "cx.with_window(id, |_, _| ())",
        "cx.update_root(|_, _, _| ())",
        "cx.on_next_frame(|_, _| ())",
        "cx.prompt(level, msg, None, &[], )",
        "cx.reserve_entity::<T>()",
        "cx.insert_entity(r, |_| T)",
        "cx.update_entity(&e, |_, _| ())",
        "cx.new(|_| T)",
        "cx.refresh()",
        "cx.subscribe(&e, |_, _, _| ())",
        "cx.open_window(opts, |_, _| v)",
        "cx.on_drop(&weak, |_, _| ())",
        "cx.new_window_entity(|_, _| T)",
        "cx.update_window_entity(&e, |_, _, _| ())",
        "cx.replace_root_view(|_, _| v)",
        "cx.focus(&view)",
        "cx.as_mut()",
        "handle.read_with(cx, |_, _| ())",
        "handle.root(cx)",
        "handle.entity(cx)",
        "handle.update_in(cx, |_, _, _| ())",
        "entity.write(cx, value)",
    ];
    for call in calls {
        let src =
            format!("fn f() {{\n    cx.spawn(async move |cx| {{\n        {call};\n    }});\n}}\n");
        assert_eq!(found(&src), [3], "{call}");
    }
}

/// Passes only because the helpers' arguments are masked: the same call is found outside
/// the helper and not inside it (where `cx` is the `&mut App` of a free app), while an async
/// body inside a helper's closure (which runs later, not in the helper) is scanned again.
#[test]
fn the_guard_masks_exactly_the_busy_helpers_arguments() {
    let src = "
fn f() {
    cx.spawn(async move |this, cx| {
        busy::update_app_when_free(cx, |cx| cx.read_entity(&e, |_, _| ())).await;
        update_workbench_app(&this, window, cx, |wb, cx| {
            wb.update(cx, |_, _| ());
            cx.spawn(async move |cx| cx.read_entity(&e, |_, _| ())).detach();
        })
        .await;
        cx.read_entity(&e, |_, _| ());
    })
    .detach();
}
";
    assert_eq!(found(src), [7, 10]);
}
