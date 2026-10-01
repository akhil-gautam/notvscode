//! Indent guides: `getLinesIndentGuides` and `getActiveIndentGuide` of VS Code's text model.
use nv_editor::guides::{ActiveGuide, active_indent_guide, indent_width, lines_indent_guides};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};

const CODE: &str = "fn a() {\n    if x {\n        y();\n        z();\n    }\n}";

fn guides(ed: &Editor, lines: std::ops::Range<usize>) -> Vec<u32> {
    ed.indent_guides(&lines.collect::<Vec<_>>())
}

/// An editor in a language that is not off-side, like most (`|` marks the cursor).
fn editor(text: &str) -> Editor {
    editor_with(text, Some("rust"), EditorOptions::default())
}

fn all(text: &str) -> Vec<u32> {
    let ed = editor(&format!("{text}|"));
    guides(&ed, 0..ed.text().split('\n').count())
}

fn active(ed: &Editor, row: usize) -> (usize, usize, u32) {
    let n = ed.text().split('\n').count();
    let g = ed.active_indent_guide(row, 0, n - 1);
    (g.start_line, g.end_line, g.indent)
}

#[test]
fn one_guide_per_indent_level() {
    assert_eq!(all(CODE), [0, 1, 2, 2, 1, 0]);
}

#[test]
fn a_partial_level_counts_as_a_whole_one() {
    // `Math.ceil(indent / indentSize)`.
    assert_eq!(all("a\n  b\n     c\n        d"), [0, 1, 2, 2]);
}

#[test]
fn tabs_advance_to_the_next_tab_stop() {
    assert_eq!(indent_width("\tx", 4), Some(4));
    assert_eq!(indent_width("  \tx", 4), Some(4));
    assert_eq!(indent_width("\t  x", 4), Some(6));
    assert_eq!(indent_width("   \t\tx", 2), Some(6));
    assert_eq!(all("\ta\n\t\tb\n  \tc\n      d"), [1, 2, 1, 2]);
}

#[test]
fn only_spaces_and_tabs_are_indentation() {
    assert_eq!(indent_width("", 4), None);
    assert_eq!(indent_width("    ", 4), None);
    assert_eq!(indent_width(" \t ", 4), None);
    assert_eq!(indent_width("\u{a0}x", 4), Some(0));
    assert_eq!(indent_width("  \u{a0}", 4), Some(2));
}

#[test]
fn a_blank_line_between_two_lines_takes_the_deeper_level_when_the_next_is_deeper() {
    // previous 0, next 4: `1 + floor(0 / 4)`.
    assert_eq!(all("a\n\n    b"), [0, 1, 1]);
    // previous 4, next 8: `1 + floor(4 / 4)`.
    assert_eq!(all("    a\n\n        b"), [1, 2, 2]);
}

#[test]
fn a_blank_line_between_equal_indents_takes_that_level() {
    assert_eq!(all("    a\n\n    b"), [1, 1, 1]);
    assert_eq!(all("    a\n\n\n\n    b"), [1, 1, 1, 1, 1]);
}

#[test]
fn a_blank_line_before_a_shallower_one_takes_the_next_line_s_next_level() {
    // previous 8, next 4, not off-side: `1 + floor(4 / 4)`: the guide of the block that ended
    // continues through the blank line.
    assert_eq!(all("        a\n\n    b"), [2, 2, 1]);
}

#[test]
fn off_side_languages_end_the_block_at_the_blank_line() {
    let mut ed = editor_with(
        "        a\n\n    b|",
        Some("python"),
        EditorOptions::default(),
    );
    // `Math.ceil(next / indentSize)`.
    assert_eq!(guides(&ed, 0..3), [2, 1, 1]);
    ed.set_language(nv_syntax::LanguageRegistry::builtin().by_id("rust"));
    assert_eq!(guides(&ed, 0..3), [2, 2, 1]);
}

#[test]
fn blank_lines_at_the_edges_of_the_file_have_no_guides() {
    assert_eq!(all("\n    a\n"), [0, 1, 0]);
    assert_eq!(all("\n\n\n"), [0, 0, 0, 0]);
    assert_eq!(all("    a\n\n\n"), [1, 0, 0, 0]);
}

#[test]
fn whitespace_only_lines_are_blank_lines() {
    assert_eq!(all("    a\n        \n    b"), [1, 1, 1]);
}

#[test]
fn a_blank_run_far_from_its_neighbours_inherits_from_them() {
    let mut text = String::from("    a\n");
    text.push_str(&"\n".repeat(500));
    text.push_str("        b\n");
    let ed = editor(&format!("{text}|"));
    let g = guides(&ed, 100..104);
    assert_eq!(g, [2, 2, 2, 2]);
}

#[test]
fn the_blank_line_search_gives_up_instead_of_walking_a_huge_file() {
    let mut text = String::from("    a\n");
    text.push_str(&"\n".repeat(30_000));
    text.push_str("    b\n");
    let ed = editor(&format!("{text}|"));
    // Out of reach of both neighbours: no guide rather than a scan of the whole file.
    assert_eq!(guides(&ed, 15_000..15_001), [0]);
    // The line above is in reach, the one below is not: a blank line needs both.
    assert_eq!(guides(&ed, 5..6), [0]);
}

#[test]
fn rows_with_a_gap_search_again_for_their_neighbours() {
    // Folded rows: 1 and 7 are shown, 2..6 are not.
    let ed = editor("a\n    b\n\n    c\n        d\n\n    e|");
    assert_eq!(
        ed.indent_guides(&[2, 5]),
        [1, 2],
        "blank rows 2 and 5 sit between the lines around them in the buffer"
    );
    assert_eq!(ed.indent_guides(&[1, 2, 3]), [1, 1, 1]);
}

#[test]
fn rows_past_the_end_of_the_buffer_have_no_guides() {
    let ed = editor("    a|");
    assert_eq!(ed.indent_guides(&[0, 7, 99]), [1, 0, 0]);
}

#[test]
fn the_active_guide_of_a_line_inside_a_block() {
    let ed = editor(&format!("{CODE}|"));
    // `y();` is at level 2: the guide runs over the lines of that level around it.
    assert_eq!(active(&ed, 2), (2, 3, 2));
    assert_eq!(active(&ed, 3), (2, 3, 2));
}

#[test]
fn the_active_guide_of_a_line_that_opens_a_block_is_the_block_s() {
    let ed = editor(&format!("{CODE}|"));
    // `if x {` is level 1, the next line is level 2: the inner guide, over its lines.
    assert_eq!(active(&ed, 1), (2, 3, 2));
    // `fn a() {` (level 0): the level-1 guide, from the next line to the closing brace's.
    assert_eq!(active(&ed, 0), (1, 4, 1));
}

#[test]
fn the_active_guide_of_a_closing_line_is_the_block_it_closes() {
    let ed = editor(&format!("{CODE}|"));
    assert_eq!(active(&ed, 4), (2, 3, 2));
    assert_eq!(active(&ed, 5), (1, 4, 1));
}

#[test]
fn a_cursor_on_a_blank_line_takes_the_guide_the_line_has() {
    let ed = editor("a\n    b\n\n    c|");
    assert_eq!(guides(&ed, 2..3), [1]);
    assert_eq!(active(&ed, 2), (1, 3, 1));
}

#[test]
fn a_line_without_indentation_between_unindented_lines_has_no_active_guide() {
    let ed = editor("a\nb\nc|");
    assert_eq!(active(&ed, 1), (1, 1, 0));
}

#[test]
fn the_active_guide_stops_at_the_lines_asked_for() {
    let ed = editor(&format!("{CODE}|"));
    // Only lines 2..=2 asked for: the scan goes one line past either end and no further.
    let g = ed.active_indent_guide(2, 2, 2);
    assert_eq!((g.start_line, g.end_line, g.indent), (2, 3, 2));
    let g = ed.active_indent_guide(3, 3, 3);
    assert_eq!((g.start_line, g.end_line, g.indent), (2, 3, 2));
}

#[test]
fn the_active_guide_reads_one_line_past_the_lines_shown() {
    let ed = editor(&format!("{}|", "    x\n".repeat(10)));
    let g = ed.active_indent_guide(5, 5, 5);
    assert_eq!((g.start_line, g.end_line, g.indent), (4, 6, 1));
    let g = ed.active_indent_guide(5, 0, 9);
    assert_eq!((g.start_line, g.end_line, g.indent), (0, 9, 1));
}

#[test]
fn the_active_guide_scan_is_bounded() {
    let mut text = String::from("a\n");
    text.push_str(&"    b\n".repeat(100_000));
    let ed = editor(&format!("{text}|"));
    let n = 100_001;
    let t = std::time::Instant::now();
    let g = ed.active_indent_guide(50_000, 0, n);
    assert_eq!(g.indent, 1);
    assert!(g.start_line <= 50_000 && g.end_line >= 50_000);
    assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
}

#[test]
fn the_pure_functions_agree_with_the_editor() {
    let lines = ["a", "    b", "", "    c"];
    let level = |i: usize| lines.get(i).and_then(|l| indent_width(l, 4));
    let g = lines_indent_guides(&[0, 1, 2, 3], 4, &level, 4, false);
    assert_eq!(g, [0, 1, 1, 1]);
    let a: ActiveGuide = active_indent_guide(2, 0, 3, 4, &level, 4, false);
    assert_eq!((a.start_line, a.end_line, a.indent), (1, 3, 1));
}

fn lcg(seed: &mut u64) -> usize {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as usize
}

/// The definition, a line at a time: a blank line takes its nearest non-blank neighbours.
fn direct(lines: &[String], row: usize, indent: u32, off_side: bool) -> u32 {
    let level = |i: usize| indent_width(&lines[i], 4);
    if let Some(v) = level(row) {
        return v.div_ceil(indent);
    }
    let prev = (0..row).rev().find_map(level);
    let next = (row + 1..lines.len()).find_map(level);
    match (prev, next) {
        (Some(t), Some(i)) => {
            if t < i {
                1 + t / indent
            } else if t == i || off_side {
                i.div_ceil(indent)
            } else {
                1 + i / indent
            }
        }
        _ => 0,
    }
}

#[test]
fn random_texts_give_the_per_line_definition() {
    let mut seed = 7;
    for _ in 0..200 {
        let n = 1 + lcg(&mut seed) % 40;
        let lines: Vec<String> = (0..n)
            .map(|_| match lcg(&mut seed) % 4 {
                0 => String::new(),
                1 => " ".repeat(lcg(&mut seed) % 12),
                2 => format!("{}x", " ".repeat(lcg(&mut seed) % 12)),
                _ => format!("{}\tx", "\t".repeat(lcg(&mut seed) % 3)),
            })
            .collect();
        let level = |i: usize| lines.get(i).and_then(|l| indent_width(l, 4));
        for off_side in [false, true] {
            let rows: Vec<usize> = (0..n).collect();
            let got = lines_indent_guides(&rows, n, &level, 4, off_side);
            let want: Vec<u32> = (0..n).map(|r| direct(&lines, r, 4, off_side)).collect();
            assert_eq!(got, want, "{lines:?} off_side {off_side}");
            // Any run of rows, and any pair with a gap, sees the same.
            let from = lcg(&mut seed) % n;
            let to = from + lcg(&mut seed) % (n - from);
            let run: Vec<usize> = (from..=to).collect();
            let got = lines_indent_guides(&run, n, &level, 4, off_side);
            assert_eq!(got, want[from..=to], "{lines:?} rows {from}..={to}");
            let gap: Vec<usize> = (0..n)
                .filter(|_| lcg(&mut seed).is_multiple_of(3))
                .collect();
            let got = lines_indent_guides(&gap, n, &level, 4, off_side);
            let want_gap: Vec<u32> = gap.iter().map(|&r| want[r]).collect();
            assert_eq!(got, want_gap, "{lines:?} rows {gap:?}");
        }
    }
}

#[test]
fn the_active_guide_covers_its_line_and_stays_inside_the_block() {
    let mut seed = 11;
    for _ in 0..200 {
        let n = 1 + lcg(&mut seed) % 30;
        let lines: Vec<String> = (0..n)
            .map(|_| match lcg(&mut seed) % 5 {
                0 => String::new(),
                _ => format!("{}x", " ".repeat(4 * (lcg(&mut seed) % 4))),
            })
            .collect();
        let level = |i: usize| lines.get(i).and_then(|l| indent_width(l, 4));
        let row = lcg(&mut seed) % n;
        let g = active_indent_guide(row, 0, n - 1, n, &level, 4, false);
        // The guide of the line, or of the block the line opens or closes next to it.
        assert!(
            g.start_line <= row + 1 && row <= g.end_line + 1,
            "{lines:?} {row} {g:?}"
        );
        assert!(g.end_line < n, "{lines:?}");
        // Every line of the active range is at least as deep as its guide.
        let rows: Vec<usize> = (g.start_line..=g.end_line).collect();
        let got = lines_indent_guides(&rows, n, &level, 4, false);
        if g.indent > 0 {
            assert!(got.iter().all(|&l| l >= g.indent), "{lines:?} {row} {g:?}");
        }
    }
}
