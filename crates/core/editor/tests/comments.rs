//! Line and block comments (VS Code 1.143.0 `LineCommentCommand` `C1e`, `BlockCommentCommand`
//! `BZ`, the action `TSt`).
// `insert_snippet` takes one range per cursor: `&[0..0]` is one cursor.
#![allow(clippy::single_range_in_vec_init)]
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor_with, exec, marked},
};
use proptest::prelude::*;

const COMMENT: &str = "editor.action.commentLine";
const ADD: &str = "editor.action.addCommentLine";
const REMOVE: &str = "editor.action.removeCommentLine";
const BLOCK: &str = "editor.action.blockComment";

fn rust(marked: &str) -> Editor {
    editor_with(marked, Some("rust"), EditorOptions::default())
}
fn lang(marked: &str, id: &str) -> Editor {
    editor_with(marked, Some(id), EditorOptions::default())
}
fn run_in(marked: &str, id: Option<&str>, command: &str) -> String {
    let mut ed = editor_with(marked, id, EditorOptions::default());
    exec(&mut ed, command)
}

#[test]
fn toggle_adds_a_comment_and_a_space_at_the_indentation() {
    assert_eq!(exec(&mut rust("fn a|() {}"), COMMENT), "// fn a|() {}");
    assert_eq!(exec(&mut rust("    fn a|()"), COMMENT), "    // fn a|()");
    // Pre-audit T7-11: `trackSelection` gives a non-empty selection NeverGrows stickiness,
    // so the token goes before it.
    assert_eq!(exec(&mut rust("«fn|»"), COMMENT), "// «fn|»");
    assert_eq!(exec(&mut rust("|fn"), COMMENT), "// |fn");
}

#[test]
fn toggle_removes_the_comment_and_one_space() {
    assert_eq!(exec(&mut rust("// fn a|()"), COMMENT), "fn a|()");
    assert_eq!(exec(&mut rust("//fn a|()"), COMMENT), "fn a|()");
    assert_eq!(exec(&mut rust("    //  x|"), COMMENT), "     x|");
}

#[test]
fn mixed_lines_get_commented_then_all_commented_get_uncommented() {
    assert_eq!(exec(&mut rust("«// a\nb|»"), COMMENT), "// «// a\n// b|»");
    assert_eq!(exec(&mut rust("«// a\n// b|»"), COMMENT), "«a\nb|»");
}

#[test]
fn lines_are_aligned_to_the_shallowest_tab_stop() {
    let mut ed = rust("«        a\n      b|»");
    exec(&mut ed, COMMENT);
    assert_eq!(ed.text(), "    //     a\n    //   b");
    let mut ed = rust("«\ta\n    b|»");
    exec(&mut ed, COMMENT);
    assert_eq!(ed.text(), "\t// a\n    // b");
}

#[test]
fn the_insertion_column_rounds_to_the_indent_size() {
    // Pre-audit T7-09: `_normalizeInsertionPoint` uses `indentSize` for the tab advance and
    // the round-down, not the tab size.
    let opts = EditorOptions {
        tab_size: 4,
        indent_size: Some(2),
        ..EditorOptions::default()
    };
    let mut ed = editor_with("«   a\n     b|»", Some("rust"), opts.clone());
    exec(&mut ed, COMMENT);
    assert_eq!(ed.text(), "  //  a\n  //    b");
    // A tab advances to the next multiple of the indent size (2), not of the tab size.
    let mut ed = editor_with("«\t a\n    b|»", Some("rust"), opts);
    exec(&mut ed, COMMENT);
    assert_eq!(ed.text(), "\t//  a\n  //   b");
}

#[test]
fn blank_lines_are_skipped_unless_all_are_blank() {
    let mut ed = rust("«a\n\n  \nb|»");
    exec(&mut ed, COMMENT);
    assert_eq!(ed.text(), "// a\n\n  \n// b");
    assert_eq!(exec(&mut rust("|"), COMMENT), "// |");
    assert_eq!(exec(&mut rust("a\n|\nb"), COMMENT), "a\n// |\nb");
}

#[test]
fn only_space_and_tab_make_a_line_blank() {
    // Pre-audit T7-07: `firstNonWhitespaceIndex` counts space and tab only.
    assert_eq!(exec(&mut rust("\u{a0}a|"), COMMENT), "// \u{a0}a|");
}

#[test]
fn ignore_empty_lines_false_comments_blank_lines() {
    let opts = EditorOptions {
        comments_ignore_empty_lines: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("«a\n\nb|»", Some("rust"), opts);
    assert_eq!(exec(&mut ed, COMMENT), "// «a\n// \n// b|»");
}

#[test]
fn insert_space_false_drops_the_space_both_ways() {
    let opts = EditorOptions {
        comments_insert_space: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a|", Some("rust"), opts.clone());
    assert_eq!(exec(&mut ed, COMMENT), "//a|");
    let mut ed = editor_with("// a|", Some("rust"), opts);
    assert_eq!(exec(&mut ed, COMMENT), " a|");
}

#[test]
fn a_selection_ending_at_column_one_leaves_the_next_line_alone() {
    assert_eq!(exec(&mut rust("«a\nb\n|»c"), COMMENT), "// «a\n// b\n|»c");
}

#[test]
fn add_and_remove_are_not_toggles() {
    assert_eq!(exec(&mut rust("// a|"), ADD), "// // a|");
    assert_eq!(exec(&mut rust("«// a\nb|»"), REMOVE), "«a\nb|»");
    assert_eq!(exec(&mut rust("a|"), REMOVE), "a|");
}

#[test]
fn two_cursors_on_one_line_comment_it_once() {
    assert_eq!(exec(&mut rust("a|b|c"), COMMENT), "// a|b|c");
    assert_eq!(exec(&mut rust("a|\nb|"), COMMENT), "// a|\n// b|");
    // A selection ending on the line the next one starts on owns that line.
    assert_eq!(exec(&mut rust("«a\nb|»c|"), COMMENT), "// «a\n// b|»c|");
}

#[test]
fn html_css_and_xml_fall_back_to_block_comments() {
    let mut ed = lang("<p>|hi</p>", "html");
    assert_eq!(exec(&mut ed, COMMENT), "<!-- <p>|hi</p> -->");
    assert_eq!(exec(&mut ed, COMMENT), "<p>|hi</p>");
    assert_eq!(run_in("|", Some("html"), COMMENT), "<!-- | -->");
    assert_eq!(
        run_in("a { colo|r: red }", Some("css"), COMMENT),
        "/* a { colo|r: red } */"
    );
    assert_eq!(run_in("|", Some("css"), COMMENT), "/* | */");
    assert_eq!(
        run_in("<a>|t</a>", Some("xml"), COMMENT),
        "<!-- <a>|t</a> -->"
    );
    // Pre-audit T7-21: Markdown has only a block comment.
    assert_eq!(run_in("# T|x", Some("markdown"), COMMENT), "<!-- # T|x -->");
    assert_eq!(run_in("a|", None, COMMENT), "a|");
}

#[test]
fn the_fallback_removes_a_comment_around_a_cursor_right_after_its_start() {
    // Pre-audit T7-14: the search mixes 1-based columns with string indexes; the spaces
    // next to the tokens go with them whatever `insertSpace` says.
    assert_eq!(run_in("<!--| x -->", Some("html"), COMMENT), "|x");
    let opts = EditorOptions {
        comments_insert_space: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("<!--| x -->", Some("html"), opts);
    assert_eq!(exec(&mut ed, COMMENT), "|x");
}

#[test]
fn block_comment_command() {
    let mut ed = rust("«foo|»");
    assert_eq!(exec(&mut ed, BLOCK), "/* «foo|» */");
    assert_eq!(exec(&mut ed, BLOCK), "«foo|»");
    let mut ed = rust("fo|o");
    assert_eq!(exec(&mut ed, BLOCK), "fo/* | */o");
    assert_eq!(exec(&mut ed, BLOCK), "fo|o");
    assert_eq!(exec(&mut rust("«a\nb|»"), BLOCK), "/* «a\nb|» */");
    assert_eq!(run_in("a|", Some("yaml"), BLOCK), "a|");
}

#[test]
fn block_comment_details_pinned_by_the_pre_audit() {
    // T7-16: an empty selection always gets two spaces, even without `insertSpace`.
    let opts = EditorOptions {
        comments_insert_space: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("fo|o", Some("rust"), opts);
    assert_eq!(exec(&mut ed, BLOCK), "fo/* | */o");
    // T7-17: the selection afterwards is always forward.
    assert_eq!(exec(&mut rust("«|foo»"), BLOCK), "/* «foo|» */");
}

#[test]
fn overlapping_block_comment_tokens_stay_inside_their_line() {
    // VS Code 1.143.0 `Range` (`J`, WB 474695) swaps reversed ends, and each delete is
    // clamped to its own line (`validateRange`), so overlapping tokens never eat the line
    // break or the next line.
    assert_eq!(run_in("<!-->|\nab", Some("html"), COMMENT), "--|\nab");
    assert_eq!(run_in("<!--->|\nab", Some("html"), COMMENT), "-|\nab");
    assert_eq!(
        run_in("x src/*/|\nnext", Some("rust"), BLOCK),
        "x sr«*|»\nnext"
    );
}

#[test]
fn line_comment_command_majors_follow_document_order() {
    // VS Code 1.143.0 `TSt.run` (WB 2944765) sorts selections in document order before
    // pushing commands, so when two commands' operations overlap the document-earlier
    // selection wins even when the document-later selection is the primary.
    let mut ed = lang("«<!-- a\n<|»«!-- b -->\nc‖»", "html");
    assert_eq!(exec(&mut ed, COMMENT), "«a\n<|»!-- b\nc");
    assert_eq!(ed.selections().len(), 1);
}

#[test]
fn overlapping_block_comments_drop_the_later_selection() {
    // Two selections whose tokens are found around the same comment: both remove the same
    // tokens, the operations overlap, and `executeCommands` drops the later one (pre-audit
    // R1). The primary's command stays and selects the uncommented text.
    let mut ed = rust("/* a‖b|c */");
    assert_eq!(exec(&mut ed, BLOCK), "«abc|»");
    assert_eq!(ed.selections().len(), 1);
}

#[test]
fn every_comment_command_is_one_undo_step() {
    for (before, id) in [
        ("«a\nb|»", COMMENT),
        ("a|", ADD),
        ("// a|", REMOVE),
        ("«a|»", BLOCK),
    ] {
        let mut ed = rust(before);
        let after = exec(&mut ed, id);
        assert_ne!(after, before, "{id}");
        assert_eq!(exec(&mut ed, "undo"), before, "undo {id}");
        assert_eq!(exec(&mut ed, "redo"), after, "redo {id}");
    }
}

#[test]
fn block_comment_variables_resolve_in_snippets() {
    for (id, want) in [("rust", "/* x */"), ("html", "<!-- x -->")] {
        let mut ed = lang("|", id);
        ed.insert_snippet(
            "${BLOCK_COMMENT_START} x ${BLOCK_COMMENT_END}",
            &[0..0],
            &|_| None,
        )
        .unwrap();
        assert_eq!(ed.text(), want, "{id}");
    }
}

#[test]
fn fold_rows_and_languages_agree_on_the_block_comment_start() {
    // Pre-audit T7-23: two tables hold the start token; they must not drift.
    let reg = nv_syntax::LanguageRegistry::builtin();
    for row in nv_editor::folding::FOLD_LANGUAGES {
        let Some(lang) = reg.by_id(row.id) else {
            continue;
        };
        assert_eq!(
            row.block_comment_start,
            lang.config.block_comment.map(|(s, _)| s),
            "{}",
            row.id
        );
    }
}

fn doc() -> impl Strategy<Value = String> {
    let line = (
        prop::collection::vec(prop::sample::select(vec![' ', '\t']), 0..=6),
        prop::collection::vec(prop::sample::select(vec!['a', 'b', ';', 'x', ' ']), 0..=8),
    )
        .prop_map(|(ws, body)| {
            let ws: String = ws.into_iter().collect();
            let body: String = body.into_iter().collect();
            format!("{ws}{body}")
        });
    prop::collection::vec(line, 1..=8).prop_map(|lines| lines.join("\n"))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn add_then_remove_restores_the_text(text in doc(), tab in 1u32..=8) {
        let opts = EditorOptions { tab_size: tab, ..EditorOptions::default() };
        // The alphabet has no DSL marks, so the text needs no escaping.
        let mut ed = editor_with(&format!("{text}|"), Some("rust"), opts);
        exec(&mut ed, "editor.action.selectAll");
        exec(&mut ed, ADD);
        exec(&mut ed, REMOVE);
        prop_assert_eq!(ed.text(), text, "{}", marked(&ed));
    }
}

#[test]
fn block_comment_start_clamp_keeps_edits_on_their_own_line() {
    // B-1 pin: tokens on a later row whose start token begins at column 0 would delete
    // the previous line's break without `.max(s_line.start)`. Expected text from VS Code
    // 1.143.0's model (`Range` swap + `validateRange` per line): "ab\n--", "a\n*", and
    // their CRLF forms.
    assert_eq!(run_in("ab\n<!-->|", Some("html"), COMMENT), "ab\n--|");
    assert_eq!(run_in("a\n/*/|", Some("rust"), BLOCK), "a\n«*|»");
    assert_eq!(run_in("ab\r\n<!-->|", Some("html"), COMMENT), "ab\r\n--|");
    assert_eq!(run_in("a\r\n/*/|", Some("rust"), BLOCK), "a\r\n«*|»");
}
