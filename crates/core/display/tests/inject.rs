use nv_display::{DisplayMap, InjectSide, InjectStyle, Injection, MAX_RENDER_LINE_UTF16};
use nv_syntax::HighlightId;
use nv_text::{Bias, Rope};
use proptest::prelude::*;

fn inj(offset: usize, text: &str, side: InjectSide, id: u64) -> Injection {
    Injection {
        offset,
        text: text.into(),
        side,
        style: InjectStyle::Plain,
        id,
    }
}

fn line(
    text: &str,
    injections: &[Injection],
    highlights: &[(std::ops::Range<usize>, HighlightId)],
) -> nv_display::DisplayLine {
    let rope = Rope::from_str(text);
    DisplayMap::new(4)
        .lines_with(&rope, 0..1, highlights, injections)
        .remove(0)
}

#[test]
fn a_before_injection_draws_left_of_its_char_and_the_caret_sits_after_it() {
    let l = line("ab", &[inj(1, "X: ", InjectSide::Before, 7)], &[]);
    assert_eq!(l.text, "aX: b");
    assert_eq!(l.injected[0].text_range, 1..4);
    assert_eq!(l.injected[0].id, 7);
    assert_eq!(l.text_index(1), 4);
    assert_eq!(l.text_index(0), 0);
    assert_eq!(l.text_index(2), 5);
}

#[test]
fn an_after_injection_draws_right_of_its_char_and_the_caret_sits_before_it() {
    let l = line("ab", &[inj(1, "=>", InjectSide::After, 1)], &[]);
    assert_eq!(l.text, "a=>b");
    assert_eq!(l.text_index(1), 1);
    assert_eq!(l.text_index(2), 4);
}

#[test]
fn before_and_after_at_one_offset_put_the_caret_after_the_before_group() {
    let l = line(
        "xy",
        &[
            inj(1, "A", InjectSide::After, 1),
            inj(1, "B", InjectSide::Before, 2),
        ],
        &[],
    );
    assert_eq!(l.text, "xABy");
    assert_eq!(l.text_index(1), 3);
    // the same group given in the other order lays out the same
    let l = line(
        "xy",
        &[
            inj(1, "B", InjectSide::Before, 2),
            inj(1, "A", InjectSide::After, 1),
        ],
        &[],
    );
    assert_eq!(l.text, "xABy");
}

#[test]
fn buffer_col_inside_an_injection_is_where_it_is_attached() {
    let l = line("ab", &[inj(1, "X: ", InjectSide::Before, 7)], &[]);
    assert_eq!(l.buffer_col(2, Bias::Left), 1);
    assert_eq!(l.buffer_col(2, Bias::Right), 1);
    assert_eq!(l.buffer_col(5, Bias::Left), 2);
    assert_eq!(l.buffer_col(1, Bias::Left), 1, "the start of the hint");
    assert_eq!(l.buffer_col(4, Bias::Left), 1, "the end of the hint");
}

#[test]
fn injected_text_is_its_own_chunk_with_no_highlight() {
    let l = line(
        "ab",
        &[inj(1, "X: ", InjectSide::Before, 7)],
        &[(0..2, HighlightId(3))],
    );
    let chunks: Vec<_> = l
        .chunks
        .iter()
        .map(|c| (&l.text[c.range.clone()], c.highlight))
        .collect();
    assert_eq!(
        chunks,
        [
            ("a", Some(HighlightId(3))),
            ("X: ", None),
            ("b", Some(HighlightId(3)))
        ]
    );
    // an unhighlighted char after the hint does not merge into the hint's chunk
    let l = line("ab", &[inj(1, "X", InjectSide::Before, 7)], &[]);
    assert_eq!(l.chunks.len(), 3);
}

#[test]
fn an_injection_inside_a_char_snaps_to_the_char_start() {
    let l = line("é", &[inj(1, "X", InjectSide::Before, 1)], &[]);
    assert_eq!(l.injected[0].buffer_col, 0);
    assert_eq!(l.text, "Xé");
}

#[test]
fn an_injection_past_the_end_is_clamped_to_the_line_end() {
    let l = line("ab", &[inj(99, "X: ", InjectSide::Before, 1)], &[]);
    assert_eq!(l.injected[0].buffer_col, 2);
    assert_eq!(l.text, "abX: ");
    assert_eq!(l.text_index(2), 5);
}

#[test]
fn an_after_injection_at_the_line_end_keeps_the_caret_before_it() {
    let l = line("ab", &[inj(2, "\u{22ef}", InjectSide::After, 1)], &[]);
    assert_eq!(l.text, "ab\u{22ef}");
    assert_eq!(l.text_index(2), 2);
    assert_eq!(l.text_index(99), 2);
}

#[test]
fn injections_past_the_rendered_prefix_are_dropped() {
    let text = "a".repeat(MAX_RENDER_LINE_UTF16 + 10);
    let l = line(
        &text,
        &[inj(text.len() - 1, "X", InjectSide::Before, 1)],
        &[],
    );
    assert!(l.injected.is_empty());
    assert!(l.truncated);
    assert_eq!(l.text.len(), MAX_RENDER_LINE_UTF16);
}

#[test]
fn tabs_and_control_chars_expand_around_an_injection() {
    let l = line("\tb", &[inj(1, "i", InjectSide::Before, 1)], &[]);
    assert_eq!(l.text, "    ib");
    assert_eq!(l.text_index(1), 5);
    assert_eq!(l.buffer_col(5, Bias::Left), 1);
    assert_eq!(l.buffer_col(2, Bias::Left), 0, "inside the tab");
    let l = line("\u{1}b", &[inj(1, "i", InjectSide::Before, 1)], &[]);
    assert_eq!(l.text, "\u{2401}ib");
    assert_eq!(l.buffer_col(l.text_index(1), Bias::Left), 1);
}

#[test]
fn injections_land_on_their_own_rows() {
    let rope = Rope::from_str("ab\ncd\nef");
    let map = DisplayMap::new(4);
    let lines = map.lines_with(
        &rope,
        0..3,
        &[],
        &[
            inj(4, "X", InjectSide::Before, 1),
            inj(8, "Y", InjectSide::After, 2),
        ],
    );
    assert_eq!(lines[0].text, "ab");
    assert_eq!(lines[1].text, "cXd");
    assert_eq!(lines[2].text, "efY");
    assert_eq!(lines[2].injected[0].buffer_col, 2);
    // `lines` is `lines_with` and no injections
    assert_eq!(map.lines(&rope, 0..3, &[])[1].text, "cd");
}

proptest! {
    #[test]
    fn any_injections_leave_the_buffer_text_intact(
        lines in proptest::collection::vec("[a-zé\t😀]{0,8}", 1..6),
        injections in proptest::collection::vec((0usize..80, "[xy😀]{0,3}", any::<bool>()), 0..8),
    ) {
        let text = lines.join("\n");
        let rope = Rope::from_str(&text);
        let map = DisplayMap::new(4);
        let mut injections: Vec<Injection> = injections
            .into_iter()
            .enumerate()
            .map(|(i, (offset, t, before))| {
                inj(offset, &t, if before { InjectSide::Before } else { InjectSide::After }, i as u64)
            })
            .collect();
        injections.sort_by_key(|i| i.offset);
        let rows = 0..lines.len() as u32;
        let with = map.lines_with(&rope, rows.clone(), &[], &injections);
        let without = map.lines(&rope, rows, &[]);
        for (w, wo) in with.iter().zip(&without) {
            let mut stripped = w.text.clone();
            for span in w.injected.iter().rev() {
                stripped.replace_range(span.text_range.clone(), "");
            }
            prop_assert_eq!(&stripped, &wo.text);
            let covered: usize = w.chunks.iter().map(|c| c.range.len()).sum();
            prop_assert_eq!(covered, w.text.len());
            for ix in 0..=w.text.len() + 1 {
                let col = w.buffer_col(ix, Bias::Left);
                prop_assert!(col <= w.buffer_len);
                let _ = w.text_index(col);
            }
        }
    }
}
