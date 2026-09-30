use nv_scm::diff::{
    DiffOptions, GutterMark, InnerChange, LineChange, MarkKind, diff, gutter_marks, lines,
};

fn change(o: std::ops::Range<u32>, m: std::ops::Range<u32>) -> LineChange {
    LineChange {
        original: o,
        modified: m,
        inner: vec![],
    }
}

#[test]
fn lines_split_like_the_text_model() {
    assert_eq!(lines("a\r\nb\n"), vec!["a", "b", ""]);
    assert_eq!(lines(""), vec![""]);
}

#[test]
fn line_changes() {
    let o = "a\nb\nc\nd\n";
    assert_eq!(diff(o, o, DiffOptions::default()), vec![]);
    assert_eq!(
        diff(o, "a\nB\nc\nd\n", DiffOptions::default()),
        vec![change(1..2, 1..2)]
    );
    assert_eq!(
        diff(o, "a\nb\nx\ny\nc\nd\n", DiffOptions::default()),
        vec![change(2..2, 2..4)]
    );
    assert_eq!(
        diff(o, "a\nd\n", DiffOptions::default()),
        vec![change(1..3, 1..1)]
    );
    // A missing final newline is a change to the last line.
    assert_eq!(
        diff("a\n", "a", DiffOptions::default()),
        vec![change(1..2, 1..1)]
    );
}

#[test]
fn trim_whitespace_can_be_ignored() {
    let opts = DiffOptions {
        ignore_trim_whitespace: true,
        inner: false,
    };
    assert_eq!(diff("a\n  b\n", "a\nb  \n", opts), vec![]);
    assert_eq!(
        diff("a\n  b\n", "a\nb  \n", DiffOptions::default()),
        vec![change(1..2, 1..2)]
    );
}

#[test]
fn inner_changes_are_byte_ranges_of_the_changed_lines() {
    let opts = DiffOptions {
        ignore_trim_whitespace: false,
        inner: true,
    };
    let c = diff("x\nlet a = 1;\ny\n", "x\nlet ab = 2;\ny\n", opts);
    assert_eq!(c.len(), 1);
    assert_eq!(
        c[0].inner,
        vec![
            InnerChange {
                original: 5..5,
                modified: 5..6,
            },
            InnerChange {
                original: 8..9,
                modified: 9..10,
            },
        ]
    );
    // Multi-byte text stays on char boundaries.
    let c = diff("é1\n", "é2\n", opts);
    assert_eq!(
        c[0].inner,
        vec![InnerChange {
            original: 2..3,
            modified: 2..3,
        }]
    );
    // A pure insertion has no inner changes.
    assert_eq!(diff("a\n", "a\nb\n", opts)[0].inner, vec![]);
}

#[test]
fn a_renamed_word_is_one_inner_change() {
    // VS Code `extendDiffsToEntireWordIfAppropriate`: a word that is mostly changed is
    // highlighted whole, not letter by letter.
    let opts = DiffOptions {
        ignore_trim_whitespace: false,
        inner: true,
    };
    let c = diff(
        "let value = compute(x);\n",
        "let result = compute(x);\n",
        opts,
    );
    assert_eq!(
        c[0].inner,
        vec![InnerChange {
            original: 4..9,
            modified: 4..10,
        }]
    );
    // Changes two characters apart or less join (`removeShortMatches`).
    let c = diff("a-b-c\n", "x-y-z\n", opts);
    assert_eq!(
        c[0].inner,
        vec![InnerChange {
            original: 0..5,
            modified: 0..5,
        }]
    );
}

#[test]
fn inner_changes_stop_at_10000_characters() {
    let opts = DiffOptions {
        ignore_trim_whitespace: false,
        inner: true,
    };
    let (a, b) = ("a".repeat(4_000), "a".repeat(3_999) + "b");
    assert_eq!(diff(&a, &b, opts)[0].inner.len(), 1);
    let (a, b) = ("a".repeat(5_001), "a".repeat(5_000) + "b");
    assert_eq!(
        diff(&a, &b, opts)[0].inner,
        vec![],
        "the lines are marked whole"
    );
}

#[test]
fn only_spaces_and_tabs_are_trimmed() {
    // VS Code's `ignoreTrimWhitespace` trims spaces and tabs, not every Unicode space.
    let opts = DiffOptions {
        ignore_trim_whitespace: true,
        inner: false,
    };
    assert!(diff("\t a \n", "a\n", opts).is_empty());
    assert_eq!(diff("\u{00a0}a\n", "a\n", opts).len(), 1);
    assert!(diff("same\n", "same\n", opts).is_empty());
}

#[test]
fn gutter_marks_follow_vs_code() {
    let primary = vec![
        change(1..1, 1..3),
        change(4..5, 6..7),
        change(8..10, 10..10),
    ];
    let marks = gutter_marks(&primary, &[]);
    assert_eq!(
        marks,
        vec![
            GutterMark {
                kind: MarkKind::Added,
                lines: 1..3,
                secondary: false
            },
            GutterMark {
                kind: MarkKind::Modified,
                lines: 6..7,
                secondary: false
            },
            GutterMark {
                kind: MarkKind::Deleted,
                lines: 9..10,
                secondary: false
            },
        ]
    );
    // A deletion at the top marks the first line.
    assert_eq!(gutter_marks(&[change(0..2, 0..0)], &[])[0].lines, 0..1);
    // Secondary changes show only where no primary change touches them.
    let secondary = vec![
        change(0..1, 0..1),
        change(2..3, 3..4),
        change(20..21, 20..21),
    ];
    let marks = gutter_marks(&[change(1..2, 1..2)], &secondary);
    assert_eq!(
        marks
            .iter()
            .map(|m| (m.lines.clone(), m.secondary))
            .collect::<Vec<_>>(),
        vec![(1..2, false), (3..4, true), (20..21, true)]
    );
}
