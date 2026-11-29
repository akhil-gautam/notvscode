//! Completion items made suggestions, filtered and ranked as VS Code's `CompletionModel`.
// Highlights are a `Vec` of ranges, often one.
#![allow(clippy::single_range_in_vec_init)]
use nv_lsp::completion::{CompletionModel, Suggestion, parse_response, vscode_kind};
use nv_lsp::fuzzy::FuzzyOptions;
use nv_lsp::lsp::{
    CompletionItem, CompletionItemKind, CompletionList, CompletionResponse, CompletionTextEdit,
    InsertReplaceEdit, InsertTextFormat, Position, Range, TextEdit,
};
use nv_text::Rope;

fn item(label: &str) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        ..CompletionItem::default()
    }
}

fn model(
    rope: &Rope,
    cursor: usize,
    word: std::ops::Range<usize>,
    items: Vec<CompletionItem>,
) -> CompletionModel {
    let items = items
        .into_iter()
        .filter_map(|i| Suggestion::from_lsp(i, rope, cursor, word.clone()))
        .collect();
    CompletionModel::new(items, false, FuzzyOptions::default())
}

fn labels(m: &CompletionModel) -> Vec<&str> {
    m.matches()
        .iter()
        .map(|x| m.items()[x.index].item.label.as_str())
        .collect()
}

#[test]
fn items_without_an_edit_insert_to_the_cursor_or_replace_the_word() {
    let rope = Rope::from_str("let x = conso.log");
    // The cursor after `con`, in the word `conso`.
    let s = Suggestion::from_lsp(item("console"), &rope, 11, 8..13).unwrap();
    assert_eq!(
        (s.insert, s.replace, s.text.as_str()),
        (8..11, 8..13, "console")
    );
    assert!(!s.is_snippet);
    let snippet = CompletionItem {
        insert_text: Some("fn ${1:name}()".into()),
        insert_text_format: Some(InsertTextFormat::SNIPPET),
        ..item("fn")
    };
    let s = Suggestion::from_lsp(snippet, &rope, 11, 8..13).unwrap();
    assert_eq!((s.text.as_str(), s.is_snippet), ("fn ${1:name}()", true));
}

#[test]
fn text_edits_give_the_ranges_and_bad_ones_drop_the_item() {
    let rope = Rope::from_str("aé.b\nnext");
    let r = |a: u32, b: u32| Range::new(Position::new(0, a), Position::new(0, b));
    let edit = CompletionItem {
        text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
            r(3, 4),
            "bee".into(),
        ))),
        ..item("bee")
    };
    // UTF-16 column 3 is byte 4 (é is two bytes).
    let s = Suggestion::from_lsp(edit, &rope, 5, 5..5).unwrap();
    assert_eq!(
        (s.insert.clone(), s.replace.clone(), s.text.as_str()),
        (4..5, 4..5, "bee")
    );
    let both = CompletionItem {
        text_edit: Some(CompletionTextEdit::InsertAndReplace(InsertReplaceEdit {
            new_text: "x".into(),
            insert: r(3, 4),
            replace: r(3, 4),
        })),
        ..item("x")
    };
    assert!(Suggestion::from_lsp(both, &rope, 5, 5..5).is_some());
    let apart = CompletionItem {
        text_edit: Some(CompletionTextEdit::InsertAndReplace(InsertReplaceEdit {
            new_text: "x".into(),
            insert: r(3, 4),
            replace: r(2, 4),
        })),
        ..item("x")
    };
    assert_eq!(Suggestion::from_lsp(apart, &rope, 5, 5..5), None);
    let two_lines = CompletionItem {
        text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
            Range::new(Position::new(0, 0), Position::new(1, 1)),
            "x".into(),
        ))),
        ..item("x")
    };
    assert_eq!(Suggestion::from_lsp(two_lines, &rope, 5, 5..5), None);
    assert_eq!(Suggestion::from_lsp(item(""), &rope, 5, 5..5), None);
}

#[test]
fn filtering_ranks_by_score_then_the_servers_order() {
    let rope = Rope::from_str("cons");
    let mut m = model(
        &rope,
        4,
        0..4,
        vec![
            item("ArrayBufferConstructor"),
            item("console"),
            item("Console"),
            item("other"),
        ],
    );
    m.filter(&rope, 4);
    assert_eq!(labels(&m), ["console", "Console", "ArrayBufferConstructor"]);
    assert_eq!(m.matches()[0].word, "cons");
    assert_eq!(m.matches()[0].highlights(), vec![0..4]);
}

#[test]
fn an_empty_word_matches_everything_in_sort_text_order() {
    let rope = Rope::from_str("x.");
    let sorted = |label: &str, sort: &str| CompletionItem {
        sort_text: Some(sort.into()),
        ..item(label)
    };
    let mut m = model(
        &rope,
        2,
        2..2,
        vec![
            sorted("b", "2"),
            sorted("a", "3"),
            sorted("c", "1"),
            item("B"),
            item("A"),
        ],
    );
    m.filter(&rope, 2);
    // `sortText` orders where both have one; otherwise the label does.
    assert_eq!(labels(&m), ["A", "B", "c", "b", "a"]);
    // That is no total order (here z < m < a < z); it sorts all the same.
    let mut m = model(
        &rope,
        2,
        2..2,
        vec![sorted("z", "1"), item("m"), sorted("a", "2")],
    );
    assert_eq!(m.filter(&rope, 2).len(), 3);
}

#[test]
fn the_filter_text_scores_and_the_label_is_highlighted() {
    let rope = Rope::from_str("get");
    let with_filter = CompletionItem {
        filter_text: Some("getter".into()),
        ..item("value: getter")
    };
    let mut m = model(&rope, 3, 0..3, vec![with_filter, item("unrelated")]);
    m.filter(&rope, 3);
    assert_eq!(labels(&m), ["value: getter"]);
    assert_eq!(m.matches()[0].highlights(), vec![7..10]);
}

#[test]
fn typing_refilters_and_whitespace_before_the_word_is_skipped() {
    let mut rope = Rope::from_str("fo");
    let mut m = model(&rope, 2, 0..2, vec![item("foo"), item("fab"), item("bar")]);
    m.filter(&rope, 2);
    assert_eq!(labels(&m), ["foo"]);
    rope.insert(2, "x").unwrap();
    assert!(m.filter(&rope, 3).is_empty());
    // A range starting at whitespace: the pattern starts after it.
    let rope = Rope::from_str("  ba");
    let mut m = model(&rope, 4, 0..4, vec![item("bar"), item("foo")]);
    m.filter(&rope, 4);
    assert_eq!(labels(&m), ["bar"]);
    let rope = Rope::from_str("  ");
    let mut m = model(&rope, 2, 0..2, vec![item("bar"), item("foo")]);
    m.filter(&rope, 2);
    assert_eq!(labels(&m), ["bar", "foo"]);
}

#[test]
fn a_preselected_item_among_the_best_is_selected() {
    let rope = Rope::from_str("");
    let pre = CompletionItem {
        preselect: Some(true),
        ..item("b")
    };
    let mut m = model(&rope, 0, 0..0, vec![item("a"), pre]);
    m.filter(&rope, 0);
    assert_eq!(m.selection(), 1);
    let rope = Rope::from_str("a");
    let pre = CompletionItem {
        preselect: Some(true),
        ..item("ab")
    };
    let mut m = model(&rope, 1, 0..1, vec![item("a"), pre]);
    m.filter(&rope, 1);
    assert_eq!(labels(&m), ["a", "ab"]);
    assert_eq!(m.selection(), 0, "not among the best scored");
}

#[test]
fn a_reply_says_whether_the_list_is_incomplete_and_kinds_map_to_vs_code() {
    let rope = Rope::from_str("");
    let list = CompletionResponse::List(CompletionList {
        is_incomplete: true,
        items: vec![item("a"), item("")],
    });
    let (items, incomplete) = Suggestion::from_response(list, &rope, 0, 0..0);
    assert_eq!((items.len(), incomplete), (1, true));
    assert_eq!(vscode_kind(Some(CompletionItemKind::METHOD)), 0);
    assert_eq!(vscode_kind(Some(CompletionItemKind::SNIPPET)), 28);
    assert_eq!(vscode_kind(None), 9);
}

#[test]
fn item_defaults_fill_in_what_items_leave_out() {
    let reply = serde_json::json!({
        "isIncomplete": true,
        "itemDefaults": {
            "editRange": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 2}},
            "insertTextFormat": 2,
            "commitCharacters": ["."],
            "data": {"from": "defaults"}
        },
        "items": [
            {"label": "alpha", "textEditText": "alpha($1)"},
            {"label": "beta", "data": 7, "insertTextFormat": 1},
            {"label": 5},
        ]
    });
    let Some(CompletionResponse::List(list)) = parse_response(reply) else {
        panic!("a list")
    };
    assert!(list.is_incomplete);
    assert_eq!(list.items.len(), 2, "the bad item is dropped");
    let (a, b) = (&list.items[0], &list.items[1]);
    let range = Range::new(Position::new(0, 0), Position::new(0, 2));
    assert_eq!(
        a.text_edit,
        Some(CompletionTextEdit::Edit(TextEdit::new(
            range,
            "alpha($1)".into()
        )))
    );
    assert_eq!(a.insert_text_format, Some(InsertTextFormat::SNIPPET));
    assert_eq!(a.commit_characters, Some(vec![".".to_string()]));
    assert_eq!(b.data, Some(serde_json::json!(7)));
    assert_eq!(b.insert_text_format, Some(InsertTextFormat::PLAIN_TEXT));
    assert_eq!(
        b.text_edit,
        Some(CompletionTextEdit::Edit(TextEdit::new(
            range,
            "beta".into()
        )))
    );
    let insert_replace = serde_json::json!({
        "items": [{"label": "x"}],
        "itemDefaults": {"editRange": {
            "insert": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            "replace": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 2}}
        }}
    });
    let Some(CompletionResponse::List(list)) = parse_response(insert_replace) else {
        panic!("a list")
    };
    assert!(matches!(
        list.items[0].text_edit,
        Some(CompletionTextEdit::InsertAndReplace(_))
    ));
    let array = parse_response(serde_json::json!([{"label": "a"}]));
    assert!(
        matches!(array, Some(CompletionResponse::List(l)) if l.items.len() == 1 && !l.is_incomplete)
    );
    assert_eq!(parse_response(serde_json::json!(null)), None);
}

#[test]
fn graceful_matching_counts_the_list_being_filtered() {
    // 2100 items, only one with an `f`: after typing `f` the list has one item, so the next
    // keystroke is filtered gracefully (`fro` still finds `format`), as `r.length > 2e3` in
    // VS Code looks at the list being filtered.
    let mut items: Vec<CompletionItem> = (0..2100).map(|i| item(&format!("item{i}"))).collect();
    items.push(item("format"));
    let rope = Rope::from_str("fro");
    let mut m = model(&rope, 3, 0..3, items);
    assert_eq!(m.filter(&rope, 0).len(), 2101, "nothing typed yet");
    assert_eq!(m.filter(&rope, 1).len(), 1);
    assert_eq!(m.filter(&rope, 3).len(), 1, "`fro` is a typo of `for`");
    // Backing up starts from the whole list again; the list is too long to be graceful.
    assert_eq!(m.filter(&rope, 0).len(), 2101);
    assert_eq!(m.filter(&rope, 3).len(), 0);
}

#[test]
fn a_filter_text_that_differs_from_the_label_only_by_case_is_the_label() {
    let rope = Rope::from_str("fo");
    let with_filter = CompletionItem {
        filter_text: Some("foo".into()),
        ..item("Foo")
    };
    let mut m = model(&rope, 2, 0..2, vec![with_filter]);
    let hit = m.filter(&rope, 2)[0].clone();
    // The same score and highlights as scoring the label alone.
    let rope2 = Rope::from_str("fo");
    let mut plain = model(&rope2, 2, 0..2, vec![item("foo")]);
    assert_eq!(hit.score, plain.filter(&rope2, 2)[0].score);
}

#[test]
fn snippet_order_top_bottom_inline() {
    use nv_lsp::completion::SnippetOrder;

    let rope = Rope::from_str("");
    let mk = |label: &str, kind: CompletionItemKind, sort: &str| CompletionItem {
        kind: Some(kind),
        sort_text: Some(sort.into()),
        ..item(label)
    };
    let items = vec![
        mk("aaa", CompletionItemKind::FUNCTION, "1"),
        mk("bbb", CompletionItemKind::SNIPPET, "2"),
        mk("ccc", CompletionItemKind::METHOD, "3"),
    ];
    let mut m = model(&rope, 0, 0..0, items);
    assert_eq!(m.snippet_order, SnippetOrder::Inline);

    let names = |m: &mut CompletionModel, rope: &Rope, cur: usize| -> Vec<String> {
        let hits = m.filter(rope, cur).to_vec();
        hits.iter()
            .map(|h| m.items()[h.index].item.label.clone())
            .collect()
    };

    assert_eq!(names(&mut m, &rope, 0), ["aaa", "bbb", "ccc"]);
    m.snippet_order = SnippetOrder::Top;
    assert_eq!(names(&mut m, &rope, 0), ["bbb", "aaa", "ccc"]);
    m.snippet_order = SnippetOrder::Bottom;
    assert_eq!(names(&mut m, &rope, 0), ["aaa", "ccc", "bbb"]);

    // With word "b" over Function "b" and Snippet "xa_b" (worse score, word-start match on `_b`):
    let rope_b = Rope::from_str("b");
    let items2 = vec![
        mk("b", CompletionItemKind::FUNCTION, "1"),
        mk("xa_b", CompletionItemKind::SNIPPET, "2"),
    ];
    let mut m2 = model(&rope_b, 1, 0..1, items2);
    assert_eq!(names(&mut m2, &rope_b, 1), ["b", "xa_b"]);
    m2.snippet_order = SnippetOrder::Bottom;
    assert_eq!(names(&mut m2, &rope_b, 1), ["b", "xa_b"]);
    m2.snippet_order = SnippetOrder::Top;
    assert_eq!(names(&mut m2, &rope_b, 1), ["xa_b", "b"]);
}
