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
