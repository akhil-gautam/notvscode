//! The editor's hidden rows and display rows against a naive model, under random edits that
//! cross folds: single and multi-cursor typing, edits that start above a header and end in
//! its body, pastes at a header end, undo and redo.
use nv_command::Args;
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions};
use nv_text::{SelRange, Selections};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Toggle(usize),
    /// Replace the text between two byte positions (as fractions of the length) with this.
    Replace(u16, u16, String),
    /// Insert the same text at several cursors at line starts or ends.
    Multi(Vec<(u16, bool)>, String),
    Undo,
    Redo,
    Refresh,
}

fn text_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec((0usize..4, "[a-z]{0,3}"), 3..24).prop_map(|rows| {
        rows.into_iter()
            .map(|(depth, word)| format!("{}{word}", "    ".repeat(depth)))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..8).prop_map(Op::Toggle),
        (
            0u16..1000,
            0u16..1000,
            prop_oneof![
                Just(String::new()),
                Just("x".to_string()),
                Just("\n".to_string()),
                Just("\n    y\n".to_string()),
                Just("a\nb\nc".to_string()),
            ]
        )
            .prop_map(|(a, b, t)| Op::Replace(a, b, t)),
        (
            prop::collection::vec((0u16..1000, any::<bool>()), 1..4),
            prop_oneof![Just("z".to_string()), Just("\n".to_string())]
        )
            .prop_map(|(c, t)| Op::Multi(c, t)),
        Just(Op::Undo),
        Just(Op::Redo),
        Just(Op::Refresh),
    ]
}

fn at(ed: &Editor, frac: u16) -> usize {
    let rope = ed.rope();
    let target = rope.len_bytes() * usize::from(frac) / 1000;
    rope.clip(target, nv_text::Bias::Left)
}

fn line_edge(ed: &Editor, frac: u16, end: bool) -> usize {
    let rope = ed.rope();
    let row = rope.byte_to_line(at(ed, frac));
    let range = rope.line_range(row);
    if end { range.end } else { range.start }
}

fn apply(ed: &mut Editor, op: &Op) {
    match op {
        Op::Toggle(i) => {
            let n = ed.folding().regions().len();
            if n > 0 {
                ed.fold_toggle(&[i % n]);
            }
        }
        Op::Replace(a, b, text) => {
            let (a, b) = (at(ed, *a), at(ed, *b));
            ed.set_selections(Selections::single(SelRange::new(a, b)));
            type_into(ed, text);
        }
        Op::Multi(cursors, text) => {
            let ranges: Vec<SelRange> = cursors
                .iter()
                .map(|&(f, end)| SelRange::cursor(line_edge(ed, f, end)))
                .collect();
            ed.set_selections(Selections::from_ranges(ranges, 0));
            type_into(ed, text);
        }
        Op::Undo => {
            let _ = ed.run("undo", &Args::none());
        }
        Op::Redo => {
            let _ = ed.run("redo", &Args::none());
        }
        Op::Refresh => {
            ed.refresh_folding();
        }
    }
}

/// Hidden rows and the display rows, from the model alone. Between a fold operation or refresh
/// and the next edit the display hides exactly the model's rows (`settled`); after an edit it may
/// show more (rows a newline inserted after a visible row, until the refresh), never fewer.
fn check(ed: &Editor, label: &str, settled: bool) -> Result<(), TestCaseError> {
    let rope = ed.rope();
    let lines = rope.len_lines() as u32;
    let mut model = vec![false; lines as usize];
    for r in ed.folding().hidden_ranges() {
        for row in r.start..r.end.min(lines) {
            model[row as usize] = true;
        }
    }
    model[0] = false;
    let mut hidden = vec![false; lines as usize];
    for r in ed.display_map().hidden() {
        for row in r.start..r.end.min(lines) {
            hidden[row as usize] = true;
        }
    }
    hidden[0] = false;
    for row in 0..lines as usize {
        prop_assert!(
            !hidden[row] || model[row],
            "{}: row {} is hidden by the display but not by the regions",
            label,
            row
        );
        prop_assert!(
            !settled || hidden[row] == model[row],
            "{}: row {} differs from the regions after a fold operation or refresh",
            label,
            row
        );
    }
    let visible: Vec<u32> = (0..lines).filter(|&r| !hidden[r as usize]).collect();
    prop_assert_eq!(
        ed.display_row_count() as usize,
        visible.len(),
        "{}: display_row_count == lines - hidden rows",
        label
    );
    let map = ed.display_map();
    for (d, &b) in visible.iter().enumerate() {
        prop_assert_eq!(
            map.buffer_row_of(&rope, d as u32),
            b,
            "{}: row {}",
            label,
            d
        );
        prop_assert_eq!(
            map.first_row_of(&rope, b),
            d as u32,
            "{}: first_row_of {}",
            label,
            b
        );
    }
    // A hidden row answers with the row of its header above.
    for b in 0..lines {
        let d = map.first_row_of(&rope, b);
        prop_assert!(d < visible.len() as u32);
        prop_assert!(
            visible[d as usize] <= b,
            "{}: hidden {} maps above",
            label,
            b
        );
    }
    Ok(())
}

/// The bundle's refresh opens a region when a selection's *start* is inside it
/// (`FoldingModel.update`'s `startsInside`), so that is what is visible afterwards.
fn selection_starts_visible(ed: &Editor) -> bool {
    let rope = ed.rope();
    let hidden = ed.display_map().hidden().to_vec();
    ed.selections().ranges().iter().all(|r| {
        let row = rope.byte_to_line(r.start()) as u32;
        !hidden.iter().any(|h| h.start <= row && row < h.end)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn hidden_and_display_rows_match_the_naive_model_under_edits_across_folds(
        text in text_strategy(),
        ops in prop::collection::vec(op_strategy(), 1..14),
    ) {
        let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
        ed.refresh_folding();
        // Fold a few regions to start with.
        let n = ed.folding().regions().len();
        for i in (0..n).step_by(2) {
            ed.fold_toggle(&[i]);
        }
        check(&ed, "start", true)?;
        for (i, op) in ops.iter().enumerate() {
            apply(&mut ed, op);
            check(&ed, &format!("after op {i}: {op:?}"), matches!(op, Op::Toggle(_) | Op::Refresh))?;
            // The delayed refresh (200 ms in the view) leaves nothing selected in a hidden row.
            if matches!(op, Op::Refresh) {
                prop_assert!(selection_starts_visible(&ed), "after a refresh no selection starts in a hidden row: {op:?}");
            }
        }
        ed.refresh_folding();
        check(&ed, "final", true)?;
        prop_assert!(selection_starts_visible(&ed));
    }
}
