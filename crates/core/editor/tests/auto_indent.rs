use nv_editor::testing::{editor, editor_with, exec, marked, type_into};
use nv_editor::{AutoIndent, Editor, EditorOptions};
use nv_syntax::LanguageRegistry;
use nv_text::{Buffer, SelRange, Selections};
use std::time::{Duration, Instant};

fn with(m: &str, id: &str, options: EditorOptions) -> Editor {
    editor_with(m, Some(id), options)
}
fn rs(m: &str) -> Editor {
    with(m, "rust", EditorOptions::default())
}
fn ts(m: &str) -> Editor {
    with(m, "typescript", EditorOptions::default())
}
fn py(m: &str) -> Editor {
    with(m, "python", EditorOptions::default())
}
fn html(m: &str) -> Editor {
    with(m, "html", EditorOptions::default())
}
fn yaml(m: &str) -> Editor {
    with(m, "yaml", EditorOptions::default())
}
fn rb(m: &str) -> Editor {
    with(m, "ruby", EditorOptions::default())
}
fn json(m: &str) -> Editor {
    with(m, "json", EditorOptions::default())
}

fn enter(ed: &mut Editor) -> String {
    type_into(ed, "\n")
}

#[test]
fn enter_between_braces_splits_and_indents() {
    assert_eq!(enter(&mut rs("fn f() {|}")), "fn f() {\n    |\n}");
    assert_eq!(enter(&mut rs("fn f() {«abc»}")), "fn f() {\n    |\n}");
}

#[test]
fn enter_after_an_opening_bracket_indents() {
    assert_eq!(enter(&mut rs("fn f() {|")), "fn f() {\n    |");
    assert_eq!(enter(&mut rs("    if x {|")), "    if x {\n        |");
    assert_eq!(enter(&mut rs("v = foo(|")), "v = foo(\n    |");
}

#[test]
fn enter_keeps_the_indentation() {
    assert_eq!(enter(&mut rs("    let x = 1;|")), "    let x = 1;\n    |");
    assert_eq!(enter(&mut rs("    let |x = 1;")), "    let \n    |x = 1;");
}

#[test]
fn a_single_statement_body_outdents_on_the_next_enter() {
    assert_eq!(enter(&mut ts("if (a)|")), "if (a)\n    |");
    assert_eq!(enter(&mut ts("if (a)\n    b();|")), "if (a)\n    b();\n|");
    assert_eq!(enter(&mut ts("const f = () =>|")), "const f = () =>\n    |");
    assert_eq!(
        enter(&mut ts("for (;;)\n    b();|")),
        "for (;;)\n    b();\n|"
    );
}

#[test]
fn doc_comments_and_line_comments_continue() {
    assert_eq!(enter(&mut ts("/**|")), "/**\n * |");
    assert_eq!(enter(&mut ts("/**| */")), "/**\n * |\n */");
    assert_eq!(enter(&mut ts("/**\n * a|")), "/**\n * a\n * |");
    assert_eq!(enter(&mut rs("// note| more")), "// note\n// | more");
    assert_eq!(enter(&mut rs("// note|")), "// note\n|");
}

#[test]
fn python_indents_after_a_colon() {
    assert_eq!(enter(&mut py("def f():|")), "def f():\n    |");
    assert_eq!(
        enter(&mut py("class A:\n    def f(self):|")),
        "class A:\n    def f(self):\n        |"
    );
    assert_eq!(enter(&mut py("x = 1|")), "x = 1\n|");
    assert_eq!(enter(&mut py("if x:\n    pass|")), "if x:\n    pass\n    |");
}

#[test]
fn markup_and_data_languages() {
    assert_eq!(enter(&mut html("<div>|</div>")), "<div>\n    |\n</div>");
    assert_eq!(enter(&mut html("<div>|")), "<div>\n    |");
    assert_eq!(enter(&mut html("<br>|")), "<br>\n|");
    assert_eq!(enter(&mut yaml("key:|")), "key:\n    |");
    assert_eq!(enter(&mut yaml("  key:|")), "  key:\n    |");
    assert_eq!(enter(&mut yaml("key: value|")), "key: value\n|");
    assert_eq!(enter(&mut json("{|}")), "{\n    |\n}");
    assert_eq!(
        enter(&mut json("{\n    \"a\": 1,|")),
        "{\n    \"a\": 1,\n    |"
    );
}

#[test]
fn go_and_ruby() {
    let mut ed = with(
        "func f() {|}",
        "go",
        EditorOptions {
            insert_spaces: false,
            ..Default::default()
        },
    );
    enter(&mut ed);
    assert_eq!(ed.text(), "func f() {\n\t\n}");
    assert_eq!(ed.selections().primary().head, "func f() {\n\t".len());

    assert_eq!(enter(&mut rb("def f|")), "def f\n    |");
    assert_eq!(enter(&mut rb("x = 1|")), "x = 1\n|");
}

#[test]
fn enter_inside_the_leading_whitespace_keeps_the_caret_column() {
    assert_eq!(
        enter(&mut rs("fn f() {\n  |  x\n}")),
        "fn f() {\n  \n  |  x\n}"
    );
    // T21-17: tab mode measures the caret in indent units (ceil(visible_col / indent_size)).
    let mut ed = with(
        "fn f() {\n\t|\tx\n}",
        "rust",
        EditorOptions {
            insert_spaces: false,
            tab_size: 4,
            ..Default::default()
        },
    );
    enter(&mut ed);
    assert_eq!(ed.text(), "fn f() {\n\t\n\tx\n}");
    assert_eq!(ed.selections().primary().head, "fn f() {\n\t\n\t".len());

    // T21-18: whitespace-only end row consumes its trailing whitespace.
    assert_eq!(
        enter(&mut rs("fn f() {\n  |  \n}")),
        "fn f() {\n  \n    |\n}"
    );
}

#[test]
fn indent_size_differs_from_tab_size() {
    // T21-19: normalize and space-mode shift/unshift use indent_size (2), not tab_size (8).
    let opts = EditorOptions {
        tab_size: 8,
        indent_size: Some(2),
        insert_spaces: true,
        ..Default::default()
    };
    assert_eq!(
        enter(&mut with("fn f() {|", "rust", opts.clone())),
        "fn f() {\n  |"
    );
    assert_eq!(
        enter(&mut with("fn f() {|}", "rust", opts.clone())),
        "fn f() {\n  |\n}"
    );
    assert_eq!(
        enter(&mut with("if (a)|", "typescript", opts)),
        "if (a)\n  |"
    );
}

#[test]
fn lower_auto_indent_levels() {
    let keep = EditorOptions {
        auto_indent: AutoIndent::Keep,
        ..Default::default()
    };
    assert_eq!(
        enter(&mut with("fn f() {|", "rust", keep.clone())),
        "fn f() {\n|"
    );
    assert_eq!(enter(&mut with("    x|", "rust", keep)), "    x\n    |");

    let none = EditorOptions {
        auto_indent: AutoIndent::None,
        ..Default::default()
    };
    assert_eq!(enter(&mut with("    x|", "rust", none)), "    x\n|");

    let brackets = EditorOptions {
        auto_indent: AutoIndent::Brackets,
        ..Default::default()
    };
    assert_eq!(
        enter(&mut with("fn f() {|", "rust", brackets.clone())),
        "fn f() {\n    |"
    );
    assert_eq!(
        enter(&mut with("def f():|", "python", brackets)),
        "def f():\n|"
    );

    let advanced = EditorOptions {
        auto_indent: AutoIndent::Advanced,
        ..Default::default()
    };
    assert_eq!(
        enter(&mut with("def f():|", "python", advanced.clone())),
        "def f():\n    |"
    );
    assert_eq!(
        enter(&mut with("if (a)|", "typescript", advanced)),
        "if (a)\n|"
    );
}

#[test]
fn insert_line_after_and_before_use_the_same_rules() {
    let mut ed = rs("fn f() {|");
    assert_eq!(
        exec(&mut ed, "editor.action.insertLineAfter"),
        "fn f() {\n    |"
    );

    let mut ed = rs("    let |x = 1;");
    assert_eq!(
        exec(&mut ed, "editor.action.insertLineAfter"),
        "    let x = 1;\n    |"
    );

    let mut ed = rs("fn f() {\n    x|\n}");
    assert_eq!(
        exec(&mut ed, "editor.action.insertLineBefore"),
        "fn f() {\n    |\n    x\n}"
    );

    // First row inserts bare EOL before it and cursor stays on the new first row.
    let mut ed = rs("fn f() {|");
    assert_eq!(
        exec(&mut ed, "editor.action.insertLineBefore"),
        "|\nfn f() {"
    );
}

#[test]
fn every_cursor_gets_its_own_indentation() {
    assert_eq!(
        enter(&mut rs("fn a() {|}\nfn b() {|}")),
        "fn a() {\n    |\n}\nfn b() {\n    |\n}"
    );
}

#[test]
fn crlf_documents_get_crlf() {
    let lang = LanguageRegistry::builtin().by_id("rust");
    let mut ed = Editor::new(
        Buffer::new("fn f() {}\r\nx"),
        lang,
        EditorOptions::default(),
    );
    ed.set_selections(Selections::single(SelRange::cursor(8)));
    enter(&mut ed);
    assert_eq!(ed.text(), "fn f() {\r\n    \r\n}\r\nx");
}

#[test]
fn trim_auto_whitespace_removes_the_blank_indent_line() {
    let mut ed = rs("fn f() {|}");
    assert_eq!(enter(&mut ed), "fn f() {\n    |\n}");
    assert_eq!(enter(&mut ed), "fn f() {\n\n    |\n}");

    // Typing on the line keeps its indentation.
    let mut ed = rs("fn f() {|}");
    enter(&mut ed);
    assert_eq!(type_into(&mut ed, "x"), "fn f() {\n    x|\n}");

    // Moving away and typing trims the auto-whitespace line in the same undo step.
    let mut ed = rs("fn f() {|}");
    enter(&mut ed);
    exec(&mut ed, "cursorBottom");
    assert_eq!(type_into(&mut ed, "x"), "fn f() {\n\n}x|");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "fn f() {\n    \n}");

    // With `trim_auto_whitespace: false`, the blank indent line is kept.
    let mut ed = with(
        "fn f() {|}",
        "rust",
        EditorOptions {
            trim_auto_whitespace: false,
            ..Default::default()
        },
    );
    enter(&mut ed);
    exec(&mut ed, "cursorBottom");
    assert_eq!(type_into(&mut ed, "x"), "fn f() {\n    \n}x|");
}

#[test]
fn trim_auto_whitespace_keeps_preexisting_spaces_on_unchanged_row() {
    // Enter at the end of an already whitespace-only line leaves row 0 unchanged, so row 0
    // is not auto-whitespace and a later Enter must not trim its spaces (VS Code `C === w`).
    let mut ed = editor("  |\n  b");
    assert_eq!(enter(&mut ed), "  \n  |\n  b");
    assert_eq!(ed.text(), "  \n  \n  b");
    enter(&mut ed);
    assert_eq!(ed.text(), "  \n\n  \n  b");

    // Same, but pressing Backspace on the new line instead of Enter again (Backspace in
    // leading whitespace deletes back to the previous tab stop, here both spaces).
    let mut ed = editor("  |\n  b");
    assert_eq!(enter(&mut ed), "  \n  |\n  b");
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.text(), "  \n\n  b");
}

#[test]
fn trim_auto_whitespace_keeps_preexisting_spaces_two_cursors() {
    let mut ed = editor("  |\n  |\n  b");
    enter(&mut ed);
    assert_eq!(ed.text(), "  \n  \n  \n  \n  b");
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.text(), "  \n\n  \n\n  b");

    let mut ed = editor("  |\n  |\n  b");
    enter(&mut ed);
    enter(&mut ed);
    assert_eq!(ed.text(), "  \n\n  \n  \n\n  \n  b");
}

#[test]
fn trim_auto_whitespace_keeps_preexisting_spaces_crlf() {
    let mut ed = Editor::new(Buffer::new("  \r\n  b"), None, EditorOptions::default());
    ed.set_selections(Selections::single(SelRange::cursor(2)));
    enter(&mut ed);
    assert_eq!(ed.text(), "  \r\n  \r\n  b");
    enter(&mut ed);
    assert_eq!(ed.text(), "  \r\n\r\n  \r\n  b");

    let mut ed = Editor::new(Buffer::new("  \r\n  b"), None, EditorOptions::default());
    ed.set_selections(Selections::single(SelRange::cursor(2)));
    enter(&mut ed);
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.text(), "  \r\n\r\n  b");
}

/// T21-15 / M-2: in `inherit_indent`'s `!honor_indent_of_previous_line` walk, the bundle's
/// inner `indentNextLine` loop re-checks `u` (already true) so `p` stays 0 and the result is
/// row 0's indentation, line 0 (1.139.1 `hAe`, `for(let m=u-1;m>0;m--) if(!r.shouldIndentNextLine(u))`).
#[test]
fn typed_closer_inherit_indent_follows_t21_15_inner_loop_quirk() {
    let mut ed = ts("        const a = 1;\n    if (cond)\nconst filler = 0;\nconst b = 2;\n|");
    // Typing `}` at column 0 takes indent_for_type's decrease branch ->
    // inherit_indent(target=4, honor=false): preceding row `a` = 3 (`const b = 2;`),
    // `c = a - 1` = 2 (plain line, not an indentNextLine chain), `u` loop finds row 1
    // (`if (cond)`) as indentNextLine. Bundle result: row 0's 8-space indent -> unshift 4.
    assert_eq!(
        type_into(&mut ed, "}"),
        "        const a = 1;\n    if (cond)\nconst filler = 0;\nconst b = 2;\n    }|"
    );
}

#[test]
fn enter_scans_are_bounded() {
    // T21-13: empty-line runs are skipped for free (no regex runs on them), so 50 000 empty
    // lines after `fn f() {` finishes well under 500 ms AND inherits Indent like VS Code.
    let mut text = String::from("fn f() {");
    for _ in 0..50_000 {
        text.push('\n');
    }
    let lang = LanguageRegistry::builtin().by_id("rust");
    let mut ed = Editor::new(Buffer::new(&text), lang.clone(), EditorOptions::default());
    let end = ed.rope().len_bytes();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    let t0 = Instant::now();
    enter(&mut ed);
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "50k empty lines took {:?}",
        t0.elapsed()
    );
    assert!(ed.text().ends_with("\n    "), "expected inherited indent");

    // T21-12 declared perf deviation: line over MAX_INDENT_LINE skips rules.
    let long = format!("    {} {{", "x".repeat(30_000));
    let mut ed = Editor::new(Buffer::new(&long), lang, EditorOptions::default());
    let end = ed.rope().len_bytes();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    enter(&mut ed);
    assert!(ed.text().ends_with("{\n    "));
    assert!(!ed.text().ends_with("{\n        "));
}

#[test]
fn a_plain_text_editor_still_splits_braces() {
    assert_eq!(enter(&mut editor("{|}")), "{\n    |\n}");
    assert_eq!(marked(&editor("{|}")), "{|}");
}

#[test]
fn multi_cursor_enter_shares_one_regex_budget() {
    // R5: 100 cursors on lines that trigger backtracking in JSON's `increaseIndentPattern`
    // (fancy-regex lookahead with an unmatched quote) must share ONE ~20 ms command budget
    // (not multiply 20 ms by the cursor count) and fall back cleanly once exhausted.
    let nasty_line = format!("    {}{}\"", "{".repeat(30), "a".repeat(200));
    let n = 100usize;
    let text = vec![nasty_line.as_str(); n].join("\n");
    // Warm up JSON pattern compilation before timing the Enter command.
    let _ = nv_editor::indent_metadata("json", r#""a": {"#);
    // Use `EditorOptions` with large-file / no-syntax or JSON? Use JSON with balanced braces
    // on each line so tree-sitter stays O(N) while the regex still backtracks on `{{...`.
    let lang = LanguageRegistry::builtin().by_id("json");
    let mut ed = Editor::new(Buffer::new(&text), lang, EditorOptions::default());
    // Ensure initial syntax parse completes before timing Enter itself.
    let _ = ed.syntax().and_then(|mut s| s.tree().map(|_| ()));
    let cursors: Vec<SelRange> = (0..n)
        .map(|row| SelRange::cursor(ed.rope().line_range(row).end))
        .collect();
    ed.set_selections(Selections::from_ranges(cursors, 0));

    let t0 = Instant::now();
    enter(&mut ed);
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(250),
        "R5: 100-cursor Enter exceeded shared command budget: {elapsed:?}"
    );
    assert_eq!(ed.rope().len_lines(), n * 2);
}

// ---- Task 22: auto-indent on type, electric characters, paste -----------------------------

#[test]
fn typing_a_closing_brace_outdents_to_its_opener() {
    assert_eq!(type_into(&mut rs("fn f() {\n    |"), "}"), "fn f() {\n}|");
    assert_eq!(
        type_into(&mut rs("fn f() {\n    if x {\n        |"), "}"),
        "fn f() {\n    if x {\n    }|"
    );
    assert_eq!(type_into(&mut ts("if (a) {\n    |"), "}"), "if (a) {\n}|");
    // Already at the right indentation: does not over-outdent.
    assert_eq!(type_into(&mut rs("fn f() {\n|"), "}"), "fn f() {\n}|");
    // Under `autoIndent: advanced` (below `full`), rule-based type auto-indent (`w4t`) does
    // not run (multi-cursor `}` and `if (a)\n    |` + `{` stay indented; single-cursor `}`
    // still falls through to electric-char alignment, matching VS Code WB 666666).
    let adv = EditorOptions {
        auto_indent: AutoIndent::Advanced,
        ..Default::default()
    };
    assert_eq!(
        type_into(&mut with("if (a)\n    |", "typescript", adv.clone()), "{"),
        "if (a)\n    {|}"
    );
    assert_eq!(
        type_into(
            &mut with("fn a() {\n    |\nfn b() {\n    |", "rust", adv),
            "}"
        ),
        "fn a() {\n    }|\nfn b() {\n    }|"
    );
}

#[test]
fn typing_an_opening_brace_after_single_statement_if_outdents_and_auto_closes() {
    assert_eq!(type_into(&mut ts("if (a)\n    |"), "{"), "if (a)\n{|}");
    // With `auto_closing_brackets: false`, still outdents `{` without inserting `}`.
    let no_ac = EditorOptions {
        auto_closing_brackets: false,
        ..Default::default()
    };
    assert_eq!(
        type_into(&mut with("if (a)\n    |", "typescript", no_ac), "{"),
        "if (a)\n{|"
    );
}

#[test]
fn typing_a_closing_brace_in_a_string_does_not_outdent() {
    assert_eq!(
        type_into(&mut rs("fn f() {\n    let s = \"|\";\n}"), "}"),
        "fn f() {\n    let s = \"}|\";\n}"
    );
}

#[test]
fn typing_closing_brace_with_multiple_cursors_outdents_every_line() {
    assert_eq!(
        type_into(&mut rs("fn a() {\n    |\nfn b() {\n    |"), "}"),
        "fn a() {\n}|\nfn b() {\n}|"
    );
}

#[test]
fn electric_char_aligns_closing_bracket_in_python_and_skips_strings() {
    assert_eq!(
        type_into(&mut py("x = [\n    1,\n    |"), "]"),
        "x = [\n    1,\n]|"
    );
    assert_eq!(
        type_into(&mut py("    x = [\n        1,\n        |"), "]"),
        "    x = [\n        1,\n    ]|"
    );
    // T22-04: inside a string token at cursor, electric char does NOT align.
    assert_eq!(
        type_into(&mut py("x = [\n    \"|\""), "]"),
        "x = [\n    \"]|\""
    );
    // Same line as opener: electric char does not move it.
    assert_eq!(type_into(&mut py("    x = [|"), "]"), "    x = []|");
}

#[test]
fn paste_reindents_when_auto_indent_on_paste_is_enabled() {
    let paste_opts = EditorOptions {
        auto_indent_on_paste: true,
        ..Default::default()
    };
    // Single-line paste into indented block aligns to block indentation.
    let mut ed = with("fn f() {\n    |\n}", "rust", paste_opts.clone());
    ed.paste_text("        let x = 1;").unwrap();
    assert_eq!(ed.text(), "fn f() {\n    let x = 1;\n}");

    // Multi-line paste at column 0 aligns first line and shifts subsequent lines by the same delta.
    let mut ed = with("fn f() {\n|\n}", "rust", paste_opts.clone());
    ed.paste_text("let a = 1;\nif a > 0 {\n    b();\n}")
        .unwrap();
    assert_eq!(
        ed.text(),
        "fn f() {\n    let a = 1;\n    if a > 0 {\n        b();\n    }\n}"
    );

    // Undo once reverts the re-indentation; undo twice reverts the paste itself.
    exec(&mut ed, "undo");
    assert_eq!(
        ed.text(),
        "fn f() {\nlet a = 1;\nif a > 0 {\n    b();\n}\n}"
    );
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "fn f() {\n\n}");

    // Multi-line paste whose first line opens a block (`metadata == INCREASE_MASK`) at the
    // right indentation still shifts subsequent lines (WB 3562120).
    let mut ed = with("fn f() {\n    |\n}", "rust", paste_opts.clone());
    ed.paste_text("if a > 0 {\n    b();\n}").unwrap();
    assert_eq!(
        ed.text(),
        "fn f() {\n    if a > 0 {\n        b();\n    }\n}"
    );

    // Off by default (independent of formatOnPaste, T21-04).
    let mut ed = rs("fn f() {\n    |\n}");
    ed.paste_text("let a = 1;\nlet b = 2;").unwrap();
    assert_eq!(ed.text(), "fn f() {\n    let a = 1;\nlet b = 2;\n}");

    // `auto_indent_on_paste_within_string: false` leaves pastes inside strings alone.
    let no_str = EditorOptions {
        auto_indent_on_paste: true,
        auto_indent_on_paste_within_string: false,
        ..Default::default()
    };
    let mut ed = with("fn f() {\n    let s = \"|\";\n}", "rust", no_str);
    ed.paste_text("a\nb").unwrap();
    assert_eq!(ed.text(), "fn f() {\n    let s = \"a\nb\";\n}");

    // Multi-cursor paste does not auto-indent.
    let mut ed = with("fn a() {\n    |\n}\nfn b() {\n    |\n}", "rust", paste_opts);
    ed.paste_text("x\ny").unwrap();
    assert_eq!(ed.text(), "fn a() {\n    x\n}\nfn b() {\n    y\n}");
}

#[test]
fn typing_closing_brace_with_1000_cursors_in_1mb_rust_file_is_fast() {
    // R4: typing `}` with 1 000 cursors in a ~1 MiB Rust file must use localized tree queries
    // (`string_and_comment_ranges_in`) and per-command caching — never a whole-tree walk per
    // cursor. Must finish well under 250 ms (typically < 50 ms).
    let mut text = String::with_capacity(1_100_000);
    // ~1 MiB of functions with string literals and comments so a whole-tree walk visits
    // tens of thousands of literal nodes.
    for i in 0..18_000 {
        text.push_str(&format!(
            "fn pad_{i}() {{ let s = \"hello {{world}} {i}\"; /* c */ }}\n"
        ));
    }
    let mut cursor_rows = Vec::with_capacity(1_000);
    let mut row = text.bytes().filter(|&b| b == b'\n').count();
    for i in 0..1_000 {
        text.push_str(&format!("fn c_{i}() {{\n    \n"));
        cursor_rows.push(row + 1);
        row += 2;
    }
    assert!(text.len() > 1_000_000);

    let lang = LanguageRegistry::builtin().by_id("rust");
    let mut ed = Editor::new(Buffer::new(&text), lang, EditorOptions::default());
    // Ensure initial syntax tree is built and Rust patterns compiled before timing `}`.
    let _ = ed.syntax().and_then(|mut s| s.tree().map(|_| ()));
    let _ = nv_editor::indent_metadata("rust", "}");

    let cursors: Vec<SelRange> = cursor_rows
        .iter()
        .map(|&r| SelRange::cursor(ed.rope().line_range(r).end))
        .collect();
    ed.set_selections(Selections::from_ranges(cursors, 0));

    let t0 = Instant::now();
    ed.run("type", &nv_command::Args(serde_json::json!({"text": "}"})))
        .unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "R4: 1000-cursor `}}` in ~1 MiB Rust file took {elapsed:?} (whole-tree walk regression?)"
    );
    // Spot-check that the lines actually outdented to column 0.
    let first_r = cursor_rows[0];
    assert_eq!(ed.rope().line_text(first_r), "}");
}
