use nv_display::{ColumnRun, DisplayLine, DisplayMap, DisplayPoint, MAX_RENDER_LINE_UTF16};
use nv_syntax::HighlightId;
use nv_text::{Bias, Rope};
use proptest::prelude::*;

#[test]
fn tabs_expand_to_the_next_stop() {
    let rope = Rope::from_str("a\tb\n\t\tc");
    let map = DisplayMap::new(4);
    assert_eq!(
        map.to_display(&rope, 2),
        DisplayPoint::new(0, 4),
        "b after the tab"
    );
    assert_eq!(map.to_display(&rope, 6), DisplayPoint::new(1, 8));
    assert_eq!(map.to_buffer(&rope, DisplayPoint::new(0, 2), Bias::Left), 1);
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(0, 2), Bias::Right),
        2
    );
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(0, 99), Bias::Left),
        3,
        "past end → line end"
    );
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(9, 0), Bias::Left),
        4,
        "past last row → last row"
    );
    let lines = map.lines(&rope, 0..2, &[]);
    assert_eq!(lines[0].text, "a   b");
    assert_eq!(lines[1].text, "        c");
}

#[test]
fn text_index_and_buffer_col_map_through_substitutions() {
    let rope = Rope::from_str("x\ty\u{1}z");
    let line = &DisplayMap::new(4).lines(&rope, 0..1, &[])[0];
    assert_eq!(line.text, "x   y\u{2401}z");
    assert_eq!(line.text_index(0), 0);
    assert_eq!(line.text_index(2), 4, "y sits after 3 spaces");
    assert_eq!(
        line.text_index(4),
        8,
        "z sits after the 3-byte control picture"
    );
    assert_eq!(line.text_index(99), line.text.len());
    assert_eq!(line.buffer_col(2, Bias::Left), 1, "inside the tab");
    assert_eq!(line.buffer_col(2, Bias::Right), 2);
    assert_eq!(line.buffer_col(4, Bias::Left), 2);
    assert_eq!(line.buffer_col(8, Bias::Left), 4);
    assert_eq!(line.buffer_col(999, Bias::Left), 5);
}

#[test]
fn highlights_become_chunks_in_text_coordinates() {
    let rope = Rope::from_str("ab\tcd\nef");
    let hl = [(1..3, HighlightId(2)), (6..7, HighlightId(5))];
    let lines = DisplayMap::new(2).lines(&rope, 0..2, &hl);
    let chunks: Vec<_> = lines[0]
        .chunks
        .iter()
        .map(|c| (&lines[0].text[c.range.clone()], c.highlight))
        .collect();
    assert_eq!(
        chunks,
        vec![("a", None), ("b  ", Some(HighlightId(2))), ("cd", None)],
        "the tab keeps its highlight across its expansion"
    );
    let second: Vec<_> = lines[1].chunks.iter().map(|c| c.highlight).collect();
    assert_eq!(second, vec![Some(HighlightId(5)), None]);
}

#[test]
fn long_lines_are_cut_at_the_vs_code_limit_in_utf16_units() {
    let map = DisplayMap::new(4);
    // 2-byte chars are one UTF-16 unit each: the cut is 10 000 chars, 20 000 bytes.
    let rope = Rope::from_str(&"é".repeat(MAX_RENDER_LINE_UTF16 + 1));
    let line = &map.lines(&rope, 0..1, &[])[0];
    assert!(line.truncated);
    assert_eq!(line.text.chars().count(), MAX_RENDER_LINE_UTF16);
    assert_eq!(line.buffer_len, 2 * MAX_RENDER_LINE_UTF16);
    assert_eq!(map.render_range(&rope, 0..1), 0..2 * MAX_RENDER_LINE_UTF16);

    // Exactly at the limit: not cut.
    let rope = Rope::from_str(&"é".repeat(MAX_RENDER_LINE_UTF16));
    assert!(!map.lines(&rope, 0..1, &[])[0].truncated);

    // "a" then emoji (two units each): unit 10 000 falls inside an emoji, which is dropped
    // whole, so the cut walks back to the char boundary before it.
    let text = format!("a{}", "😀".repeat(MAX_RENDER_LINE_UTF16 / 2));
    let rope = Rope::from_str(&text);
    let line = &map.lines(&rope, 0..1, &[])[0];
    assert!(line.truncated);
    let kept = 1 + 4 * (MAX_RENDER_LINE_UTF16 / 2 - 1);
    assert_eq!(line.buffer_len, kept);
    assert_eq!(line.text, text[..kept]);
    assert_eq!(map.render_range(&rope, 0..1), 0..kept);
    assert_eq!(line.text_index(kept + 2), line.text.len());
}

#[test]
fn to_display_never_panics_inside_a_char_or_a_crlf() {
    let rope = Rope::from_str("aé\t😀\r\nb\u{1}\r\n\u{2028}");
    let map = DisplayMap::new(4);
    for o in 0..=rope.len_bytes() + 2 {
        let clipped = rope.clip(o, Bias::Left);
        assert_eq!(
            map.to_display(&rope, o),
            map.to_display(&rope, clipped),
            "offset {o}"
        );
    }
    assert_eq!(
        map.to_display(&rope, 2),
        DisplayPoint::new(0, 1),
        "inside é"
    );
    assert_eq!(
        map.to_display(&rope, 5),
        DisplayPoint::new(0, 4),
        "inside 😀"
    );
    assert_eq!(
        map.to_display(&rope, 9),
        DisplayPoint::new(0, 6),
        "inside CRLF (the astral char is two columns)"
    );
}

#[test]
fn tab_size_is_clamped_like_vs_code() {
    let mut map = DisplayMap::new(u32::MAX);
    assert_eq!(map.tab_size(), 100);
    let rope = Rope::from_str("\tx");
    assert_eq!(map.to_display(&rope, 1), DisplayPoint::new(0, 100));
    assert_eq!(map.lines(&rope, 0..1, &[])[0].text.len(), 101);
    map.set_tab_size(&rope, 0);
    assert_eq!(map.tab_size(), 1);
    map.set_tab_size(&rope, 1000);
    assert_eq!(map.tab_size(), 100);
}

#[test]
fn text_index_and_buffer_col_clip_to_char_boundaries() {
    let rope = Rope::from_str("aéb");
    let line = &DisplayMap::new(4).lines(&rope, 0..1, &[])[0];
    assert_eq!(line.text_index(2), 1, "inside é clips left");
    assert_eq!(line.buffer_col(2, Bias::Left), 1);
    assert_eq!(line.buffer_col(2, Bias::Right), 3);
}

#[test]
fn line_and_paragraph_separators_nel_and_bom_render_as_replacement_chars() {
    // VS Code viewLineRenderer: `case 65279: case 8232: case 8233: case 133:
    // appendCharCode(65533)`.
    let rope = Rope::from_str("a\u{2028}b\u{2029}\u{85}c\u{FEFF}d");
    let map = DisplayMap::new(4);
    let line = &map.lines(&rope, 0..1, &[])[0];
    assert_eq!(line.text, "a\u{FFFD}b\u{FFFD}\u{FFFD}c\u{FFFD}d");
    assert_eq!(rope.len_lines(), 1, "none of them breaks the line");
    // U+0085 is 2 bytes, its picture 3: later columns shift by one.
    let c = rope.to_string().find('c').unwrap();
    let c_text = line.text.find('c').unwrap();
    assert_eq!(line.text_index(c), c_text);
    assert_eq!(line.buffer_col(c_text, Bias::Left), c);
    assert_eq!(
        line.buffer_col(c_text - 1, Bias::Left),
        c - 2,
        "inside the NEL picture"
    );
    assert_eq!(map.to_display(&rope, c), DisplayPoint::new(0, 5));
}

#[test]
fn a_column_inside_a_substituted_char_maps_to_its_start() {
    for sub in ['\u{85}', '\u{2028}', '\u{2029}', '\u{FEFF}'] {
        // A multi-byte substitution before the char too, so the shift is not zero.
        let text = format!("\u{85}a{sub}b");
        let rope = Rope::from_str(&text);
        let line = &DisplayMap::new(4).lines(&rope, 0..1, &[])[0];
        let start = text.rfind(sub).unwrap();
        let start_text = line.text.find('a').unwrap() + 1;
        for mid in start + 1..start + sub.len_utf8() {
            assert_eq!(
                line.text_index(mid),
                start_text,
                "{sub:?}: column {mid} is inside the char at {start}"
            );
        }
        assert_eq!(line.text_index(start), start_text);
    }
}

#[test]
fn rows_are_clamped_and_crlf_is_not_rendered() {
    let rope = Rope::from_str("a\r\nb");
    let map = DisplayMap::new(4);
    let lines = map.lines(&rope, 1..10, &[]);
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (lines[0].row, lines[0].buffer_start, lines[0].text.as_str()),
        (1, 3, "b")
    );
    assert!(map.lines(&rope, 5..9, &[]).is_empty());
    assert_eq!(map.render_range(&rope, 5..9), 0..0);
    assert_eq!(map.lines(&rope, 0..1, &[])[0].text, "a");
}

/// The column runs `lines` implies: one per maximal stretch of same-highlight, non-blank
/// chars of the rendered text within `columns`.
fn runs_of(line: &DisplayLine, columns: u32) -> Vec<ColumnRun> {
    let mut out: Vec<ColumnRun> = Vec::new();
    for (col, (ix, c)) in line.text.char_indices().enumerate() {
        let col = col as u32;
        if col >= columns {
            break;
        }
        if c.is_whitespace() {
            continue;
        }
        let highlight = line
            .chunks
            .iter()
            .find(|ch| ch.range.contains(&ix))
            .and_then(|ch| ch.highlight);
        match out.last_mut() {
            Some(r) if r.highlight == highlight && r.start + r.len == col => r.len += 1,
            _ => out.push(ColumnRun {
                start: col,
                len: 1,
                highlight,
            }),
        }
    }
    out
}

#[test]
fn column_runs_skip_blanks_and_stop_at_the_column_limit() {
    let rope = Rope::from_str("ab  c\n\tx\u{1}\n\u{a0}y\n");
    let hl = [(1..2, HighlightId(3))];
    let map = DisplayMap::new(4);
    let runs = map.column_runs(&rope, 0..9, &hl, 120);
    let r = |start, len, h: Option<u16>| ColumnRun {
        start,
        len,
        highlight: h.map(HighlightId),
    };
    assert_eq!(runs.len(), 4, "rows are clamped to the document");
    assert_eq!(
        runs[0].as_slice(),
        [r(0, 1, None), r(1, 1, Some(3)), r(4, 1, None)]
    );
    assert_eq!(
        runs[1].as_slice(),
        [r(4, 2, None)],
        "a tab is a gap to the next stop; a control char paints its picture"
    );
    assert_eq!(
        runs[2].as_slice(),
        [r(1, 1, None)],
        "a no-break space is blank"
    );
    assert!(runs[3].is_empty());
    let long = Rope::from_str(&"x".repeat(50));
    assert_eq!(
        map.column_runs(&long, 0..1, &[], 2)[0].as_slice(),
        [r(0, 2, None)]
    );
    assert_eq!(
        map.column_range(&long, 0..1, 2),
        0..2,
        "highlights only for the shown columns"
    );
    assert_eq!(
        map.column_range(&rope, 0..2, 5),
        0..8,
        "the last row's tab and x"
    );
}

proptest! {
    #[test]
    fn column_runs_match_the_rendered_lines(
        text in "[a\\tb\\n\\r é\u{1}\u{a0}\u{2028}]{0,60}",
        tab in 1u32..9,
        columns in 0u32..30,
    ) {
        let rope = Rope::from_str(&text);
        let map = DisplayMap::new(tab);
        let n = map.row_count(&rope);
        let hl = [(0..3, HighlightId(1)), (5..9, HighlightId(2)), (12..40, HighlightId(1))];
        let lines = map.lines(&rope, 0..n, &hl);
        let runs = map.column_runs(&rope, 0..n, &hl, columns);
        prop_assert_eq!(runs.len(), lines.len());
        for (line, runs) in lines.iter().zip(&runs) {
            prop_assert_eq!(runs.to_vec(), runs_of(line, columns), "row {}", line.row);
        }
    }

    #[test]
    fn display_round_trips_every_boundary(text in "[a\\tb\\n\\r é\u{1}]{0,40}", tab in 1u32..9) {
        let rope = Rope::from_str(&text);
        let map = DisplayMap::new(tab);
        for o in 0..=rope.len_bytes() {
            let p = map.to_display(&rope, o);
            prop_assert_eq!(p, map.to_display(&rope, rope.clip(o, Bias::Left)));
            if !rope.is_boundary(o) { continue; }
            prop_assert_eq!(map.to_buffer(&rope, p, Bias::Left), o, "offset {} → {:?}", o, p);
            let row = p.row as usize;
            let line = &map.lines(&rope, p.row..p.row + 1, &[])[0];
            let col = o - rope.line_to_byte(row);
            prop_assert_eq!(line.buffer_col(line.text_index(col), Bias::Left), col);
        }
    }
}
