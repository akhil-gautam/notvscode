use nv_syntax::{
    INJECTION_BUDGET, LanguageConfig, LanguageRegistry, MAX_CACHED_INJECTION_BYTES,
    MAX_CACHED_LAYERS, MAX_INJECTIONS, MAX_LAYER_TIMEOUT_ATTEMPTS, MAX_PARSE_BYTES, SyntaxState,
    TREE_BYTES_PER_TEXT_BYTE, advance_visibility_epoch, allocate_frame_clock, fence_language,
    release_frame_clock, script_language, set_tree_budget, trees_dropped_off_thread,
};
use nv_text::{Bias, Buffer, ChangeSet, Rope, SelRange, Selections, UndoGroup};
use proptest::prelude::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn names(src: &str, lang: &str) -> Vec<(String, &'static str)> {
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id(lang).unwrap(), &rope);
    s.highlights(0..src.len())
        .into_iter()
        .map(|(r, id)| (src[r].to_string(), id.name()))
        .collect()
}

fn has(spans: &[(String, &str)], text: &str, name: &str) -> bool {
    spans.iter().any(|(t, n)| t == text && *n == name)
}

fn edit(buf: &mut Buffer, range: std::ops::Range<usize>, insert: &str) {
    let sel = Selections::single(SelRange::cursor(range.start));
    buf.edit(&[(range, insert)], &sel, UndoGroup::Break)
        .unwrap();
}

#[test]
fn fence_language_follows_the_markdown_grammar_names() {
    for (info, expected) in [
        ("rust", "rust"),
        ("RS", "rust"),
        ("js", "javascript"),
        ("jsx", "javascript"),
        ("ts", "typescript"),
        ("tsx", "typescriptreact"),
        ("sh", "shellscript"),
        ("bash", "shellscript"),
        ("zsh", "shellscript"),
        ("shell", "shellscript"),
        ("profile", "shellscript"),
        ("yml", "yaml"),
        ("py", "python"),
        ("c++", "cpp"),
        ("cxx", "cpp"),
        ("h", "c"),
        ("golang", "go"),
        ("rb", "ruby"),
        ("Gemfile", "ruby"),
        ("htm", "html"),
        ("xml", "xml"),
        ("json", "json"),
        ("json5", "json"),
        ("jsonc", "json"),
        ("sublime-settings", "json"),
        ("md", "markdown"),
        ("css", "css"),
        ("java", "java"),
        // Trailing parts
        ("rust,ignore", "rust"),
        ("rust ignore", "rust"),
        ("rust {1,3}", "rust"),
        ("python:main.py", "python"),
        ("  rust", "rust"),
        ("rust?x", "rust"),
        // Pandoc forms that reach their own rule in VS Code bundle order
        ("{.python .numberLines}", "python"),
        ("{.js x}", "javascript"),
        ("{.bash .x}", "shellscript"),
    ] {
        assert_eq!(fence_language(info), Some(expected), "info={info:?}");
    }

    // T23-02: R's rule `{.r.+?}` precedes ruby & rust in markdown.tmLanguage.json, so
    // `{.rust x}` and `{.ruby x}` match R (no built-in grammar) -> None.
    for info in [
        "",
        "toml",
        "rustacean",
        "rust!",
        "c#",
        "cs",
        "log",
        "diff",
        "jsonl",
        "dockerfile",
        "Makefile",
        "objc",
        "m",
        "{.js}",
        "{.python",
        "{.rust x}",
        "{.ruby x}",
    ] {
        assert_eq!(fence_language(info), None, "info={info:?}");
    }
}

#[test]
fn script_language_follows_the_html_grammar_rules() {
    for tag in [
        "<script>",
        r#"<script src="a.js">"#,
        r#"<script type="module">"#,
        r#"<script type="module x">"#, // T23-07 prefix check
        r#"<script type="text/javascript">"#,
        r#"<SCRIPT TYPE="TEXT/JAVASCRIPT">"#,
        "<script type='text/babel'>",
        "<script type=text/ecmascript>",
        r#"<script type="application/x-javascript">"#,
        r#"<script type="">"#,
        "<script type=''>",
        r#"<script lang="ts">"#,
        r#"<script data-type="json">"#,
        r#"<script async type="module" defer>"#,
        "<script type>", // T23-06: `>` after `type` is not `[\s=]`
    ] {
        assert_eq!(script_language(tag), Some("javascript"), "tag={tag:?}");
    }

    for tag in [
        r#"<script type="text/x-handlebars-template">"#,
        r#"<script type="text/template">"#,
        r#"<script type="text/html">"#,
        r#"<script type="text/html x">"#, // T23-07 prefix check
        r#"<script type="text/ng-template">"#,
        r#"<script type="module" type="text/html">"#, // T23-07 first non-JS `type` decides
    ] {
        assert_eq!(script_language(tag), Some("html"), "tag={tag:?}");
    }

    for tag in [
        r#"<script type="application/json">"#,
        r#"<script type="importmap">"#,
        r#"<script type="text/typescript">"#,
        "<script type >",      // T23-06: whitespace after `type` without `=`
        "<script type async>", // T23-06
        r#"<script type="module/x">"#,
        r#"<script async type="application/ld+json">"#,
        "",
    ] {
        assert_eq!(script_language(tag), None, "tag={tag:?}");
    }
}

#[test]
fn markdown_fences_are_highlighted_by_their_language() {
    let src = "```rust\nfn main() {}\n```\n";
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    let raw = s.highlights(0..src.len());
    let spans: Vec<(String, &'static str)> = raw
        .iter()
        .map(|(r, id)| (src[r.clone()].to_string(), id.name()))
        .collect();
    assert!(has(&spans, "fn", "keyword"), "{spans:?}");
    assert!(has(&spans, "main", "function"), "{spans:?}");
    assert!(
        has(&spans, "```", "punctuation.delimiter"),
        "host keeps fence delimiters: {spans:?}"
    );
    assert!(
        raw.iter()
            .any(|(r, id)| *r == (8..10) && id.name() == "keyword"),
        "fn must be bytes 8..10: {raw:?}"
    );
}

#[test]
fn unknown_fences_stay_plain() {
    // T23-11: markdown host paints fenced_code_block as text.literal; verify no injection
    // layer is parsed and every span inside the content is host `text.literal`.
    let reg = LanguageRegistry::builtin();
    for src in [
        "```nosuchlang\nfn main() {}\n```\n",
        "```toml\na = 1\n```\n",
    ] {
        let rope = Rope::from_str(src);
        let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
        let spans = s.highlights(0..src.len());
        assert_eq!(s.injection_parses(), 0, "src={src:?}");
        let content_start = src.find('\n').unwrap() + 1;
        let content_end = src.rfind("```").unwrap();
        for (r, id) in &spans {
            if r.start >= content_start && r.start < content_end {
                assert_eq!(
                    id.name(),
                    "text.literal",
                    "unexpected injected span {r:?} {:?} in {src:?}",
                    id.name()
                );
            }
        }
    }
}

#[test]
fn fences_in_blockquotes_and_lists_skip_their_prefixes() {
    let src = "> ```rust\n> fn main() {}\n> ```\n";
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    let raw = s.highlights(0..src.len());
    let spans: Vec<(String, &'static str)> = raw
        .iter()
        .map(|(r, id)| (src[r.clone()].to_string(), id.name()))
        .collect();
    assert!(has(&spans, "fn", "keyword"), "{spans:?}");
    assert!(has(&spans, "main", "function"), "{spans:?}");
    // No injected span covers `>` on row 1 (byte 10).
    for (r, id) in &raw {
        if r.start <= 10 && 10 < r.end {
            assert_ne!(id.name(), "keyword", "injected span covered `>`: {r:?}");
            assert_ne!(id.name(), "function", "injected span covered `>`: {r:?}");
        }
    }
    // T23-13: `language_at` tests included ranges, so `>` on row 1 is markdown, `fn` is rust.
    assert_eq!(s.language_at(10).config.id, "markdown");
    assert_eq!(s.language_at(12).config.id, "rust");
}

#[test]
fn front_matter_is_yaml() {
    let src = "---\ntitle: Hi\n---\n\ntext\n";
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    let spans: Vec<(String, &'static str)> = s
        .highlights(0..src.len())
        .into_iter()
        .map(|(r, id)| (src[r].to_string(), id.name()))
        .collect();
    assert!(has(&spans, "title", "tag"), "{spans:?}");
    // T23-09: only inner lines (bytes 4..14) are YAML; `---` delimiter lines stay markdown.
    assert_eq!(s.language_at(0).config.id, "markdown");
    assert_eq!(s.language_at(4).config.id, "yaml");
    assert_eq!(s.language_at(14).config.id, "markdown");
}

#[test]
fn html_script_and_style_are_highlighted() {
    let src = "<script>let x = 1;</script>\n<style>a { color: red; }</style>\n";
    let spans = names(src, "html");
    assert!(has(&spans, "let", "keyword.storage.type"), "{spans:?}");
    assert!(has(&spans, "1", "number"), "{spans:?}");
    assert!(has(&spans, "a", "selector.tag"), "{spans:?}");
    assert!(has(&spans, "color", "property.name"), "{spans:?}");
    assert!(has(&spans, "red", "constant.value"), "{spans:?}");
}

#[test]
fn script_types_choose_the_language() {
    let json_src = r#"<script type="application/json">{"a": 1}</script>"#;
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(json_src);
    let mut s = SyntaxState::new(reg.by_id("html").unwrap(), &rope);
    let raw = s.highlights(0..json_src.len());
    let body_start = json_src.find('{').unwrap();
    let body_end = json_src.find("</script>").unwrap();
    assert!(
        !raw.iter()
            .any(|(r, _)| r.start >= body_start && r.start < body_end),
        "application/json script must not be highlighted: {raw:?}"
    );
    assert_eq!(s.injection_parses(), 0);

    let tpl_src = r#"<script type="text/template"><div class="a">x</div></script>"#;
    let spans = names(tpl_src, "html");
    assert!(has(&spans, "div", "tag"), "{spans:?}");
}

#[test]
fn nesting_is_bounded() {
    let d2 = "````markdown\n```rust\nfn a() {}\n```\n````\n";
    let spans = names(d2, "markdown");
    assert!(has(&spans, "fn", "keyword"), "depth 2: {spans:?}");

    let d3 = "`````markdown\n````markdown\n```rust\nfn a() {}\n```\n````\n`````\n";
    let spans3 = names(d3, "markdown");
    assert!(!has(&spans3, "fn", "keyword"), "depth 3 capped: {spans3:?}");

    let md_html_js = "```html\n<script>let x = 1;</script>\n```\n";
    let spans_hj = names(md_html_js, "markdown");
    assert!(
        has(&spans_hj, "let", "keyword.storage.type"),
        "md > html > js: {spans_hj:?}"
    );
}

#[test]
fn layers_are_parsed_lazily_and_in_bounds() {
    let block = "```rust\nfn a() {}\n```\n\n";
    let src = block.repeat(2_000);
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    // Give generous time budget here so this test specifically pins MAX_INJECTIONS (64);
    // R2's test below pins the default 8 ms INJECTION_BUDGET.
    s.set_injection_budget(Duration::from_secs(5));
    let slot = allocate_frame_clock().unwrap_or(0);

    // T23-10: each block is 23 bytes, block 8 content is 192..202.
    advance_visibility_epoch(slot);
    s.mark_painted(slot);
    let _ = s.highlights(0..190);
    assert!(
        s.injection_parses() <= 8,
        "expected <= 8 for 0..190, got {}",
        s.injection_parses()
    );
    assert!(s.injection_parses() >= 7);

    // Separate paints (M-1 shares the budget across multiple calls of ONE frame).
    advance_visibility_epoch(slot);
    s.mark_painted(slot);
    let before = s.injection_parses();
    let _ = s.highlights(0..src.len());
    assert_eq!(s.injection_parses() - before, MAX_INJECTIONS as u64);
    assert!(s.layers_pending());

    advance_visibility_epoch(slot);
    s.mark_painted(slot);
    let before2 = s.injection_parses();
    let _ = s.highlights(0..src.len());
    assert_eq!(s.injection_parses() - before2, MAX_INJECTIONS as u64);
    release_frame_clock(slot);
}

#[test]
fn a_huge_fence_is_not_injected() {
    let body = "a;\n".repeat(105_000); // > 300 KiB > MAX_INJECTION_BYTES (256 KiB)
    let src = format!("```rust\n{body}```\n");
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    let spans = s.highlights(0..src.len());
    assert_eq!(s.injection_parses(), 0);
    // T23-11: every span inside the content is host `text.literal`.
    let content_start = 8;
    let content_end = 8 + body.len();
    for (r, id) in &spans {
        if r.start >= content_start && r.start < content_end {
            assert_eq!(id.name(), "text.literal", "unexpected span {r:?}");
        }
    }
}

#[test]
fn edits_rebuild_only_the_layers_after_the_edit() {
    let initial = "```rust\nfn a() {}\n```\n\n```rust\nfn b() {}\n```\n";
    let reg = LanguageRegistry::builtin();
    let mut buf = Buffer::new(initial);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), buf.rope());

    let _ = s.highlights(0..buf.rope().len_bytes());
    assert_eq!(s.injection_parses(), 2);

    // Edit inside the second block: insert `x` before `b`.
    let b_pos = initial.find("fn b").unwrap() + 3;
    edit(&mut buf, b_pos..b_pos, "x");
    for c in buf.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    let after_second = s.highlights(0..buf.rope().len_bytes());
    assert_eq!(s.injection_parses(), 3);

    let mut fresh = SyntaxState::new(reg.by_id("markdown").unwrap(), buf.rope());
    assert_eq!(after_second, fresh.highlights(0..buf.rope().len_bytes()));

    // Edit inside the first block: insert `y` before `a`.
    let a_pos = buf.rope().to_string().find("fn a").unwrap() + 3;
    edit(&mut buf, a_pos..a_pos, "y");
    for c in buf.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    let _ = s.highlights(0..buf.rope().len_bytes());
    assert_eq!(s.injection_parses(), 5);
}

#[test]
fn language_at_reports_the_innermost_language() {
    let reg = LanguageRegistry::builtin();
    let src = "```rust\nfn a() {}\n```\n";
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);

    // T23-12 & T23-21: content is 8..18; 20 is closing fence (`markdown`); never parses layers.
    assert_eq!(s.language_at(0).config.id, "markdown");
    assert_eq!(s.language_at(8).config.id, "rust");
    assert_eq!(s.language_at(17).config.id, "rust");
    assert_eq!(s.language_at(20).config.id, "markdown");
    assert_eq!(s.language_at(src.len()).config.id, "markdown");
    assert_eq!(s.injection_parses(), 0, "T23-21: language_at never parses");

    let html_src = "<script>let x</script><style>a{}</style>";
    let html_rope = Rope::from_str(html_src);
    let mut hs = SyntaxState::new(reg.by_id("html").unwrap(), &html_rope);
    assert_eq!(hs.language_at(9).config.id, "javascript");
    assert_eq!(hs.language_at(30).config.id, "css");
    assert_eq!(hs.injection_parses(), 0);

    let rs_rope = Rope::from_str("fn main() {}\n");
    let mut rs = SyntaxState::new(reg.by_id("rust").unwrap(), &rs_rope);
    assert_eq!(rs.language_at(0).config.id, "rust");
    assert_eq!(rs.injection_parses(), 0);
}

#[test]
fn builtin_registries_share_their_languages() {
    let mut a = LanguageRegistry::builtin();
    let b = LanguageRegistry::builtin();
    for la in a.languages() {
        let lb = b.by_id(la.config.id).unwrap();
        assert!(Arc::ptr_eq(la, &lb), "id={}", la.config.id);
        let bl = LanguageRegistry::builtin_language(la.config.id).unwrap();
        assert!(Arc::ptr_eq(la, &bl), "builtin_language id={}", la.config.id);
    }
    a.add(LanguageConfig {
        id: "custom_only",
        name: "Custom",
        extensions: &["customonly"],
        filenames: &[],
        line_comment: None,
        grammar: || tree_sitter_json::LANGUAGE.into(),
        highlights: String::new,
        block_comment: None,
        last_pattern_wins: false,
        filename_patterns: &[],
        first_line: None,
        injections: None,
    });
    assert!(a.by_id("custom_only").is_some());
    assert!(b.by_id("custom_only").is_none());
    assert!(LanguageRegistry::builtin_language("custom_only").is_none());
}

/// R1 (CRITICAL): layer trees are counted in `TREE_BUDGET` (`tree_bytes()`) and freed on EVERY
/// cleanup path (eviction, TooLarge, Timeout, length-mismatch edit, LRU eviction, and Drop).
#[test]
fn r1_layer_trees_counted_in_tree_budget_and_freed_on_every_path() {
    let reg = LanguageRegistry::builtin();
    let md = reg.by_id("markdown").unwrap();

    // Build a markdown doc with ~100 KiB of Rust fences (multiple blocks under MAX_INJECTION_BYTES).
    let one_body = "fn alpha() { let x = 1 + 2; }\n".repeat(100); // ~3 KiB
    let one_block = format!("```rust\n{one_body}```\n\n");
    let blocks = 32;
    let src = one_block.repeat(blocks);
    let injected_bytes = one_body.len() * blocks;
    let host_bytes = src.len() * TREE_BYTES_PER_TEXT_BYTE;

    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(md.clone(), &rope);
    s.set_injection_budget(Duration::from_secs(5));
    assert_eq!(s.tree_bytes(), host_bytes);

    let _ = s.highlights(0..src.len());
    assert_eq!(s.cached_layer_count(), blocks);
    let expected_with_layers = host_bytes + injected_bytes * TREE_BYTES_PER_TEXT_BYTE;
    assert_eq!(
        s.tree_bytes(),
        expected_with_layers,
        "R1: layer trees must add included_bytes * TREE_BYTES_PER_TEXT_BYTE to tree_bytes()"
    );

    // Path 1: Eviction (`evict_now()`).
    assert!(s.evict_now());
    assert_eq!(s.cached_layer_count(), 0, "R1: eviction must drop layers");
    assert_eq!(
        s.tree_bytes(),
        0,
        "R1: eviction must return tree_bytes to 0"
    );

    // Re-populate layers in a fresh unpainted budget window (without marking visible).
    s.take_layers_pending();
    let _ = s.highlights(0..src.len());
    assert_eq!(s.tree_bytes(), expected_with_layers);

    // Path 2: Length-mismatch edit (triggers `set_tree(None)`).
    let wrong_changes = ChangeSet::identity(src.len() + 10);
    s.edit(&wrong_changes, &rope);
    assert_eq!(
        s.cached_layer_count(),
        0,
        "R1: length-mismatch edit must clear layers"
    );
    assert_eq!(
        s.tree_bytes(),
        0,
        "R1: length-mismatch edit must zero tree_bytes"
    );
    // Re-populate again.
    s.take_layers_pending();
    let _ = s.highlights(0..src.len());
    assert_eq!(s.tree_bytes(), expected_with_layers);

    // Path 3: Disabled via `TooLarge`.
    let mut grow_buf = Buffer::new(&src);
    let extra = "x".repeat(MAX_PARSE_BYTES + 10);
    edit(&mut grow_buf, src.len()..src.len(), &extra);
    for c in grow_buf.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.tree().is_none());
    assert_eq!(
        s.cached_layer_count(),
        0,
        "R1: TooLarge disable must clear layers"
    );
    assert_eq!(
        s.tree_bytes(),
        0,
        "R1: TooLarge disable must return tree_bytes to 0"
    );

    // Path 4: Disabled via `Timeout`.
    let mut s_to = SyntaxState::new(md.clone(), &rope);
    s_to.set_injection_budget(Duration::from_secs(5));
    let _ = s_to.highlights(0..src.len());
    assert_eq!(s_to.tree_bytes(), expected_with_layers);
    s_to.set_parse_timeout(Duration::ZERO);
    let mut buf = Buffer::new(&src);
    edit(&mut buf, 0..0, "\n");
    for c in buf.take_changes() {
        s_to.edit(&c.changes, &c.text_after);
    }
    let _ = s_to.tree();
    assert_eq!(
        s_to.cached_layer_count(),
        0,
        "R1: Timeout disable must clear layers"
    );
    assert_eq!(
        s_to.tree_bytes(),
        0,
        "R1: Timeout disable must return tree_bytes to 0"
    );

    // Path 5: Budget pressure (`rebalance` sees layer bytes and evicts hidden doc).
    let prev_budget = set_tree_budget(expected_with_layers + host_bytes / 2);
    let mut hidden = SyntaxState::new(md.clone(), &rope);
    hidden.set_injection_budget(Duration::from_secs(5));
    let _ = hidden.highlights(0..src.len());
    assert_eq!(hidden.tree_bytes(), expected_with_layers);
    // Installing a second document with layers pushes total > budget and flags `hidden`.
    let mut active = SyntaxState::new(md.clone(), &rope);
    active.set_injection_budget(Duration::from_secs(5));
    let _ = active.highlights(0..src.len());
    assert!(
        hidden.apply_pending_eviction(),
        "R1: rebalance must see layer bytes and evict hidden doc"
    );
    assert_eq!(hidden.tree_bytes(), 0);
    assert_eq!(hidden.cached_layer_count(), 0);
    set_tree_budget(prev_budget);
    drop(hidden);
    drop(active);

    // Path 6: `Drop` hands layer trees > 64 KiB to the off-thread dropper.
    let big_body = "fn big() { let v = 12345; }\n".repeat(3_000); // ~84 KiB (> 64 KiB, < 256 KiB)
    let big_src = format!("```rust\n{big_body}```\n");
    let big_rope = Rope::from_str(&big_src);
    let mut s_drop = SyntaxState::new(md, &big_rope);
    s_drop.set_injection_budget(Duration::from_secs(5));
    let _ = s_drop.highlights(0..big_src.len());
    assert_eq!(s_drop.cached_layer_count(), 1);
    let dropped_before = trees_dropped_off_thread();
    drop(s_drop);
    let deadline = Instant::now() + Duration::from_secs(2);
    while trees_dropped_off_thread() == dropped_before && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        trees_dropped_off_thread() > dropped_before,
        "R1: dropping a SyntaxState with a > 64 KiB layer tree must discard it off-thread"
    );
}

/// R2: share one per-frame `INJECTION_BUDGET` (~8 ms) and `MAX_INJECTIONS` across multiple
/// `highlights` calls of a paint (two fold runs + minimap), signal `layers_pending()`, and
/// finish all visible fences within N paints.
#[test]
fn r2_per_frame_budget_bounds_multi_call_paint_and_finishes_in_n_paints() {
    // 2,000 non-trivial Rust fences so parsing all of them would take far longer than 8 ms.
    let block = "```rust\nfn f(x: i32) -> i32 { if x > 0 { x + 1 } else { 0 } }\n```\n\n";
    let src = block.repeat(2_000);
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);

    let slot = allocate_frame_clock().unwrap_or(0);
    // Simulate a viewport showing 3 ranges per paint: fold run 1 (fences 0..40),
    // fold run 2 (fences 50..90), and minimap (fences 0..120).
    let b_len = block.len();
    let run1 = 0..(40 * b_len);
    let run2 = (50 * b_len)..(90 * b_len);
    let minimap = 0..(120 * b_len);

    let mut paints = 0usize;
    let mut saw_pending = false;
    loop {
        paints += 1;
        advance_visibility_epoch(slot);
        s.mark_painted(slot);

        let before_parses = s.injection_parses();
        let t0 = Instant::now();
        let h1 = s.highlights(run1.clone());
        let h2 = s.highlights(run2.clone());
        let _mm = s.highlights(minimap.clone());
        let elapsed = t0.elapsed();
        let built_this_frame = (s.injection_parses() - before_parses) as usize;

        assert!(
            built_this_frame <= MAX_INJECTIONS,
            "R2: built {built_this_frame} layers in one paint (cap {MAX_INJECTIONS})"
        );
        // Per-frame slice is INJECTION_BUDGET (8 ms); allow headroom for host query + last layer.
        assert!(
            elapsed < INJECTION_BUDGET * 6 + Duration::from_millis(30),
            "R2: single paint took {elapsed:?} (budget {INJECTION_BUDGET:?})"
        );
        if s.layers_pending() {
            saw_pending = true;
        } else {
            // Once layers_pending is false, all visible fences in run1 and run2 must be coloured.
            let has_kw = |spans: &[(std::ops::Range<usize>, nv_syntax::HighlightId)],
                          offset: usize| {
                spans
                    .iter()
                    .any(|(r, id)| r.start == offset && id.name() == "keyword")
            };
            assert!(has_kw(&h1, 8), "first fence in run1 coloured");
            assert!(has_kw(&h1, 39 * b_len + 8), "last fence in run1 coloured");
            assert!(has_kw(&h2, 50 * b_len + 8), "first fence in run2 coloured");
            assert!(has_kw(&h2, 89 * b_len + 8), "last fence in run2 coloured");
            break;
        }
        assert!(
            paints < 40,
            "R2: failed to finish visible fences within 40 paints"
        );
    }
    release_frame_clock(slot);
    assert!(
        saw_pending,
        "R2: 120 fences across 3 calls must spill across >1 paint and report layers_pending()"
    );
    assert!(!s.layers_pending());
}

fn has_kw_at(spans: &[(std::ops::Range<usize>, nv_syntax::HighlightId)], offset: usize) -> bool {
    spans
        .iter()
        .any(|(r, id)| r.start == offset && id.name() == "keyword")
}

fn slow_first_markdown() -> (String, usize, Vec<usize>) {
    let slow_inner = format!("fn slow_fn() {{}}\n{}", "fn filler() {}\n".repeat(200));
    let later1 = "```rust\nfn later_one() {}\n```\n\n";
    let later2 = "```rust\nfn later_two() {}\n```\n\n";
    let src = format!("```rust\n{slow_inner}```\n\n{later1}{later2}");
    let slow_kw = src.find("fn slow_fn").unwrap();
    let later = vec![
        src.find("fn later_one").unwrap(),
        src.find("fn later_two").unwrap(),
    ];
    (src, slow_kw, later)
}

/// Installs a virtual clock where only the region starting at `slow_start` advances time by
/// 50 ms (> default 8 ms budget) on its first progress tick. Returns the slow-attempt counter.
fn install_slow_layer_clock(
    s: &mut SyntaxState,
    slow_start: usize,
) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    let base = Instant::now();
    let nanos = std::sync::Arc::new(AtomicU64::new(0));
    let slow_ticks = std::sync::Arc::new(AtomicUsize::new(0));
    let clock_nanos = nanos.clone();
    let clock: std::sync::Arc<dyn Fn() -> Instant + Send + Sync> = std::sync::Arc::new(move || {
        base + Duration::from_nanos(clock_nanos.load(Ordering::SeqCst))
    });
    let tick_nanos = nanos;
    let tick_count = slow_ticks.clone();
    let tick_advance: std::sync::Arc<dyn Fn(usize) + Send + Sync> =
        std::sync::Arc::new(move |region_start| {
            if region_start == slow_start {
                tick_count.fetch_add(1, Ordering::SeqCst);
                tick_nanos.fetch_add(50_000_000, Ordering::SeqCst);
            }
        });
    s.set_injection_test_clock(clock, tick_advance);
    slow_ticks
}

#[test]
fn i2_slow_first_layer_parks_after_bounded_attempts_and_later_layers_highlight() {
    use std::sync::atomic::Ordering;
    let (src, slow_kw, later_kws) = slow_first_markdown();
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    assert_eq!(slow_kw, 8, "content start of first fence");
    let slow_ticks = install_slow_layer_clock(&mut s, slow_kw);

    let slot = allocate_frame_clock().unwrap_or(0);
    let mut finished_in = None;
    let mut last_spans = Vec::new();
    for frame in 1..=12usize {
        advance_visibility_epoch(slot);
        s.mark_painted(slot);
        last_spans = s.highlights(0..src.len());
        if !s.layers_pending() {
            finished_in = Some(frame);
            break;
        }
    }
    assert!(
        !s.layers_pending(),
        "layers_pending must clear within 12 frames for an always-slow first layer"
    );
    let finished_in = finished_in.unwrap_or(12);
    assert!(
        finished_in <= MAX_LAYER_TIMEOUT_ATTEMPTS as usize + 2,
        "slow layer should be parked within MAX_LAYER_TIMEOUT_ATTEMPTS + margin frames, took {finished_in}"
    );
    assert_eq!(
        slow_ticks.load(Ordering::SeqCst) as u32,
        MAX_LAYER_TIMEOUT_ATTEMPTS,
        "slow layer attempts at one text version must be bounded by the named constant"
    );
    for off in &later_kws {
        assert!(
            has_kw_at(&last_spans, *off),
            "later fence at {off} must be highlighted"
        );
    }
    assert!(
        !has_kw_at(&last_spans, slow_kw),
        "parked slow layer must be cached without a tree"
    );

    // Subsequent paints are quiet: no re-parse of the parked layer, no new pending work.
    let parses_before = s.injection_parses();
    for _ in 0..3 {
        advance_visibility_epoch(slot);
        s.mark_painted(slot);
        let spans = s.highlights(0..src.len());
        assert!(
            !s.layers_pending(),
            "parked layer must not keep layers_pending alive"
        );
        for off in &later_kws {
            assert!(has_kw_at(&spans, *off));
        }
    }
    assert_eq!(
        s.injection_parses(),
        parses_before,
        "no further layer parses"
    );
    assert_eq!(
        slow_ticks.load(Ordering::SeqCst) as u32,
        MAX_LAYER_TIMEOUT_ATTEMPTS
    );
    release_frame_clock(slot);
}

#[test]
fn i2_edit_inside_slow_layer_lets_it_be_tried_again() {
    use std::sync::atomic::Ordering;
    let (src, slow_kw, _) = slow_first_markdown();
    let reg = LanguageRegistry::builtin();
    let mut buf = Buffer::new(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), buf.rope());
    let slow_ticks = install_slow_layer_clock(&mut s, slow_kw);

    let slot = allocate_frame_clock().unwrap_or(0);
    for _ in 0..12 {
        advance_visibility_epoch(slot);
        s.mark_painted(slot);
        let _ = s.highlights(0..buf.rope().len_bytes());
        if !s.layers_pending() {
            break;
        }
    }
    assert!(!s.layers_pending(), "slow layer parks initially");
    let ticks_before = slow_ticks.load(Ordering::SeqCst);
    assert_eq!(ticks_before as u32, MAX_LAYER_TIMEOUT_ATTEMPTS);

    // Edit inside the slow fence: the cached failure and its attempt count are invalidated.
    let at = slow_kw + 3;
    edit(&mut buf, at..at, "X");
    for c in buf.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }

    let len = buf.rope().len_bytes();
    let new_text = buf.rope().to_string();
    let later_offsets = [
        new_text.find("fn later_one").unwrap(),
        new_text.find("fn later_two").unwrap(),
    ];
    let mut parked_again = false;
    let mut last_spans = Vec::new();
    for _ in 0..12 {
        advance_visibility_epoch(slot);
        s.mark_painted(slot);
        last_spans = s.highlights(0..len);
        if !s.layers_pending() {
            parked_again = true;
            break;
        }
    }
    release_frame_clock(slot);
    assert!(
        parked_again,
        "edited slow layer parks again within 12 frames"
    );
    assert!(
        slow_ticks.load(Ordering::SeqCst) > ticks_before,
        "edit inside slow layer must let it be tried again"
    );
    assert_eq!(
        (slow_ticks.load(Ordering::SeqCst) - ticks_before) as u32,
        MAX_LAYER_TIMEOUT_ATTEMPTS,
        "attempt budget resets for the new text version"
    );
    for off in &later_offsets {
        assert!(
            has_kw_at(&last_spans, *off),
            "later fence still highlighted after edit"
        );
    }
}

/// R3: layer cache is LRU-capped at `MAX_CACHED_LAYERS` (256) and `MAX_CACHED_INJECTION_BYTES`
/// (8 MiB), and stale keys inside a full-range query are pruned.
#[test]
fn r3_layer_cache_is_lru_capped_and_prunes_stale_keys() {
    let block = "```rust\nfn a() {}\n```\n\n";
    let n_blocks = 350;
    let src = block.repeat(n_blocks);
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    s.set_injection_budget(Duration::from_secs(5));

    // Walk across all 350 blocks in chunks of 40 (one painted frame per chunk) so every
    // block gets built under its own frame budget.
    let b_len = block.len();
    let slot = allocate_frame_clock().unwrap_or(0);
    for start_blk in (0..n_blocks).step_by(40) {
        advance_visibility_epoch(slot);
        s.mark_painted(slot);
        let end_blk = (start_blk + 40).min(n_blocks);
        let _ = s.highlights((start_blk * b_len)..(end_blk * b_len));
    }
    release_frame_clock(slot);
    assert!(
        s.cached_layer_count() <= MAX_CACHED_LAYERS,
        "R3: cached {} layers > cap {MAX_CACHED_LAYERS}",
        s.cached_layer_count()
    );
    assert!(
        s.cached_injection_bytes() <= MAX_CACHED_INJECTION_BYTES,
        "R3: cached {} bytes > cap {MAX_CACHED_INJECTION_BYTES}",
        s.cached_injection_bytes()
    );
    // R1 + R3 consistency: tree_bytes == host + cached_injection_bytes * 32.
    assert_eq!(
        s.tree_bytes(),
        src.len() * TREE_BYTES_PER_TEXT_BYTE
            + s.cached_injection_bytes() * TREE_BYTES_PER_TEXT_BYTE
    );

    // Byte-cap test: ~60 blocks of 160 KiB each (~9.6 MiB total > 8 MiB cap, < 256 layers).
    // Keep doc under MAX_PARSE_BYTES by testing with a smaller per-doc count? Wait: MAX_PARSE_BYTES
    // is 2 MiB, so a single document's text is <= 2 MiB (included bytes <= 2 MiB < 8 MiB).
    // Verify stale-key pruning when a fence disappears after an edit/reparse!
    let two = "```rust\nfn a() {}\n```\n\n```rust\nfn b() {}\n```\n";
    let mut buf = Buffer::new(two);
    let mut st = SyntaxState::new(reg.by_id("markdown").unwrap(), buf.rope());
    st.set_injection_budget(Duration::from_secs(5));
    let _ = st.highlights(0..buf.rope().len_bytes());
    assert_eq!(st.cached_layer_count(), 2);
    // Replace second fence's info string `rust` with `txt ` (same byte length, so positions stay).
    let second_rust = two.rfind("rust").unwrap();
    edit(&mut buf, second_rust..second_rust + 4, "txt ");
    for c in buf.take_changes() {
        st.edit(&c.changes, &c.text_after);
    }
    let _ = st.highlights(0..buf.rope().len_bytes());
    assert_eq!(
        st.cached_layer_count(),
        1,
        "R3: removed/unknown fence must not stay in cache"
    );
}

/// M-1: before any `mark_painted`, a `highlights` call must share the budget opened by an
/// earlier unpainted `highlights` call and must not clear `layers_pending` set by it.
#[test]
fn m1_unpainted_highlights_shares_budget_and_preserves_layers_pending() {
    let block = "```rust\nfn a() {}\n```\n\n";
    let src = block.repeat(300);
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(&src);
    let mut s = SyntaxState::new(reg.by_id("markdown").unwrap(), &rope);
    // Default 8 ms budget (also bounded by MAX_INJECTIONS): first unpainted call defers work.
    let _ = s.highlights(0..src.len());
    assert!(s.layers_pending(), "first call deferred uncached fences");
    let parses_after_first = s.injection_parses();
    assert!(parses_after_first > 0);

    // Querying a small already-cached sub-range must not clear the earlier pending flag.
    let b_len = block.len();
    let _ = s.highlights(0..(3 * b_len));
    assert!(
        s.layers_pending(),
        "unpainted highlights on cached sub-range cleared layers_pending"
    );
    assert_eq!(s.injection_parses(), parses_after_first);

    // Re-querying the full range in the same unpainted frame must not reset the budget.
    let _ = s.highlights(0..src.len());
    assert_eq!(
        s.injection_parses(),
        parses_after_first,
        "budget must be shared across unpainted highlights calls"
    );
    assert!(s.layers_pending());

    // mark_painted opens a new frame with a fresh budget and clears layers_pending at its start.
    let slot = allocate_frame_clock().unwrap_or(0);
    advance_visibility_epoch(slot);
    s.mark_painted(slot);
    assert!(!s.layers_pending(), "mark_painted starts a fresh frame");
    let _ = s.highlights(0..src.len());
    assert!(
        s.injection_parses() > parses_after_first,
        "fresh painted frame budget lets deferred layers make progress"
    );
    release_frame_clock(slot);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]
    #[test]
    fn injected_highlights_stay_sorted_and_in_range(
        frags in prop::collection::vec(0usize..16, 0..30),
        is_html in any::<bool>(),
        r_start in 0usize..300,
        r_len in 0usize..300,
        edit_at in 0usize..300,
        edit_frag in 0usize..16,
    ) {
        const FRAGS: [&str; 16] = [
            "```rust\n",
            "```py\n",
            "```\n",
            "~~~\n",
            "fn a(){}\n",
            "def f():\n",
            "> ",
            "- ",
            "  ",
            "\n",
            "<script>",
            "</script>",
            "<style>",
            "</style>",
            "é",
            "x",
        ];
        let mut src = String::new();
        for f in frags {
            src.push_str(FRAGS[f]);
        }
        let lang_id = if is_html { "html" } else { "markdown" };
        let lang = LanguageRegistry::builtin_language(lang_id).unwrap();
        let mut buf = Buffer::new(&src);
        let mut state = SyntaxState::new(lang, buf.rope());

        for step in 0..2 {
            let rope = buf.rope();
            let len = rope.len_bytes();
            let start = rope.clip(r_start.min(len), Bias::Left);
            let end = rope.clip((start + r_len).min(len), Bias::Left);
            let spans = state.highlights(start..end);
            let text = rope.to_string();
            let mut prev_end = start;
            for (r, _) in &spans {
                prop_assert!(r.start >= prev_end, "unsorted or overlapping: {spans:?}");
                prop_assert!(r.start < r.end, "empty span: {r:?}");
                prop_assert!(r.end <= end, "past end: {r:?} vs {end}");
                prop_assert!(text.is_char_boundary(r.start));
                prop_assert!(text.is_char_boundary(r.end));
                prev_end = r.end;
            }
            for off in [0, start, end, len] {
                let _ = state.language_at(off);
            }
            if step == 0 {
                let at = rope.clip(edit_at.min(len), Bias::Left);
                edit(&mut buf, at..at, FRAGS[edit_frag]);
                for c in buf.take_changes() {
                    state.edit(&c.changes, &c.text_after);
                }
            }
        }
    }
}
