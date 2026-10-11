use nv_editor::TextEdit;
use nv_editor::save_actions::{
    SaveContext, SaveReason, insert_final_newline, trim_final_newlines, trim_trailing_whitespace,
};
use nv_text::{Point, Rope};

fn no_strings(_: usize, _: usize) -> bool {
    false
}

fn ctx<'a>(
    reason: SaveReason,
    cursors: &'a [Point],
    snippet_rows: Option<std::ops::RangeInclusive<usize>>,
    eol: &'a str,
    strings: &'a dyn Fn(usize, usize) -> bool,
) -> SaveContext<'a> {
    SaveContext {
        reason,
        cursors,
        snippet_rows,
        eol,
        in_string_or_regex: strings,
    }
}

fn explicit<'a>() -> SaveContext<'a> {
    ctx(SaveReason::Explicit, &[], None, "\n", &no_strings)
}

fn apply(text: &str, edits: &[TextEdit]) -> String {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| e.range.start);
    for w in sorted.windows(2) {
        assert!(w[0].range.end <= w[1].range.start, "overlap: {edits:?}");
    }
    let mut out = text.to_string();
    for e in sorted.iter().rev() {
        out.replace_range(e.range.clone(), &e.new_text);
    }
    out
}

fn trim(text: &str, ctx: &SaveContext, in_strings: bool) -> String {
    apply(
        text,
        &trim_trailing_whitespace(&Rope::from_str(text), ctx, in_strings),
    )
}

#[test]
fn trim_trailing_whitespace_removes_spaces_and_tabs_on_every_line() {
    let c = explicit();
    assert_eq!(
        trim("a  \nb\t \n  \n\t\nc\nd \t", &c, true),
        "a\nb\n\n\nc\nd"
    );
    assert_eq!(trim("a\r\nb  \r\n", &c, true), "a\r\nb\r\n");
    assert_eq!(
        trim("no trailing\n  indented\n", &c, true),
        "no trailing\n  indented\n"
    );
    assert_eq!(trim("", &c, true), "");
    // Non-ASCII text keeps its bytes.
    assert_eq!(trim("é€ \nx", &c, true), "é€\nx");
}

#[test]
fn an_auto_save_keeps_whitespace_on_cursor_lines_and_the_snippet_range_but_an_explicit_save_does_not()
 {
    let text = "a  \nb  \nc  \nd  \n";
    // The cursor of line 1 sits at the end of its whitespace: the line is left alone.
    let cursors = [Point::new(1, 3)];
    let auto = ctx(
        SaveReason::AutoAfterDelay,
        &cursors,
        Some(2..=2),
        "\n",
        &no_strings,
    );
    assert_eq!(trim(text, &auto, true), "a\nb  \nc  \nd\n");
    // Explicit saves ignore the cursors and the snippet.
    let exp = ctx(
        SaveReason::Explicit,
        &cursors,
        Some(2..=2),
        "\n",
        &no_strings,
    );
    assert_eq!(trim(text, &exp, true), "a\nb\nc\nd\n");
    // A cursor inside the whitespace keeps what is before it (bundle: trimming starts at the
    // cursor's column).
    let mid = [Point::new(0, 2)];
    let auto = ctx(SaveReason::AutoAfterDelay, &mid, None, "\n", &no_strings);
    assert_eq!(trim("a   \nb  ", &auto, true), "a \nb");
    // Focus and window changes are auto saves too, but only the delay variant is `reason 2`:
    // they trim every line.
    let focus = ctx(SaveReason::FocusChange, &cursors, None, "\n", &no_strings);
    assert_eq!(trim(text, &focus, true), "a\nb\nc\nd\n");
}

#[test]
fn an_auto_save_keeps_whitespace_on_every_line_of_the_snippet_range() {
    let text = "a  \nb  \nc  \nd  \ne  \n";
    // The session spans rows 1 to 3 (bundle N0t pushes every line of the enclosing range).
    let auto = ctx(
        SaveReason::AutoAfterDelay,
        &[],
        Some(1..=3),
        "\n",
        &no_strings,
    );
    assert_eq!(trim(text, &auto, true), "a\nb  \nc  \nd  \ne\n");
    // A range past the end of the text is clamped.
    let past = ctx(
        SaveReason::AutoAfterDelay,
        &[],
        Some(4..=9),
        "\n",
        &no_strings,
    );
    assert_eq!(trim(text, &past, true), "a\nb\nc\nd\ne  \n");
}

#[test]
fn whitespace_inside_a_multiline_string_is_kept_when_the_option_is_false_and_trimmed_when_true() {
    // Row 1 is inside a template string.
    let text = "let s = `\nline  \n`;  \nend  \n";
    let in_string = |row: usize, _col: usize| row == 1;
    let c = ctx(SaveReason::Explicit, &[], None, "\n", &in_string);
    assert_eq!(
        trim(text, &c, false),
        "let s = `\nline  \n`;\nend\n",
        "row 1 keeps its whitespace"
    );
    assert_eq!(trim(text, &c, true), "let s = `\nline\n`;\nend\n");
}

fn final_newline(text: &str, eol: &str) -> String {
    let c = ctx(SaveReason::Explicit, &[], None, eol, &no_strings);
    apply(text, &insert_final_newline(&Rope::from_str(text), &c))
}

#[test]
fn insert_final_newline_adds_the_documents_eol_only_when_the_last_line_has_content() {
    assert_eq!(final_newline("a", "\n"), "a\n");
    assert_eq!(final_newline("a\n", "\n"), "a\n");
    assert_eq!(final_newline("a\n  ", "\n"), "a\n  ");
    assert_eq!(final_newline("a\r\nb", "\r\n"), "a\r\nb\r\n");
    assert_eq!(final_newline("", "\n"), "");
    assert_eq!(final_newline("a  ", "\n"), "a  \n");
}

fn trim_final(text: &str, ctx: &SaveContext) -> String {
    apply(text, &trim_final_newlines(&Rope::from_str(text), ctx))
}

#[test]
fn trim_final_newlines_leaves_exactly_one() {
    let c = explicit();
    assert_eq!(trim_final("a\n\n\n", &c), "a\n");
    assert_eq!(trim_final("a", &c), "a");
    assert_eq!(trim_final("a\n   \n\n", &c), "a\n   \n");
    // No non-empty line at all: everything goes (bundle: `findLastNonEmptyLine` is 0).
    assert_eq!(trim_final("\n\n\n", &c), "");
}

#[test]
fn trim_final_newlines_on_auto_save_keeps_the_cursor_line() {
    let cursors = [Point::new(2, 0)];
    let auto = ctx(
        SaveReason::AutoAfterDelay,
        &cursors,
        None,
        "\n",
        &no_strings,
    );
    // Lines through the cursor's (line 3) stay: "a", "", "".
    assert_eq!(trim_final("a\n\n\n", &auto), "a\n\n\n");
    let cursors = [Point::new(1, 0)];
    let auto = ctx(
        SaveReason::AutoAfterDelay,
        &cursors,
        None,
        "\n",
        &no_strings,
    );
    assert_eq!(trim_final("a\n\n\n", &auto), "a\n\n");
    // An explicit save ignores the cursor.
    let exp = ctx(SaveReason::Explicit, &cursors, None, "\n", &no_strings);
    assert_eq!(trim_final("a\n\n\n", &exp), "a\n");
}

#[test]
fn the_edits_never_overlap_and_apply_in_any_order() {
    let texts = [
        "a  \n\t\nb \n\n\n",
        "  \n  \n  ",
        "x\n\n\n\n",
        "\n\n",
        "a b  \r\nc\t\r\n\r\n",
        "é \n€\t\n\n\n",
    ];
    let cursors = [Point::new(0, 1), Point::new(1, 0)];
    for reason in [SaveReason::Explicit, SaveReason::AutoAfterDelay] {
        for text in texts {
            let rope = Rope::from_str(text);
            let c = ctx(reason, &cursors, Some(1..=1), "\n", &no_strings);
            for edits in [
                trim_trailing_whitespace(&rope, &c, true),
                insert_final_newline(&rope, &c),
                trim_final_newlines(&rope, &c),
            ] {
                let forward = apply(text, &edits);
                // The reverse order gives the same text.
                let mut reversed = edits.clone();
                reversed.reverse();
                assert_eq!(apply(text, &reversed), forward, "{text:?}");
                for e in &edits {
                    assert!(e.range.end <= text.len());
                    assert!(
                        text.is_char_boundary(e.range.start) && text.is_char_boundary(e.range.end)
                    );
                }
            }
        }
    }
}
