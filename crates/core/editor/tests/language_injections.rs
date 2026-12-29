use nv_editor::{
    AutoIndent, EditorOptions,
    testing::{editor_with, exec, render as render_raw, type_into},
};

fn render(ed: &nv_editor::Editor) -> String {
    render_raw(&ed.text(), ed.selections())
}

fn md(marked: &str) -> nv_editor::Editor {
    editor_with(marked, Some("markdown"), EditorOptions::default())
}

fn html(marked: &str) -> nv_editor::Editor {
    editor_with(marked, Some("html"), EditorOptions::default())
}

#[test]
fn injected_highlights_reach_the_editor() {
    let mut ed = md("```rust\nfn main() {}\n```\n|");
    let len = ed.text().len();
    let spans = ed.highlights(0..len);
    assert!(
        spans
            .iter()
            .any(|(r, id)| *r == (8..10) && id.name() == "keyword"),
        "expected Rust keyword at 8..10: {spans:?}"
    );
}

#[test]
fn enter_in_a_fence_uses_the_fence_language() {
    let mut ed = md("```python\ndef f():|\n```");
    type_into(&mut ed, "\n");
    assert_eq!(render(&ed), "```python\ndef f():\n    |\n```");

    let mut ed2 = md("```nosuch\ndef f():|\n```");
    type_into(&mut ed2, "\n");
    assert_eq!(render(&ed2), "```nosuch\ndef f():\n|\n```");

    let mut ed3 = md("- item:|");
    type_into(&mut ed3, "\n");
    assert_eq!(render(&ed3), "- item:\n|");
}

/// T23-15: `inherit_indent` (`WWe`) uses the document language (`markdown`, which has no
/// indentationRules), so typing `d` of `end` in a Ruby fence does NOT outdent in VS Code.
#[test]
fn typing_end_in_a_ruby_fence_follows_vscode_document_rules() {
    let mut ed = md("```ruby\ndef f\n    x\n    en|\n```");
    type_into(&mut ed, "d");
    assert_eq!(render(&ed), "```ruby\ndef f\n    x\n    end|\n```");
}

/// T23-14: line comments use `language_info_at(line_start(start_row))`; block comments use
/// `language_info_at(selection.start())`.
#[test]
fn line_and_block_comments_follow_vscode_language_positions() {
    // Inside a Rust fence: column 0 is rust -> `// `.
    let mut ed = md("```rust\nlet a = 1;|\n```");
    exec(&mut ed, "editor.action.commentLine");
    assert_eq!(render(&ed), "```rust\n// let a = 1;|\n```");

    // Outside any fence: markdown uses `<!-- -->`.
    let mut ed2 = md("hello|\n```rust\nlet a = 1;\n```");
    exec(&mut ed2, "editor.action.commentLine");
    assert_eq!(render(&ed2), "<!-- hello| -->\n```rust\nlet a = 1;\n```");

    // T23-14: `<script>let x|</script>` on one line has col 0 in html -> line comment uses html `<!-- -->`.
    let mut ed3 = html("<script>let x|</script>");
    exec(&mut ed3, "editor.action.commentLine");
    assert_eq!(render(&ed3), "<!-- <script>let x|</script> -->");

    // T23-14: Toggle Block Comment uses selection start (inside `<script>` -> JS `/* */`).
    let mut ed4 = html("<script>«let x»</script>");
    exec(&mut ed4, "editor.action.blockComment");
    assert_eq!(render(&ed4), "<script>/* «let x|» */</script>");

    // Inside a `<script>` on its own line: col 0 is javascript -> line comment uses `// `.
    let mut ed5 = html("<script>\nlet x = 1;|\n</script>");
    exec(&mut ed5, "editor.action.commentLine");
    assert_eq!(render(&ed5), "<script>\n// let x = 1;|\n</script>");
}

/// T23-15 & T23-16:
/// - `<script>\nif (a)|\n</script>`: `inherit_indent` uses html rules and `npr` stops at the
///   html/js boundary, so Enter keeps `""` (not 4 spaces).
/// - `<script>\nfunction f() {|}\n</script>`: JS `enter_action` splits braces.
/// - `<script>if (a)|\n</script>` (mixed-language line, `v4t`): keeps line's own indent.
#[test]
fn html_script_enter_and_mixed_language_line() {
    let mut ed = html("<script>\nif (a)|\n</script>");
    type_into(&mut ed, "\n");
    assert_eq!(render(&ed), "<script>\nif (a)\n|\n</script>");

    let mut ed_brace = html("<script>\nfunction f() {|}\n</script>");
    type_into(&mut ed_brace, "\n");
    assert_eq!(
        render(&ed_brace),
        "<script>\nfunction f() {\n    |\n}\n</script>"
    );

    // T23-16: mixed-language line (`v4t`): `<script>` is html at col 0, cursor is js -> keep indent.
    let mut ed_mixed = html("  <script>if (a)|\n</script>");
    type_into(&mut ed_mixed, "\n");
    assert_eq!(render(&ed_mixed), "  <script>if (a)\n  |\n</script>");
}

/// T23-17: electric character trigger set comes from the document language (`html`: `> } )`),
/// while alignment search uses the scoped language. With `auto_indent: Keep` (so only electric
/// characters run, not `indent_for_type`), `]` inside HTML `<script>` is NOT electric, while
/// `)` IS electric and aligns with its opener.
#[test]
fn electric_char_uses_document_trigger_set_and_scoped_alignment() {
    let keep = EditorOptions {
        auto_indent: AutoIndent::Keep,
        ..Default::default()
    };
    // HTML's brackets are `<!-- -->`, `{}`, `()` -> trigger chars are `>`, `}`, `)` (NOT `]`).
    let mut ed = editor_with(
        "<script>\nconst a = [\n    1,\n    |\n</script>",
        Some("html"),
        keep.clone(),
    );
    type_into(&mut ed, "]");
    assert_eq!(
        render(&ed),
        "<script>\nconst a = [\n    1,\n    ]|\n</script>"
    );

    // `)` IS in HTML's electric trigger set -> aligns with opener.
    let mut ed2 = editor_with(
        "<script>\nfoo(\n    1,\n    |\n</script>",
        Some("html"),
        keep,
    );
    type_into(&mut ed2, ")");
    assert_eq!(render(&ed2), "<script>\nfoo(\n    1,\n)|\n</script>");
}
