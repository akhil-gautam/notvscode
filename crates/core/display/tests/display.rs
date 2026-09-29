use nv_display::{DisplayMap, DisplayPoint, MAX_RENDER_LINE_BYTES};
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
fn long_lines_are_cut_at_the_vs_code_limit_on_a_char_boundary() {
    let text = "é".repeat(MAX_RENDER_LINE_BYTES);
    let rope = Rope::from_str(&text);
    let line = &DisplayMap::new(4).lines(&rope, 0..1, &[])[0];
    assert!(line.truncated);
    assert_eq!(line.text.len(), MAX_RENDER_LINE_BYTES);
    assert_eq!(line.buffer_len, MAX_RENDER_LINE_BYTES);
    assert_eq!(
        DisplayMap::new(4).render_range(&rope, 0..1),
        0..MAX_RENDER_LINE_BYTES
    );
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

proptest! {
    #[test]
    fn display_round_trips_every_boundary(text in "[a\\tb\\n\\r é\u{1}]{0,40}", tab in 1u32..9) {
        let rope = Rope::from_str(&text);
        let map = DisplayMap::new(tab);
        for o in 0..=rope.len_bytes() {
            if !rope.is_boundary(o) { continue; }
            let p = map.to_display(&rope, o);
            prop_assert_eq!(map.to_buffer(&rope, p, Bias::Left), o, "offset {} → {:?}", o, p);
            let row = p.row as usize;
            let line = &map.lines(&rope, p.row..p.row + 1, &[])[0];
            let col = o - rope.line_to_byte(row);
            prop_assert_eq!(line.buffer_col(line.text_index(col), Bias::Left), col);
        }
    }
}
