//! Expand and Shrink Selection's chains and walk.
use nv_editor::DEFAULT_WORD_SEPARATORS as SEPS;
use nv_editor::smart_select::{Options, Walker, chain};
use nv_text::Rope;

const TEXT: &str = "fooBar baz_qux\n  \nend";

fn at(
    pos: usize,
    extra: &[std::ops::Range<usize>],
    options: Options,
) -> Vec<std::ops::Range<usize>> {
    chain(&Rope::from_str(TEXT), pos, extra, SEPS, options)
}

#[test]
fn a_camel_hump_then_the_word_then_the_line_then_the_text() {
    assert_eq!(
        at(4, &[], Options::default()),
        vec![3..6, 0..6, 0..14, 0..TEXT.len()]
    );
}

#[test]
fn a_hump_ends_where_the_next_capital_starts() {
    assert_eq!(at(1, &[], Options::default())[0], 0..3);
}

#[test]
fn an_underscore_ends_a_subword() {
    assert_eq!(
        at(12, &[], Options::default()),
        vec![11..14, 7..14, 0..14, 0..TEXT.len()]
    );
}

#[test]
fn subwords_and_whitespace_ranges_can_be_turned_off() {
    let off = Options {
        select_subwords: false,
        select_leading_and_trailing_whitespace: false,
    };
    assert_eq!(at(4, &[], off), vec![0..6, 0..TEXT.len()]);
}

#[test]
fn a_blank_line_is_a_range_of_its_own() {
    let c = at(16, &[], Options::default());
    assert_eq!(c.first(), Some(&(15..17)));
    assert_eq!(c.last(), Some(&(0..TEXT.len())));
}

#[test]
fn a_servers_ranges_merge_in_and_one_not_holding_the_position_is_left_out() {
    let c = at(4, &[0..14, 9..14, 2..9], Options::default());
    assert!(c.contains(&(2..9)));
    assert!(!c.contains(&(9..14)));
    // Sorted by later start first; 0..6 does not hold 2..9, so it is skipped.
    let p = |r: std::ops::Range<usize>| c.iter().position(|x| *x == r).unwrap();
    assert!(p(3..6) < p(2..9) && p(2..9) < p(0..14));
    assert!(!c.contains(&(0..6)));
}

#[test]
fn each_range_is_strictly_larger_than_the_one_before() {
    let c = at(4, &[0..14, 2..9, 0..6, 3..6], Options::default());
    for w in c.windows(2) {
        assert!(w[1].start <= w[0].start && w[0].end <= w[1].end, "{c:?}");
        assert_ne!(w[0], w[1], "{c:?}");
    }
}

#[test]
fn expand_walks_out_and_shrink_walks_back_to_the_selection() {
    let mut w = Walker::new(4..4, at(4, &[], Options::default()));
    let mut seen = vec![w.current()];
    for _ in 0..6 {
        w.step(true);
        seen.push(w.current());
    }
    assert_eq!(seen[1], 3..6);
    assert_eq!(seen.last().unwrap(), &(0..TEXT.len()));
    for _ in 0..8 {
        w.step(false);
    }
    assert_eq!(w.current(), 4..4);
}

#[test]
fn a_range_equal_to_the_current_one_is_stepped_over() {
    let mut w = Walker::new(3..6, vec![3..6, 0..6]);
    w.step(true);
    assert_eq!(w.current(), 0..6);
    w.step(false);
    assert_eq!(w.current(), 3..6);
}

#[test]
fn ranges_not_holding_the_whole_selection_are_dropped() {
    let mut w = Walker::new(3..9, vec![3..6, 0..14]);
    w.step(true);
    assert_eq!(w.current(), 0..14);
}

#[test]
fn brackets_come_between_the_word_and_the_line() {
    use nv_editor::testing::editor_with;
    // `f(a, |b)`: the word, inside the parentheses, the parentheses, the line.
    let mut ed = editor_with(
        "f(a, |b)",
        Some("rust"),
        nv_editor::EditorOptions::default(),
    );
    let pos = ed.selections().primary().head;
    let rope = ed.rope();
    let brackets = ed.bracket_ranges(pos);
    assert_eq!(brackets, vec![2..6, 1..7]);
    assert_eq!(
        chain(&rope, pos, &brackets, SEPS, Options::default()),
        vec![5..6, 2..6, 1..7, 0..7]
    );
}

#[test]
fn nested_brackets_go_outwards_and_a_multi_line_pair_adds_its_leading_lines() {
    use nv_editor::testing::editor_with;
    let mut ed = editor_with(
        "fn f() {\n    g(|x);\n}\n",
        Some("rust"),
        nv_editor::EditorOptions::default(),
    );
    let pos = ed.selections().primary().head;
    let b = ed.bracket_ranges(pos);
    assert_eq!(
        b,
        vec![15..16, 14..17, 8..19, 7..20, 0..20, 0..20],
        "g(x) inside and out, the block inside and out, then the block with its first line"
    );
}

#[test]
fn only_spaces_and_tabs_make_a_line_blank() {
    use nv_editor::smart_select::builtin;
    // A line of ideographic spaces is neither a word (matched by `\s` in DEFAULT_WORD_PATTERN,
    // G-02) nor blank (`getLineFirstNonWhitespaceColumn` only skips space and tab): no line range.
    let rope = Rope::from_str("x\n\u{3000}\u{3000}\ny\n");
    let own = builtin(&rope, 5, SEPS, false);
    assert!(!own.contains(&(2..8)), "{own:?}");
    // A line of spaces and a tab is blank: its own range.
    let rope = Rope::from_str("x\n \t \ny\n");
    let own = builtin(&rope, 3, SEPS, true);
    assert!(own.contains(&(2..5)), "{own:?}");
}

#[test]
fn every_range_holds_the_position_and_nests_with_blank_lines_about() {
    let text = "a b\n\n  c d  \n\t\n e\n";
    let rope = Rope::from_str(text);
    // A server's chain over several lines, with a blank first and last line.
    let extra = [0..text.len(), 4..13, 5..11];
    for pos in 0..=text.len() {
        if !text.is_char_boundary(pos) {
            continue;
        }
        let c = chain(&rope, pos, &extra, SEPS, Options::default());
        for r in &c {
            assert!(r.start <= pos && pos <= r.end, "{pos}: {c:?}");
        }
        for w in c.windows(2) {
            assert!(
                w[1].start <= w[0].start && w[0].end <= w[1].end,
                "{pos}: {c:?}"
            );
        }
    }
}

fn expand(ed: &mut nv_editor::Editor) -> String {
    nv_editor::testing::exec(ed, "editor.action.smartSelect.expand");
    nv_editor::testing::marked(ed)
}

fn shrink(ed: &mut nv_editor::Editor) -> String {
    nv_editor::testing::exec(ed, "editor.action.smartSelect.shrink");
    nv_editor::testing::marked(ed)
}

#[test]
fn word_chain_in_plain_text() {
    use nv_editor::EditorOptions;
    use nv_editor::testing::{editor, editor_with, exec, marked};

    let mut ed = editor("fooB|arBaz qux");
    assert_eq!(expand(&mut ed), "foo«Bar|»Baz qux");
    assert_eq!(expand(&mut ed), "«fooBarBaz|» qux");
    assert_eq!(expand(&mut ed), "«fooBarBaz qux|»");
    assert_eq!(expand(&mut ed), "«fooBarBaz qux|»");
    assert_eq!(shrink(&mut ed), "«fooBarBaz|» qux");
    assert_eq!(shrink(&mut ed), "foo«Bar|»Baz qux");
    assert_eq!(shrink(&mut ed), "fooB|arBaz qux");
    assert_eq!(shrink(&mut ed), "fooB|arBaz qux");

    // `grow` is an alias of `expand`.
    let mut ed = editor("fooB|arBaz qux");
    exec(&mut ed, "editor.action.smartSelect.grow");
    assert_eq!(marked(&ed), "foo«Bar|»Baz qux");

    // `smart_select_subwords: false`.
    let opts = EditorOptions {
        smart_select_subwords: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("fooB|arBaz qux", None, opts);
    assert_eq!(expand(&mut ed), "«fooBarBaz|» qux");

    let mut ed = editor("snake_ca|se_word");
    assert_eq!(expand(&mut ed), "snake_«case|»_word");
    assert_eq!(expand(&mut ed), "«snake_case_word|»");

    // Plain text uses DEFAULT_WORD_REGEXP (G-02), where `-` is a separator.
    let mut ed = editor("foo-ba|r baz");
    assert_eq!(expand(&mut ed), "foo-«bar|» baz");
    assert_eq!(expand(&mut ed), "«foo-bar baz|»");

    // A cursor touching no word expands straight to the document.
    let mut ed = editor("a |  b");
    assert_eq!(expand(&mut ed), "«a   b|»");

    // Reversed selection loses its direction when shrinking back.
    let mut ed = editor("«|ab» cd");
    assert_eq!(expand(&mut ed), "«ab cd|»");
    assert_eq!(shrink(&mut ed), "«ab|» cd");
}

#[test]
fn brackets_join_the_chain_without_a_server() {
    use nv_editor::testing::editor;

    let mut ed = editor("f(a, b|c)");
    assert_eq!(expand(&mut ed), "f(a, «bc|»)");
    assert_eq!(expand(&mut ed), "f(«a, bc|»)");
    assert_eq!(expand(&mut ed), "f«(a, bc)|»");
    assert_eq!(expand(&mut ed), "«f(a, bc)|»");
    assert_eq!(shrink(&mut ed), "f«(a, bc)|»");
    assert_eq!(shrink(&mut ed), "f(«a, bc|»)");
    assert_eq!(shrink(&mut ed), "f(a, «bc|»)");
    assert_eq!(shrink(&mut ed), "f(a, b|c)");

    let mut ed = editor("((a|)");
    assert_eq!(expand(&mut ed), "((«a|»)");
    assert_eq!(expand(&mut ed), "(«(a)|»");
    assert_eq!(expand(&mut ed), "«((a)|»");

    let mut ed = editor("{\n  x|\n}");
    assert_eq!(expand(&mut ed), "{\n  «x|»\n}");
    assert_eq!(expand(&mut ed), "{\n«  x|»\n}");
    assert_eq!(expand(&mut ed), "{«\n  x\n|»}");
    assert_eq!(expand(&mut ed), "«{\n  x\n}|»");

    let mut ed = editor("if (a)\n{\n  x|\n}");
    assert_eq!(expand(&mut ed), "if (a)\n{\n  «x|»\n}");
    assert_eq!(expand(&mut ed), "if (a)\n{\n«  x|»\n}");
    assert_eq!(expand(&mut ed), "if (a)\n{«\n  x\n|»}");
    assert_eq!(expand(&mut ed), "if (a)\n«{\n  x\n}|»");
    assert_eq!(expand(&mut ed), "«if (a)\n{\n  x\n}|»");
}

#[test]
fn whitespace_lines_and_blank_lines() {
    use nv_editor::testing::editor;

    let mut ed = editor("a\n  |\nb");
    assert_eq!(expand(&mut ed), "a\n«  |»\nb");
    assert_eq!(expand(&mut ed), "«a\n  \nb|»");

    let mut ed = editor("a\n|\nb");
    assert_eq!(expand(&mut ed), "«a\n\nb|»");
}

#[test]
fn syntax_tree_ancestors_are_a_provider_and_suppress_brackets() {
    use nv_editor::EditorOptions;
    use nv_editor::testing::editor_with;

    let mut ed = editor_with(
        "fn f() { let a = 12|3; }",
        Some("rust"),
        EditorOptions::default(),
    );
    assert_eq!(expand(&mut ed), "fn f() { let a = «123|»; }");
    assert_eq!(expand(&mut ed), "fn f() { «let a = 123;|» }");
    let step3 = expand(&mut ed);
    assert_eq!(step3, "fn f() «{ let a = 123; }|»");
    let sel = ed.selections().primary().range();
    assert!(ed.text()[sel].starts_with('{'));
    assert_eq!(expand(&mut ed), "«fn f() { let a = 123; }|»");
}

#[test]
fn external_ranges_count_as_a_provider() {
    use nv_editor::testing::editor;

    let mut ed = editor("f(a, b|c)");
    let v = ed.version();
    ed.set_external_selection_ranges(v, vec![vec![5..7, 0..9]]);
    assert_eq!(expand(&mut ed), "f(a, «bc|»)");
    assert_eq!(expand(&mut ed), "«f(a, bc)|»");

    // A chain that does not contain the head is dropped, so brackets answer.
    let mut ed = editor("f(a, b|c)");
    let v = ed.version();
    ed.set_external_selection_ranges(v, vec![vec![0..2]]);
    assert_eq!(expand(&mut ed), "f(a, «bc|»)");
    assert_eq!(expand(&mut ed), "f(«a, bc|»)");

    // A stale version is ignored.
    let mut ed = editor("f(a, b|c)");
    let v = ed.version();
    ed.set_external_selection_ranges(v + 1, vec![vec![5..7, 0..9]]);
    assert_eq!(expand(&mut ed), "f(a, «bc|»)");
    assert_eq!(expand(&mut ed), "f(«a, bc|»)");
}

#[test]
fn state_is_dropped_when_the_selection_changes_elsewhere() {
    use nv_editor::testing::{editor, exec, marked};

    let mut ed = editor("fooB|arBaz qux");
    assert_eq!(expand(&mut ed), "foo«Bar|»Baz qux");
    exec(&mut ed, "cursorRight");
    assert_eq!(marked(&ed), "fooBar|Baz qux");
    assert_eq!(shrink(&mut ed), "fooBar|Baz qux");
    assert_eq!(expand(&mut ed), "fooBar«Baz|» qux");
}

#[test]
fn each_selection_has_its_own_chain() {
    use nv_editor::testing::editor;

    let mut ed = editor("ab|c cd|e");
    assert_eq!(expand(&mut ed), "«abc|» «cde|»");
    assert_eq!(expand(&mut ed), "«abc cde|»");
}

#[test]
fn smart_select_on_one_huge_line_is_bounded() {
    use nv_editor::brackets::{MAX_LOOKAHEAD, MAX_LOOKBACK};
    use nv_editor::testing::{bracket_work, exec};
    use nv_editor::{Editor, EditorOptions};
    use nv_text::{Buffer, SelRange, Selections};
    use std::time::Instant;

    let text = "word ".repeat(600_000);
    let len = text.len();
    let mut ed = Editor::new(Buffer::new(&text), None, EditorOptions::default());
    ed.set_selections(Selections::from_ranges(
        vec![SelRange::cursor(1_500_002)],
        0,
    ));
    let work_before = bracket_work(&ed);
    let t0 = Instant::now();
    exec(&mut ed, "editor.action.smartSelect.expand");
    assert_eq!(ed.selections().primary().range(), 1_500_000..1_500_004);
    exec(&mut ed, "editor.action.smartSelect.expand");
    assert_eq!(ed.selections().primary().range(), 0..len);
    assert!(t0.elapsed().as_millis() < 500, "took {:?}", t0.elapsed());
    let work = bracket_work(&ed) - work_before;
    assert!(
        work <= 2 * MAX_LOOKBACK + 3 * MAX_LOOKAHEAD,
        "bracket_work grew by {work}"
    );

    // Pre-audit T13-09 / G-02: language word definition uses a 1000-UTF-16-unit window,
    // truncating a longer run to that 1000-unit slice, then the document.
    let ones = "a".repeat(1_000_000);
    let mut ed = Editor::new(Buffer::new(&ones), None, EditorOptions::default());
    ed.set_selections(Selections::from_ranges(vec![SelRange::cursor(500_000)], 0));
    exec(&mut ed, "editor.action.smartSelect.expand");
    let first = ed.selections().primary().range();
    assert_eq!(first.len(), 1000);
    assert!(first.start <= 500_000 && 500_000 <= first.end);
    exec(&mut ed, "editor.action.smartSelect.expand");
    assert_eq!(ed.selections().primary().range(), 0..1_000_000);
}
