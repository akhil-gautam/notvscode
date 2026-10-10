//! The indentation commands of the status bar's picker: `editor.action.indentUsing*`
//! (the document's options), conversion, reindent and detect.
use nv_editor::{
    EditorOptions, TextEdit, convert_indentation, reindent_lines,
    testing::{editor, editor_with, exec},
};
use nv_text::{LineEnding, Rope};

fn apply(text: &str, edits: &[TextEdit]) -> String {
    let mut out = text.to_string();
    for e in edits.iter().rev() {
        out.replace_range(e.range.clone(), &e.new_text);
    }
    out
}

#[test]
fn indent_using_spaces_sets_insert_spaces_for_the_document_and_converts_nothing() {
    let mut ed = editor_with(
        "\tfoo\n\tbar|",
        None,
        EditorOptions {
            insert_spaces: false,
            ..EditorOptions::default()
        },
    );
    ed.set_indentation(true, Some(2));
    assert!(ed.options.insert_spaces);
    assert_eq!(ed.options.tab_size, 2);
    assert_eq!(ed.text(), "\tfoo\n\tbar", "the text is left alone");
    ed.set_indentation(false, None);
    assert!(!ed.options.insert_spaces);
    assert_eq!(ed.options.tab_size, 2, "no size picked keeps the old one");
}

#[test]
fn convert_indentation_to_spaces_keeps_alignment_inside_lines() {
    let text = "\tfoo\t= 1\n\t\tbar\n \tbaz\nqux\t1\n";
    let edits = convert_indentation(&Rope::from_str(text), true, 4);
    assert_eq!(
        apply(text, &edits),
        "    foo\t= 1\n        bar\n     baz\nqux\t1\n"
    );
}

#[test]
fn convert_to_tabs_converts_leading_runs_only() {
    let text = "        a\n      b\n  c  d\n\t  e\nf        g\n";
    let edits = convert_indentation(&Rope::from_str(text), false, 4);
    assert_eq!(
        apply(text, &edits),
        "\t\ta\n\t  b\n  c  d\n\t  e\nf        g\n"
    );
}

#[test]
fn reindent_lines_follows_the_previous_line_indentation() {
    let text = "    a\n        b\n\n  c\n\t\td\n}\n";
    let edits = reindent_lines(&Rope::from_str(text), 1..5, 4, true);
    // Each line takes the previous non-empty line's indentation, in the document's style;
    // the blank line stays blank.
    assert_eq!(apply(text, &edits), "    a\n    b\n\n    c\n    d\n}\n");
    let text = "        a\n    b\n";
    let tabs = reindent_lines(&Rope::from_str(text), 1..2, 4, false);
    assert_eq!(apply(text, &tabs), "        a\n\t\tb\n");
}

#[test]
fn the_commands_convert_and_set_the_options() {
    let mut ed = editor_with(
        "\ta\n\t\tb|",
        None,
        EditorOptions {
            insert_spaces: false,
            ..EditorOptions::default()
        },
    );
    exec(&mut ed, "editor.action.indentationToSpaces");
    assert_eq!(ed.text(), "    a\n        b");
    assert!(ed.options.insert_spaces);
    exec(&mut ed, "editor.action.indentationToTabs");
    assert_eq!(ed.text(), "\ta\n\t\tb");
    assert!(!ed.options.insert_spaces);
    // One undo per command.
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "    a\n        b");
}

/// WB `d4i` (what both commands call) returns no edits when the language has no indentation
/// rules, and none of ours has: the text must stay as it is, not be flattened.
#[test]
fn the_reindent_commands_change_nothing_without_language_indentation_rules() {
    let text = "fn a() {\n        b();\n\n  c();\n\t\td();\n}\n";
    let mut ed = editor_with(&format!("{text}|"), Some("rust"), EditorOptions::default());
    exec(&mut ed, "editor.action.reindentlines");
    assert_eq!(ed.text(), text);
    let mut ed = editor_with(
        "fn a() {\n    «b();\n  c();»\n}\n",
        Some("rust"),
        EditorOptions::default(),
    );
    exec(&mut ed, "editor.action.reindentselectedlines");
    assert_eq!(ed.text(), "fn a() {\n    b();\n  c();\n}\n");
    // Nothing was edited, so there is nothing to undo.
    assert!(ed.run("undo", &nv_command::Args::none()).is_ok());
    assert_eq!(ed.text(), "fn a() {\n    b();\n  c();\n}\n");
}

#[test]
fn detect_indentation_from_content_matches_guess_indentation() {
    let mut ed = editor_with(
        "fn a() {\n  if x {\n    y();\n  }\n}\n|",
        None,
        EditorOptions {
            tab_size: 8,
            insert_spaces: false,
            ..EditorOptions::default()
        },
    );
    exec(&mut ed, "editor.action.detectIndentation");
    assert_eq!((ed.options.tab_size, ed.options.insert_spaces), (2, true));
    assert_eq!(ed.line_ending(), LineEnding::Lf);
}

#[test]
fn set_line_ending_converts_every_break_in_one_undo_step() {
    let mut ed = editor("a\r\nb\r\nc|");
    assert_eq!(ed.line_ending(), LineEnding::CrLf);
    ed.set_line_ending(LineEnding::Lf).unwrap();
    assert_eq!(ed.text(), "a\nb\nc");
    assert_eq!(ed.line_ending(), LineEnding::Lf);
    // Typing now uses the new ending.
    exec(&mut ed, "editor.action.insertLineAfter");
    assert_eq!(ed.text(), "a\nb\nc\n");
    exec(&mut ed, "undo");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "a\r\nb\r\nc");
    assert_eq!(ed.line_ending(), LineEnding::CrLf);
    exec(&mut ed, "redo");
    assert_eq!(ed.text(), "a\nb\nc");
    assert_eq!(ed.line_ending(), LineEnding::Lf);
}

#[test]
fn trim_trailing_whitespace_removes_the_spaces_and_tabs_before_each_line_break() {
    let mut ed = editor("a  \n\tb\t \n   \nc|");
    exec(&mut ed, "editor.action.trimTrailingWhitespace");
    assert_eq!(ed.text(), "a\n\tb\n\nc");
}

#[test]
fn change_tab_display_size_keeps_the_indent_size() {
    let mut ed = editor("a|");
    ed.set_tab_display_size(8);
    assert_eq!((ed.options.tab_size, ed.options.indent_size), (8, Some(4)));
    ed.set_tab_display_size(4);
    assert_eq!((ed.options.tab_size, ed.options.indent_size), (4, None));
}

/// Bundle `s5o` (the `indentationToSpaces`/`ToTabs` commands): the leading whitespace is
/// rewritten as text, each tab to `tabSize` spaces, or each run of `tabSize` spaces to a tab,
/// so mixed indentation is not re-measured by tab stops; whitespace-only lines convert too.
#[test]
fn convert_indentation_replaces_text_like_the_bundle_for_mixed_and_blank_lines() {
    let text = "  \ta\n\t\t\n        \n   \tb\n";
    let spaces = convert_indentation(&Rope::from_str(text), true, 4);
    assert_eq!(
        apply(text, &spaces),
        "      a\n        \n        \n       b\n"
    );
    let tabs = convert_indentation(&Rope::from_str(text), false, 4);
    assert_eq!(apply(text, &tabs), "  \ta\n\t\t\n\t\t\n   \tb\n");
    let six = "      x\n";
    assert_eq!(
        apply(six, &convert_indentation(&Rope::from_str(six), false, 4)),
        "\t  x\n"
    );
}
