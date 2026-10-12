use nv_lsp::document_symbol::{request_params, symbols_from_response, symbols_from_result};
use nv_lsp::lsp::{DocumentSymbolResponse, Position, Range};
use nv_syntax::SymbolKind;
use nv_text::Rope;
use proptest::prelude::*;
use serde_json::json;

fn parse(v: serde_json::Value) -> DocumentSymbolResponse {
    serde_json::from_value(v).unwrap()
}

fn range(a: (u32, u32), b: (u32, u32)) -> serde_json::Value {
    json!({"start": {"line": a.0, "character": a.1}, "end": {"line": b.0, "character": b.1}})
}

#[test]
fn nested_symbols_keep_their_tree_and_offsets() {
    // The emoji is two UTF-16 units and four bytes.
    let text = Rope::from_str("// \u{1F600}\nstruct A {\n  fn b() {}\n}\n");
    let resp = parse(json!([{
        "name": "A", "kind": 23, "detail": "struct",
        "range": range((1, 0), (3, 1)), "selectionRange": range((1, 7), (1, 8)),
        "children": [{
            "name": "b", "kind": 6,
            "range": range((2, 2), (2, 11)), "selectionRange": range((2, 5), (2, 6))
        }]
    }]));
    let symbols = symbols_from_response(resp, &text);
    assert_eq!(symbols.len(), 1);
    let a = &symbols[0];
    assert_eq!((a.name.as_str(), a.kind), ("A", SymbolKind::Struct));
    assert_eq!(a.detail.as_deref(), Some("struct"));
    // Line 1 starts after "// \u{1F600}\n" = 3 + 4 + 1 bytes.
    assert_eq!(a.range, 8..text.len_bytes() - 1);
    assert_eq!(&text.to_string()[a.selection_range.clone()], "A");
    let b = &a.children[0];
    assert_eq!((b.name.as_str(), b.kind), ("b", SymbolKind::Method));
    assert_eq!(&text.to_string()[b.selection_range.clone()], "b");
}

#[test]
fn utf16_columns_after_an_emoji_become_byte_offsets() {
    let text = Rope::from_str("\u{1F600}x\n");
    let resp = parse(json!([{
        "name": "x", "kind": 13,
        "range": range((0, 0), (0, 3)), "selectionRange": range((0, 2), (0, 3))
    }]));
    let s = &symbols_from_response(resp, &text)[0];
    assert_eq!(s.selection_range, 4..5);
    assert_eq!(s.range, 0..5);
}

#[test]
fn flat_symbol_information_is_nested_by_range() {
    let text = Rope::from_str("class A {\n  m() {}\n  n() {}\n}\nfn f() {}\n");
    let loc = |a, b| json!({"uri": "file:///t.rs", "range": range(a, b)});
    let resp = parse(json!([
        {"name": "n", "kind": 6, "location": loc((2, 2), (2, 8))},
        {"name": "f", "kind": 12, "location": loc((4, 0), (4, 9))},
        {"name": "A", "kind": 5, "location": loc((0, 0), (3, 1))},
        {"name": "m", "kind": 6, "location": loc((1, 2), (1, 8))},
    ]));
    let symbols = symbols_from_response(resp, &text);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["A", "f"]);
    let kids: Vec<&str> = symbols[0]
        .children
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(kids, ["m", "n"]);
}

#[test]
fn flat_symbols_with_equal_ranges_are_siblings() {
    // `_asDocumentSymbolTree` nests only when the parent contains the child and the ranges
    // differ.
    let text = Rope::from_str("fn a() {}\n");
    let loc = |a, b| json!({"uri": "file:///t.rs", "range": range(a, b)});
    let resp = parse(json!([
        {"name": "a", "kind": 12, "location": loc((0, 0), (0, 9))},
        {"name": "a2", "kind": 12, "location": loc((0, 0), (0, 9))},
        {"name": "inner", "kind": 13, "location": loc((0, 3), (0, 4))},
    ]));
    let symbols = symbols_from_response(resp, &text);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["a", "a2"]);
    assert!(symbols[0].children.is_empty());
    assert_eq!(symbols[1].children.len(), 1);
}

#[test]
fn bad_ranges_are_clamped_and_empty_names_dropped() {
    let text = Rope::from_str("ab\n");
    let resp = parse(json!([
        {"name": "far", "kind": 13,
         "range": range((0, 0), (99, 99)), "selectionRange": range((40, 0), (40, 3))},
        {"name": "  ", "kind": 5, "range": range((0, 0), (0, 2)),
         "selectionRange": range((0, 0), (0, 2)),
         "children": [{"name": "kept", "kind": 6, "range": range((0, 0), (0, 1)),
                        "selectionRange": range((0, 0), (0, 1))}]},
    ]));
    let symbols = symbols_from_response(resp, &text);
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    // The unnamed class is gone; its child moved up.
    assert_eq!(names, ["far", "kept"]);
    let far = &symbols[0];
    assert_eq!(far.range, 0..text.len_bytes());
    assert!(
        far.range.start <= far.selection_range.start && far.selection_range.end <= far.range.end
    );
}

#[test]
fn the_deprecated_tag_sets_the_flag() {
    let text = Rope::from_str("a b\n");
    let resp = parse(json!([
        {"name": "a", "kind": 12, "tags": [1], "range": range((0, 0), (0, 1)),
         "selectionRange": range((0, 0), (0, 1))},
        {"name": "b", "kind": 12, "range": range((0, 2), (0, 3)),
         "selectionRange": range((0, 2), (0, 3))},
    ]));
    let symbols = symbols_from_response(resp, &text);
    assert!(symbols[0].deprecated);
    assert!(!symbols[1].deprecated);
}

#[test]
fn unknown_kinds_are_properties() {
    let text = Rope::from_str("a\n");
    let resp = parse(
        json!([{"name": "a", "kind": 99, "range": range((0, 0), (0, 1)),
        "selectionRange": range((0, 0), (0, 1))}]),
    );
    assert_eq!(
        symbols_from_response(resp, &text)[0].kind,
        SymbolKind::Property
    );
}

#[test]
fn a_null_or_empty_reply_is_an_empty_outline() {
    let text = Rope::from_str("x\n");
    let null: Option<DocumentSymbolResponse> = serde_json::from_value(json!(null)).unwrap();
    assert!(symbols_from_result(null, &text).is_empty());
    assert!(symbols_from_response(parse(json!([])), &text).is_empty());
}

#[test]
fn the_request_names_the_document() {
    let uri: nv_lsp::lsp::Uri = "file:///t.rs".parse().unwrap();
    assert_eq!(request_params(uri.clone()).text_document.uri, uri);
}

fn arbitrary_json() -> impl Strategy<Value = serde_json::Value> {
    let leaf = prop_oneof![
        Just(json!(null)),
        any::<bool>().prop_map(|b| json!(b)),
        (-5i64..200).prop_map(|n| json!(n)),
        "[a-z ]{0,6}".prop_map(|s| json!(s)),
    ];
    let item = (
        "[a-zA-Z ]{0,6}",
        -2i64..40,
        (0u32..8, 0u32..12, 0u32..8, 0u32..12),
        prop::collection::vec(leaf, 0..2),
    )
        .prop_map(|(name, kind, (a, b, c, d), junk)| {
            json!({"name": name, "kind": kind, "tags": junk,
                "range": range((a, b), (c, d)),
                "selectionRange": range((c, d), (a, b)),
                "location": {"uri": "file:///t", "range": range((a, b), (c, d))},
                "children": []})
        });
    prop::collection::vec(item, 0..6).prop_map(|v| json!(v))
}

proptest! {
    #[test]
    fn any_json_reply_converts_without_panicking(v in arbitrary_json()) {
        let text = Rope::from_str("fn a() {}\n\u{1F600} b\nlast");
        // A value that does not parse is skipped.
        if let Ok(resp) = serde_json::from_value::<DocumentSymbolResponse>(v) {
            let symbols = symbols_from_response(resp, &text);
            fn check(s: &[nv_syntax::Symbol], len: usize) {
                for x in s {
                    assert!(x.range.start <= x.range.end && x.range.end <= len);
                    assert!(x.selection_range.end <= len);
                    check(&x.children, len);
                }
            }
            check(&symbols, text.len_bytes());
        }
    }
}

#[test]
fn positions_are_plain_lsp_values() {
    // Guards the imports above against an unused warning when a test is edited.
    let _ = Range::new(Position::new(0, 0), Position::new(0, 1));
}

#[test]
fn capabilities_advertise_document_symbol() {
    let caps = serde_json::to_value(nv_lsp::client::client_capabilities()).unwrap();
    let d = &caps["textDocument"]["documentSymbol"];
    assert_eq!(d["dynamicRegistration"], json!(true));
    assert_eq!(d["hierarchicalDocumentSymbolSupport"], json!(true));
    assert_eq!(
        d["symbolKind"]["valueSet"].as_array().map(Vec::len),
        Some(26)
    );
    assert_eq!(d["tagSupport"]["valueSet"], json!([1]));
}
