// `insert_snippet` takes one range per cursor: `&[0..0]` is one cursor.
#![allow(clippy::single_range_in_vec_init)]
use nv_editor::snippet::{Marker, Snippet, escape};
use nv_editor::{
    EditorOptions, SnippetPlaceholder,
    testing::{editor, editor_with, exec, marked, type_into},
};

fn text(template: &str) -> String {
    Snippet::parse(template, true).text()
}

/// Each placeholder's index and the text it covers.
fn spans(template: &str) -> Vec<(u32, String)> {
    let s = Snippet::parse(template, true);
    let t = s.text();
    s.spans()
        .into_iter()
        .map(|p| (p.index, t[p.range].to_string()))
        .collect()
}

#[test]
fn tabstops_placeholders_choices_and_a_final_tabstop() {
    assert_eq!(text("fn ${1:name}($2) {\n\t$0\n}"), "fn name() {\n\t\n}");
    assert_eq!(
        spans("fn ${1:name}($2) {$0}"),
        vec![(1, "name".into()), (2, String::new()), (0, String::new())]
    );
    // No `$0`: one is added at the end, when there are placeholders.
    assert_eq!(spans("a${1:b}c"), vec![(1, "b".into()), (0, String::new())]);
    assert!(spans("plain").is_empty());
    assert_eq!(text("${1|one,two,three|}"), "one");
    // Nested placeholders, outer first.
    assert_eq!(
        spans("${1:outer ${2:inner}}"),
        vec![
            (1, "outer inner".into()),
            (2, "inner".into()),
            (0, String::new())
        ]
    );
}

#[test]
fn escapes_and_malformed_syntax_are_text() {
    assert_eq!(text(r"\$1 \} \\ $"), r"$1 } \ $");
    assert_eq!(text("${1:unclosed"), "${1:unclosed");
    assert_eq!(text("${|x|}"), "${|x|}");
    assert_eq!(text("price: $ 5"), "price: $ 5");
    assert_eq!(escape("a$b}c\\"), r"a\$b\}c\\");
    assert_eq!(text(&escape("${1:x}")), "${1:x}");
}

#[test]
fn the_first_placeholder_with_text_gives_it_to_its_mirrors() {
    assert_eq!(text("${1:foo} = $1; ${1:bar}"), "foo = foo; foo");
    assert_eq!(text("$1 ${1:x}"), "x x");
    // An index is expanded once inside itself (VS Code's recursion guard).
    assert_eq!(text("${1:a$1}"), "aa");
}

#[test]
fn variables_resolve_or_keep_their_default_and_transforms_apply() {
    let mut s = Snippet::parse(
        "$TM_FILENAME ${TM_FILENAME_BASE:x} ${UNKNOWN:dflt} ${NOPE} ${TM_FILENAME/(.*)\\.rs/${1:/upcase}/}",
        true,
    );
    s.resolve_variables(&|name| match name {
        "TM_FILENAME" => Some("main.rs".into()),
        _ => None,
    });
    assert_eq!(s.text(), "main.rs x dflt  MAIN");
    assert!(matches!(s.children[0], Marker::Variable(_)));
    let mut s = Snippet::parse("${V/(a)|(b)/${1:+A}${2:?B:-}/g}", true);
    s.resolve_variables(&|_| Some("abc".into()));
    assert_eq!(s.text(), "A-Bc");
    let mut s = Snippet::parse("${V/(\\w+)/${1:/pascalcase}/}", true);
    s.resolve_variables(&|_| Some("foo_bar".into()));
    assert_eq!(s.text(), "FooBar");
}

#[test]
fn tab_walks_the_placeholders_and_the_final_tabstop_ends_snippet_mode() {
    let mut ed = editor("x|");
    ed.insert_snippet("(${1:a}, ${2:b})$0", &[1..1], &|_| None)
        .unwrap();
    assert_eq!(marked(&ed), "x(«a|», b)");
    assert!(ed.in_snippet_mode());
    assert!(!ed.has_prev_tabstop());
    assert_eq!(
        ed.snippet_placeholders(),
        vec![
            SnippetPlaceholder {
                range: 2..3,
                is_final: false
            },
            SnippetPlaceholder {
                range: 5..6,
                is_final: false
            },
            SnippetPlaceholder {
                range: 7..7,
                is_final: true
            },
        ]
    );
    // Typing replaces the placeholder, which grows with it.
    assert_eq!(type_into(&mut ed, "first"), "x(first|, b)");
    assert!(ed.in_snippet_mode());
    assert_eq!(
        exec(&mut ed, "jumpToNextSnippetPlaceholder"),
        "x(first, «b|»)"
    );
    assert!(ed.has_prev_tabstop());
    assert_eq!(
        exec(&mut ed, "jumpToPrevSnippetPlaceholder"),
        "x(«first|», b)"
    );
    exec(&mut ed, "jumpToNextSnippetPlaceholder");
    assert_eq!(
        exec(&mut ed, "jumpToNextSnippetPlaceholder"),
        "x(first, b)|"
    );
    assert!(!ed.in_snippet_mode());
    assert!(ed.snippet_placeholders().is_empty());
}

#[test]
fn mirrors_are_edited_together_and_undo_takes_back_the_snippet() {
    let mut ed = editor("|");
    ed.insert_snippet("let ${1:v} = 1; use($1);", &[0..0], &|_| None)
        .unwrap();
    assert_eq!(marked(&ed), "let «v‖» = 1; use(«v|»);");
    assert_eq!(type_into(&mut ed, "ab"), "let ab‖ = 1; use(ab|);");
    exec(&mut ed, "undo");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "");
}

#[test]
fn a_cursor_moved_out_of_the_placeholders_or_escape_ends_snippet_mode() {
    let mut ed = editor("|");
    ed.insert_snippet("${1:a} ${2:b} c", &[0..0], &|_| None)
        .unwrap();
    assert!(ed.in_snippet_mode());
    exec(&mut ed, "cursorEnd");
    assert!(!ed.in_snippet_mode(), "the line end is in no placeholder");
    let mut ed = editor("|");
    ed.insert_snippet("${1:a} ${2:b}", &[0..0], &|_| None)
        .unwrap();
    exec(&mut ed, "leaveSnippet");
    assert!(!ed.in_snippet_mode());
    assert_eq!(marked(&ed), "«a|» b");
}

#[test]
fn a_placeholder_whose_text_was_deleted_is_skipped() {
    let mut ed = editor("|");
    ed.insert_snippet("${1:a}-${2:b}-${3:c}", &[0..0], &|_| None)
        .unwrap();
    exec(&mut ed, "jumpToNextSnippetPlaceholder");
    exec(&mut ed, "deleteLeft");
    assert_eq!(marked(&ed), "a-|-c");
    exec(&mut ed, "jumpToNextSnippetPlaceholder");
    assert_eq!(
        exec(&mut ed, "jumpToPrevSnippetPlaceholder"),
        "«a|»--c",
        "the emptied `b` is skipped"
    );
}

#[test]
fn lines_take_the_insertion_lines_indentation_and_the_editors_indent_unit() {
    let mut ed = editor("    |");
    ed.insert_snippet("if x {\n\t$0\n}", &[4..4], &|_| None)
        .unwrap();
    assert_eq!(marked(&ed), "    if x {\n        |\n    }");
    let options = EditorOptions {
        insert_spaces: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("\t|", None, options);
    ed.insert_snippet("a\n    b$0", &[1..1], &|_| None).unwrap();
    assert_eq!(marked(&ed), "\ta\n\t\tb|");
}

#[test]
fn every_cursor_gets_the_snippet_and_tab_moves_them_together() {
    let mut ed = editor("|\n|");
    ed.insert_snippet("f(${1:x})$0", &[0..0, 1..1], &|_| None)
        .unwrap();
    assert_eq!(marked(&ed), "f(«x‖»)\nf(«x|»)");
    assert_eq!(
        exec(&mut ed, "jumpToNextSnippetPlaceholder"),
        "f(x)‖\nf(x)|"
    );
}

#[test]
fn selection_variables_come_from_the_editor() {
    let mut ed = editor("«word|»");
    ed.insert_snippet("[${TM_SELECTED_TEXT}] $TM_LINE_NUMBER", &[0..4], &|_| None)
        .unwrap();
    assert_eq!(ed.text(), "[word] 1");
}

#[test]
fn a_transform_applies_when_its_placeholder_is_left() {
    let mut ed = editor("|");
    ed.insert_snippet("${1:name} ${1/(.*)/${1:/upcase}/}$0", &[0..0], &|_| None)
        .unwrap();
    type_into(&mut ed, "abc");
    assert_eq!(exec(&mut ed, "jumpToNextSnippetPlaceholder"), "abc ABC|");
}

#[test]
fn a_choice_is_reported_while_its_placeholder_is_current() {
    let mut ed = editor("|");
    ed.insert_snippet("${1|yes,no|}$0", &[0..0], &|_| None)
        .unwrap();
    assert_eq!(
        ed.snippet_choice(),
        Some((vec!["yes".to_string(), "no".to_string()], 0..3))
    );
}

#[test]
fn any_text_parses_without_panicking() {
    let pieces = [
        "$", "{", "}", ":", "|", ",", "/", "\\", "1", "0", "a", "_", "é", "+", "-", "?", " ", "\n",
        "${1:", "${a/", "${1|",
    ];
    let mut seed = 11u64;
    for _ in 0..2000 {
        let mut t = String::new();
        for _ in 0..12 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            t.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        let mut s = Snippet::parse(&t, true);
        s.resolve_variables(&|_| Some("v".into()));
        let text = s.text();
        for p in s.spans() {
            assert!(p.range.end <= text.len(), "{t:?}");
        }
        let mut ed = editor("|");
        ed.insert_snippet(&t, &[0..0], &|_| None).unwrap();
    }
}

#[test]
fn absurd_nesting_is_inserted_as_plain_text_instead_of_overflowing_the_stack() {
    let n = 200_000;
    let t = format!("{}x{}", "${1:".repeat(n), "}".repeat(n));
    let s = Snippet::parse(&t, true);
    assert_eq!(s.text(), t, "the raw text, not a tree");
    assert!(s.spans().is_empty());
    let mut ed = editor("|");
    ed.insert_snippet(&t, &[0..0], &|_| None).unwrap();
    assert_eq!(ed.rope().to_string(), t);
    // Variables nest the same way.
    let t = format!("{}x{}", "${A:".repeat(n), "}".repeat(n));
    assert_eq!(Snippet::parse(&t, false).text(), t);
}

#[test]
fn nesting_within_the_cap_still_parses() {
    let n = 50;
    let open: String = (1..=n).map(|i| format!("${{{i}:")).collect();
    let t = format!("{open}x{}", "}".repeat(n));
    let s = Snippet::parse(&t, false);
    assert_eq!(s.text(), "x");
    assert_eq!(s.spans().len(), n);
}

#[test]
fn a_doubling_mirror_chain_is_plain_text() {
    // Each level mirrors the one before twice: 2^40 markers if expanded.
    let mut t = String::from("${1:x}");
    for i in 2..=40 {
        let before = i - 1;
        t.push_str(&format!("${{{i}:${before}${before}}}"));
    }
    let s = Snippet::parse(&t, true);
    assert_eq!(s.text(), t);
    let mut ed = editor("|");
    ed.insert_snippet(&t, &[0..0], &|_| None).unwrap();
    assert_eq!(ed.rope().to_string(), t);
    // A modest chain still expands.
    let small = "${1:ab}${2:$1$1}${3:$2$2}";
    assert_eq!(Snippet::parse(small, false).text(), "ab".repeat(1 + 2 + 4));
}

#[test]
fn a_huge_snippet_is_plain_text() {
    let t = format!("${{1:{}}}", "a".repeat(2 * 1024 * 1024));
    assert_eq!(Snippet::parse(&t, true).text(), t);
}

#[test]
fn a_joined_snippet_undoes_with_the_edits_before_it() {
    let mut ed = editor("ab|");
    ed.push_undo_stop();
    ed.apply_edits(&[nv_text::TextEdit {
        range: 0..0,
        new_text: "use x;\n".into(),
    }])
    .unwrap();
    ed.insert_snippet_joined("cd", &[9..9], &|_| None).unwrap();
    assert_eq!(ed.rope().to_string(), "use x;\nabcd");
    exec(&mut ed, "undo");
    assert_eq!(ed.rope().to_string(), "ab");
}

#[test]
fn a_joined_snippet_after_an_undo_stop_alone_is_its_own_step() {
    let mut ed = editor("ab|");
    type_into(&mut ed, "x");
    ed.push_undo_stop();
    ed.insert_snippet_joined("cd", &[3..3], &|_| None).unwrap();
    exec(&mut ed, "undo");
    assert_eq!(ed.rope().to_string(), "abx");
}

#[test]
fn joined_outside_edits_share_the_step_before_them_until_a_stop() {
    let mut ed = editor("ab|");
    ed.push_undo_stop();
    ed.insert_snippet_joined("cd", &[2..2], &|_| None).unwrap();
    let import = nv_text::TextEdit {
        range: 0..0,
        new_text: "use x;\n".into(),
    };
    ed.apply_edits_joined(std::slice::from_ref(&import))
        .unwrap();
    assert_eq!(ed.rope().to_string(), "use x;\nabcd");
    exec(&mut ed, "undo");
    assert_eq!(ed.rope().to_string(), "ab", "one step for both");
    // With a stop between, the edits are a step of their own.
    exec(&mut ed, "redo");
    ed.push_undo_stop();
    ed.apply_edits_joined(&[nv_text::TextEdit {
        range: 0..0,
        new_text: "// c\n".into(),
    }])
    .unwrap();
    exec(&mut ed, "undo");
    assert_eq!(ed.rope().to_string(), "use x;\nabcd");
}

#[test]
fn unclosed_transforms_are_parsed_in_linear_time() {
    // Every `${a/` rescans to the end looking for the closing `}` it will not find; the
    // same for a format section's `until`.
    for unit in ["${a/", "${1/", "${a/x/${1:+", "${1/(a)/${1:-"] {
        let value = unit.repeat(40_000 / unit.len());
        let start = std::time::Instant::now();
        let s = Snippet::parse(&value, true);
        let took = start.elapsed();
        assert!(!s.text().is_empty());
        assert!(
            took < std::time::Duration::from_secs(2),
            "{unit:?} x {}: {took:?}",
            value.len() / unit.len()
        );
    }
}

/// Only transforms that compile count against the cap; a run of rejected ones is text.
#[test]
fn rejected_transforms_do_not_count_against_the_cap() {
    let value = format!("${{1:abc}}{}", "${2/(/x/}".repeat(150));
    assert_eq!(
        spans(&value),
        vec![(1, "abc".into()), (0, String::new())],
        "still a snippet"
    );
}

/// Unclosed transforms rescan the rest of the input again and again; the step budget,
/// not the transform cap (none is accepted here), ends that.
#[test]
fn failed_transform_attempts_are_cut_off_by_the_step_budget() {
    for unit in ["${a/", "${1/(x)/", "${1/(x)/${2:+"] {
        let value = unit.repeat(60_000 / unit.len());
        let start = std::time::Instant::now();
        let s = Snippet::parse(&value, true);
        let took = start.elapsed();
        assert_eq!(
            s.text(),
            value,
            "{unit:?} is plain text once the budget is spent"
        );
        assert!(
            took < std::time::Duration::from_secs(2),
            "{unit:?}: {took:?}"
        );
    }
}

#[test]
fn a_snippet_of_many_transforms_is_plain_text() {
    // Each transform compiles a regex; a snippet is not allowed hundreds of them.
    let value = "${a/(b)/$1/g}".repeat(2000);
    let s = Snippet::parse(&value, true);
    assert_eq!(s.text(), value);
}

/// A pattern that parses but is too big to compile costs time on every attempt; the
/// attempts are limited, and what a compile may build is.
#[test]
fn transforms_with_huge_patterns_are_cut_off_quickly() {
    let value = "${1/(a{1000}){1000}/x/}".repeat(3000);
    let start = std::time::Instant::now();
    let s = Snippet::parse(&value, true);
    let took = start.elapsed();
    assert_eq!(s.text(), value, "plain text");
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

/// Attempts to compile are limited on their own, whether or not any is accepted.
#[test]
fn too_many_compile_attempts_make_the_snippet_plain_text() {
    let value = format!("${{1:abc}}{}", "${2/(/x/}".repeat(400));
    assert_eq!(spans(&value), vec![], "plain text");
}

/// The transforms snippet libraries ship keep compiling under the regex limits and the
/// pattern cap; a rejected transform is silent (its text stays literal).
#[test]
fn ordinary_transforms_still_compile() {
    fn transforms(ms: &[Marker], out: &mut Vec<nv_editor::snippet::Transform>) {
        for m in ms {
            match m {
                Marker::Variable(v) => {
                    out.extend(v.transform.clone());
                    transforms(&v.children, out);
                }
                Marker::Placeholder(p) => {
                    out.extend(p.transform.clone());
                    transforms(&p.children, out);
                }
                Marker::Text(_) => {}
            }
        }
    }
    let cases = [
        // (snippet, the value the transform is applied to, the result)
        ("${TM_FILENAME/(.*)\\..+$/$1/}", "main.rs", "main"),
        ("${1/(.*)/${1:/upcase}/}", "shout", "SHOUT"),
        (
            "${TM_FILENAME_BASE/(^|_)([a-z])/${2:/upcase}/g}",
            "my_file_name",
            "MyFileName",
        ),
        (
            "${1/(\\w+)/<$1>/g}",
            "h\u{e9}llo w\u{f6}rld",
            "<h\u{e9}llo> <w\u{f6}rld>",
        ),
        (
            "${1/(\\w+)[-_ ](\\w+)[-_ ](\\w+)/$3 $2 $1/}",
            "a-b_c",
            "c b a",
        ),
        ("${1/^(\\s*)(\\S+)\\s*$/$2/}", "  padded  ", "padded"),
    ];
    for (snippet, value, expected) in cases {
        let s = Snippet::parse(snippet, true);
        let mut found = Vec::new();
        transforms(&s.children, &mut found);
        assert_eq!(found.len(), 1, "{snippet} kept its transform: {s:?}");
        assert_eq!(found[0].resolve(value), expected, "{snippet}");
    }
}

/// Indentation is added to every line after the snippet is parsed; a snippet that grows
/// past the text cap that way goes in as it was typed.
#[test]
fn indentation_cannot_grow_a_snippet_past_the_cap() {
    let template = "\n".repeat(200_000);
    let mut ed = editor("        |");
    ed.insert_snippet(&template, &[8..8], &|_| None).unwrap();
    let len = ed.rope().len_bytes();
    assert!(
        len <= 8 + template.len(),
        "{len} bytes inserted instead of {}",
        template.len()
    );
}

#[test]
fn a_transform_that_does_not_fit_leaves_the_value_as_it_was() {
    let s = Snippet::parse("${1/(.)/xx$1/g}", false);
    let Some(Marker::Placeholder(p)) = s.children.first() else {
        panic!("a placeholder: {s:?}");
    };
    let t = p.transform.as_ref().unwrap();
    assert_eq!(t.resolve_within("abc", 100).as_deref(), Some("xxaxxbxxc"));
    assert_eq!(
        t.resolve_within("abc", 8),
        None,
        "9 bytes would not fit in 8"
    );
    assert_eq!(t.resolve_within("abc", 9).as_deref(), Some("xxaxxbxxc"));
    // `resolve` falls back to the value.
    assert_eq!(t.resolve("abc"), "xxaxxbxxc");
    let big = "q".repeat(600_000);
    assert_eq!(t.resolve(&big), big, "1.8 MB of output is refused");
}
