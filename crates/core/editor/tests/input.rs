use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with, marked},
};

#[test]
fn committed_text_without_a_range_types_like_the_type_command() {
    let mut ed = editor("a|\nb|");
    ed.input_text(None, "(").unwrap();
    assert_eq!(marked(&ed), "a(|)\nb(|)");
}

#[test]
fn composition_marks_then_commits_on_the_primary_cursor() {
    let mut ed = editor("x|");
    let m = ed.input_marked(None, "n", None).unwrap();
    assert_eq!(m, Some(1..2));
    let m = ed.input_marked(m, "に", None).unwrap();
    assert_eq!(m, Some(1..4));
    assert_eq!(marked(&ed), "xに|");
    ed.input_text(m, "日").unwrap();
    assert_eq!(marked(&ed), "x日|");
    // The whole composition is one undo step.
    ed.run("undo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "x|");
}

#[test]
fn dead_key_composition_replaces_the_accent() {
    // opt+e then e on macOS: mark "´", then commit "é" over it.
    let mut ed = editor("caf|");
    let m = ed.input_marked(None, "´", Some(2..2)).unwrap();
    assert_eq!(marked(&ed), "caf´|");
    ed.input_text(m, "é").unwrap();
    assert_eq!(marked(&ed), "café|");
}

#[test]
fn empty_composition_removes_the_marked_text() {
    let mut ed = editor("a|");
    let m = ed.input_marked(None, "k", None).unwrap();
    assert_eq!(ed.input_marked(m, "", None).unwrap(), None);
    assert_eq!(marked(&ed), "a|");
}

#[test]
fn out_of_range_input_is_clamped() {
    let mut ed = editor("ab|");
    ed.input_text(Some(10..20), "c").unwrap();
    assert_eq!(marked(&ed), "abc|");
}

#[test]
fn read_only_ignores_input() {
    let options = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a|", None, options);
    ed.input_text(None, "b").unwrap();
    assert_eq!(ed.input_marked(None, "c", None).unwrap(), None);
    assert_eq!(marked(&ed), "a|");
}

#[test]
fn only_an_active_composition_joins_the_previous_undo_step() {
    // A marked range without an active composition (e.g. reconversion) is a new step.
    let mut ed = editor("ab|");
    ed.run("deleteLeft", &nv_command::Args::none()).unwrap();
    ed.input_marked(Some(1..1), "k", None).unwrap();
    assert_eq!(marked(&ed), "ak|");
    ed.run("undo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "a|");
    // A command ends the composition: the next marked text does not join what came before.
    let mut ed = editor("|");
    let m = ed.input_marked(None, "k", None).unwrap();
    ed.run("cursorLeft", &nv_command::Args::none()).unwrap();
    ed.run("cursorRight", &nv_command::Args::none()).unwrap();
    ed.input_marked(m, "x", None).unwrap();
    ed.run("undo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "k|");
}

#[test]
fn ending_a_composition_starts_the_next_one_as_its_own_undo_step() {
    // macOS `unmarkText` (an input source switch, or an IME committing in place) keeps the
    // marked text and ends the composition.
    let mut ed = editor("|");
    ed.input_marked(None, "k", None).unwrap();
    ed.end_composition();
    let m = ed.input_marked(None, "x", None).unwrap();
    ed.input_text(m, "x").unwrap();
    assert_eq!(marked(&ed), "kx|");
    ed.run("undo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "k|");
}

#[test]
fn display_lines_carry_highlights() {
    let mut ed = editor_with("fn main() {}|", Some("rust"), EditorOptions::default());
    let lines = ed.display_lines(0..5);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].chunks.iter().any(|c| c.highlight.is_some()));
    assert_eq!(ed.display_row_count(), 1);
}

#[test]
fn an_ime_selection_inside_a_multi_byte_char_is_clipped_to_its_start() {
    let mut ed = editor("x|");
    let m = ed.input_marked(None, "日本", Some(1..1)).unwrap();
    assert_eq!(m, Some(1..7));
    assert_eq!(marked(&ed), "x|日本");
    let m = ed.input_marked(m, "日本", Some(4..5)).unwrap();
    assert_eq!(m, Some(1..7));
    assert_eq!(marked(&ed), "x日|本");
}

#[test]
fn an_input_range_inside_a_multi_byte_char_is_clipped_outward() {
    let mut ed = editor("a日|b");
    ed.input_text(Some(2..3), "x").unwrap();
    assert_eq!(marked(&ed), "ax|b");
}

#[test]
fn caller_selections_outside_the_text_are_clipped() {
    let mut ed = editor("a日|b");
    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::new(2, 99)));
    assert_eq!(marked(&ed), "a«日b|»");
    ed.run("cursorLeft", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "a|日b");
}
