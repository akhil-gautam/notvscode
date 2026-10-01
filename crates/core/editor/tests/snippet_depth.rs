//! Mirroring can nest copies inside copies: `${1:$2}${2:$3}...` is flat as written and
//! thousands of levels deep once expanded. The tree walkers recurse once per level, so the
//! depth is capped. Own test binary: a stack overflow aborts the process.
use nv_editor::snippet::{MAX_NESTING, Snippet};

fn chain(links: usize) -> String {
    let mut t = String::new();
    for i in 1..=links {
        t.push_str(&format!("${{{i}:${}}}", i + 1));
    }
    t
}

/// Runs `f` on a thread with a `stack` bytes stack.
fn on_stack<T: Send + 'static>(stack: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn an_expansion_never_nests_deeper_than_the_cap() {
    // Plenty of stack, so the depth itself is what is asserted.
    let (depth, text, t) = on_stack(256 << 20, || {
        let t = chain(4900);
        let s = Snippet::parse(&t, true);
        (s.depth(), s.text(), t)
    });
    assert!(depth <= MAX_NESTING, "{depth} levels");
    assert!(text == t, "too deep to expand: plain text");
}

#[test]
fn a_chain_the_marker_budget_allows_is_still_capped_by_depth() {
    // Each link copies the chain after it: about n^2 / 2 markers, 11,325 for 150 links,
    // which the marker budget allows, and 150 levels deep, which the depth cap does not.
    let (depth, text, t) = on_stack(256 << 20, || {
        let t = chain(150);
        let s = Snippet::parse(&t, true);
        (s.depth(), s.text(), t)
    });
    assert!(depth <= MAX_NESTING, "{depth} levels");
    assert!(text == t, "too deep to expand: plain text");
}

#[test]
fn a_deep_chain_expands_on_a_small_stack() {
    let ok = on_stack(256 * 1024, || {
        let t = chain(4900);
        let s = Snippet::parse(&t, true);
        let spans = s.spans();
        let text = s.text();
        drop(s);
        text == t && spans.is_empty()
    });
    assert!(ok);
}

#[test]
fn a_chain_within_the_cap_still_expands() {
    // 20 links: $2 inside 1 takes 2's default, which holds $3... a 20-level copy.
    let t = format!("{}end", chain(20));
    let s = Snippet::parse(&t, false);
    assert!(s.depth() <= MAX_NESTING);
    assert!(!s.spans().is_empty(), "still a snippet");
}
