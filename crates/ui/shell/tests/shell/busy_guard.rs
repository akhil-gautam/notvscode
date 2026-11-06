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
//! This scans every `crates/ui/*/src` file for those calls inside an `async move` body,
//! outside the arguments of a busy helper. A justified exception goes in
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

/// The calls that need the app free, as they appear after `cx` or a receiver.
const FORBIDDEN: &[&str] = &[
    // `WeakEntity`/`Entity::update` and `read_with` with the task's context: panic.
    ".update(cx",
    ".update(&mut cx",
    ".update(&mut *cx",
    ".read_with(cx",
    ".read_with(&cx",
    ".read_with(&*cx",
    ".update_entity(",
    // `AsyncApp::update` and the other borrowing calls on the task's context: panic.
    "cx.update(",
    "cx.update_global(",
    "cx.read_global(",
    "cx.read_default_global(",
    "cx.new(",
    "cx.refresh(",
    "cx.subscribe(",
    "cx.open_window(",
    // `update_in` and `WindowHandle::update`: fail on a busy app, and the work is lost.
    ".update_in(",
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

/// The index of the bracket that closes the one at `open`.
fn close_of(s: &[u8], open: usize) -> usize {
    let (o, c) = (s[open], if s[open] == b'(' { b')' } else { b'}' });
    let mut depth = 0usize;
    for (k, &ch) in s.iter().enumerate().skip(open) {
        if ch == o {
            depth += 1;
        } else if ch == c {
            depth -= 1;
            if depth == 0 {
                return k;
            }
        }
    }
    s.len() - 1
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The `{` that opens each `async move` body (`async move {` or `async move |…| {`).
fn async_bodies(s: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(p) = find(s, b"async", i) {
        i = p + 5;
        if p > 0 && is_ident(s[p - 1]) || s.get(p + 5).is_some_and(|&c| is_ident(c)) {
            continue;
        }
        let mut k = skip_ws(s, p + 5);
        if !s[k..].starts_with(b"move") || s.get(k + 4).is_some_and(|&c| is_ident(c)) {
            continue;
        }
        k = skip_ws(s, k + 4);
        if s.get(k) == Some(&b'|') {
            match s[k + 1..].iter().position(|&c| c == b'|') {
                Some(q) => k = skip_ws(s, k + 1 + q + 1),
                None => continue,
            }
        }
        if s.get(k) == Some(&b'{') {
            found.push(k);
        }
    }
    found
}

fn skip_ws(s: &[u8], mut k: usize) -> usize {
    while s.get(k).is_some_and(|c| c.is_ascii_whitespace()) {
        k += 1;
    }
    k
}

fn find(s: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    (from..s.len().saturating_sub(needle.len() - 1)).find(|&k| s[k..].starts_with(needle))
}

/// Every forbidden call in an async body outside a busy helper: (line, trimmed line).
fn findings(src: &str) -> Vec<(usize, String)> {
    let s = strip(src);
    let lines: Vec<&str> = src.lines().collect();
    let mut out: Vec<(usize, String)> = Vec::new();
    for open in async_bodies(&s) {
        let close = close_of(&s, open);
        let mut body = s[open..=close].to_vec();
        // The helpers' arguments.
        for name in SAFE {
            let mut k = 0;
            while let Some(p) = find(&body, name.as_bytes(), k) {
                k = p + name.len();
                if p > 0 && is_ident(body[p - 1]) || body.get(k).is_some_and(|&c| is_ident(c)) {
                    continue;
                }
                let q = skip_ws(&body, k);
                if body.get(q) != Some(&b'(') {
                    continue;
                }
                let end = close_of(&body, q);
                for c in &mut body[q..=end] {
                    if *c != b'\n' {
                        *c = b' ';
                    }
                }
            }
        }
        // Nested async bodies are scanned on their own.
        for nested in async_bodies(&body).into_iter().filter(|&p| p > 0) {
            let end = close_of(&body, nested);
            for c in &mut body[nested..=end] {
                if *c != b'\n' {
                    *c = b' ';
                }
            }
        }
        for pattern in FORBIDDEN {
            let mut k = 0;
            while let Some(p) = find(&body, pattern.as_bytes(), k) {
                k = p + 1;
                // `cx.update(` and the like must be the task's own `cx`, not `foo_cx.`.
                if pattern.starts_with("cx.") && p > 0 && is_ident(body[p - 1]) {
                    continue;
                }
                let line = s[..open + p].iter().filter(|&&c| c == b'\n').count() + 1;
                let text = lines[line - 1].trim().to_string();
                if !out.iter().any(|(l, _)| *l == line) {
                    out.push((line, text));
                }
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
    let mut used = vec![false; allowed.len()];
    let mut bad = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let src = std::fs::read_to_string(path).unwrap();
        for (line, text) in findings(&src) {
            match allowed.iter().position(|(f, l)| *f == rel && *l == text) {
                Some(i) => used[i] = true,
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
        .filter(|(_, used)| !**used)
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
