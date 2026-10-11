//! Inline injections: text the buffer does not have, owned by a feature, following edits.
use nv_display::{InjectSide, InjectStyle, Injection};
use nv_editor::{
    InjectOwner,
    testing::{editor, exec, type_into},
};
use nv_text::{SelRange, Selections};

fn hint(offset: usize, side: InjectSide) -> Injection {
    Injection {
        offset,
        text: "h".into(),
        side,
        style: InjectStyle::Plain,
        id: offset as u64,
    }
}

fn offsets(ed: &nv_editor::Editor) -> Vec<usize> {
    ed.injections().map(|(_, i)| i.offset).collect()
}

#[test]
fn injections_follow_edits() {
    let mut ed = editor("ab|c");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![hint(2, InjectSide::Before)]);
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "xx");
    assert_eq!(ed.injections().next().unwrap().1.offset, 4);
    exec(&mut ed, "undo");
    assert_eq!(ed.injections().next().unwrap().1.offset, 2);
}

#[test]
fn an_after_injection_stays_with_the_char_before_it_when_text_is_typed_at_its_offset() {
    let mut ed = editor("ab|c");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![hint(2, InjectSide::After)]);
    type_into(&mut ed, "z");
    assert_eq!(offsets(&ed), [2]);

    let mut ed = editor("ab|c");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![hint(2, InjectSide::Before)]);
    type_into(&mut ed, "z");
    assert_eq!(offsets(&ed), [3]);
}

#[test]
fn a_deleted_range_collapses_injections_inside_it_to_its_start() {
    let mut ed = editor("«abcde»fg");
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![
            hint(2, InjectSide::Before),
            hint(3, InjectSide::Before),
            hint(4, InjectSide::Before),
        ],
    );
    ed.set_selections(Selections::single(SelRange::new(2, 5)));
    exec(&mut ed, "deleteLeft");
    assert_eq!(offsets(&ed), [2, 2, 2]);
}

#[test]
fn an_owner_replaces_only_its_own_items() {
    let mut ed = editor("abcdef|");
    ed.set_injections(InjectOwner::FOLDING, vec![hint(3, InjectSide::After)]);
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![hint(1, InjectSide::Before), hint(5, InjectSide::Before)],
    );
    assert_eq!(ed.injections().len(), 3);
    assert_eq!(offsets(&ed), [1, 3, 5], "sorted by offset across owners");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![]);
    assert_eq!(ed.injections().len(), 1);
    assert_eq!(ed.injections().next().unwrap().0, InjectOwner::FOLDING);
}

#[test]
fn injections_are_clamped_to_the_text_and_to_char_boundaries() {
    let mut ed = editor("é|b");
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![hint(1, InjectSide::Before), hint(99, InjectSide::After)],
    );
    assert_eq!(offsets(&ed), [0, 3]);
}

#[test]
fn display_lines_carry_the_injections_of_their_rows() {
    let mut ed = editor("a|\nb\nc");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![hint(4, InjectSide::Before)]);
    let lines = ed.display_lines(0..3);
    assert_eq!(
        lines.iter().map(|l| l.injected.len()).collect::<Vec<_>>(),
        [0, 0, 1]
    );
    assert_eq!(lines[2].text, "hc");
}

#[test]
fn injection_generation_bumps_on_set_and_on_edits_that_move_them() {
    let mut ed = editor("|abc");
    let g = ed.injection_generation();
    type_into(&mut ed, "x");
    assert_eq!(ed.injection_generation(), g, "no injections to move");
    ed.set_injections(InjectOwner::INLAY_HINTS, vec![hint(3, InjectSide::Before)]);
    assert!(ed.injection_generation() > g, "set bumps it");
    let g = ed.injection_generation();
    type_into(&mut ed, "y");
    assert!(ed.injection_generation() > g, "an edit above moved it");
}

#[test]
fn an_edit_that_moves_no_fold_rebuilds_no_placeholder() {
    let mut ed = nv_editor::testing::editor_with(
        "|a\n    b\n    c\nd\ne\n    f\n    g\nh",
        None,
        nv_editor::EditorOptions::default(),
    );
    ed.refresh_folding();
    let i = ed
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 2))
        .unwrap();
    ed.fold_toggle(&[i]);
    assert_eq!(ed.injections().len(), 1);
    // Typing in the last row: the fold's rows, its header and its placeholder stay put.
    let end = ed.rope().len_bytes();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    let (builds, generation) = (ed.fold_placeholder_builds(), ed.injection_generation());
    type_into(&mut ed, "x");
    type_into(&mut ed, "y");
    assert_eq!(ed.injection_generation(), generation);
    assert_eq!(
        ed.fold_placeholder_builds(),
        builds,
        "the placeholders were not rebuilt"
    );
}
