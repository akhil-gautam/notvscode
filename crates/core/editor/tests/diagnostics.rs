use nv_editor::testing::{editor, exec, type_into};
use nv_editor::{Diagnostic, InlineStyle, Severity, Squiggle};

fn d(range: std::ops::Range<usize>, severity: Severity) -> Diagnostic {
    Diagnostic {
        range,
        severity,
        unnecessary: false,
        deprecated: false,
    }
}

#[test]
fn severities_get_vscode_squiggle_classes_and_paint_order() {
    let mut ed = editor("|let value = other;");
    let mut unnecessary = d(4..9, Severity::Hint);
    unnecessary.unnecessary = true;
    let mut deprecated = d(12..17, Severity::Hint);
    deprecated.deprecated = true;
    let mut deprecated_warning = d(12..17, Severity::Warning);
    deprecated_warning.deprecated = true;
    deprecated_warning.unnecessary = true;
    ed.set_diagnostics(&[
        d(0..3, Severity::Error),
        unnecessary,
        deprecated,
        deprecated_warning,
    ]);
    let got: Vec<_> = ed
        .diagnostics()
        .iter()
        .map(|x| (x.range.clone(), x.squiggle, x.inline, x.z))
        .collect();
    assert_eq!(
        got,
        vec![
            (0..3, Some(Squiggle::Error), None, 30),
            (
                4..9,
                Some(Squiggle::Unnecessary),
                Some(InlineStyle::Unnecessary),
                0
            ),
            (12..17, None, Some(InlineStyle::Deprecated), 0),
            (
                12..17,
                Some(Squiggle::Warning),
                Some(InlineStyle::Deprecated),
                20
            ),
        ]
    );
}

#[test]
fn a_plain_hint_covers_two_characters_and_an_empty_range_its_word() {
    let mut ed = editor("|let välue = x;\n  \n");
    ed.set_diagnostics(&[
        d(4..12, Severity::Hint),
        d(8..8, Severity::Error),
        // At the end of the line's text: stays empty.
        d(16..16, Severity::Warning),
        // A whitespace-only line: stays empty.
        d(18..18, Severity::Info),
    ]);
    let ranges: Vec<_> = ed.diagnostics().iter().map(|x| x.range.clone()).collect();
    // "vä" is three bytes; the word "välue" is 4..10.
    assert_eq!(ranges, vec![4..7, 4..10, 16..16, 18..18]);
}

#[test]
fn ranges_past_the_end_or_inside_a_character_are_clipped() {
    let mut ed = editor("|é");
    ed.set_diagnostics(&[d(1..99, Severity::Error)]);
    assert_eq!(ed.diagnostics()[0].range, 0..2);
}

#[test]
fn decorations_move_with_edits_and_never_grow_at_their_edges() {
    let mut ed = editor("|ab foo cd");
    ed.set_diagnostics(&[d(3..6, Severity::Error)]);
    type_into(&mut ed, "12");
    assert_eq!(ed.diagnostics()[0].range, 5..8, "moved right");
    exec(&mut ed, "cursorWordEndRight");
    exec(&mut ed, "cursorWordEndRight");
    type_into(&mut ed, "x");
    assert_eq!(ed.text(), "12ab foox cd");
    assert_eq!(
        ed.diagnostics()[0].range,
        5..8,
        "typing at the end does not grow it"
    );
    exec(&mut ed, "undo");
    exec(&mut ed, "undo");
    assert_eq!(ed.diagnostics()[0].range, 3..6, "undo moves it back");
    exec(&mut ed, "editor.action.selectAll");
    exec(&mut ed, "deleteLeft");
    assert_eq!(
        ed.diagnostics()[0].range,
        0..0,
        "deleting its text collapses it"
    );
}

/// A minified file is one very long line with a thousand diagnostics: each must cost the
/// text around it, not the line.
#[test]
fn diagnostics_on_one_huge_line_cost_the_text_around_them() {
    let word = "abcdefgh ";
    let line = word.repeat(600_000); // 5.4 MB
    let mut ed = nv_editor::Editor::new(
        nv_text::Buffer::new(&line),
        None,
        nv_editor::EditorOptions::default(),
    );
    let diagnostics: Vec<Diagnostic> = (0..1000)
        .map(|i| {
            let at = 1000 + i * 5000;
            // Empty ones widen to their word; a plain hint covers two characters.
            let severity = if i % 2 == 0 {
                Severity::Error
            } else {
                Severity::Hint
            };
            d(at..at, severity)
        })
        .collect();
    let start = std::time::Instant::now();
    ed.set_diagnostics(&diagnostics);
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
    assert_eq!(ed.diagnostics().len(), 1000);
    // 1000 is 'abcdefgh ' offset 1000 % 9 = 1: inside the word at 999..1007.
    assert_eq!(ed.diagnostics()[0].range, 999..1007);
    assert_eq!(ed.diagnostics()[1].range, 6000..6002);
}
