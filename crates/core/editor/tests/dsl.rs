use nv_editor::testing::{parse, render};

#[test]
fn dsl_round_trips_cursors_and_selections() {
    for s in [
        "|",
        "a|b",
        "«ab|»c",
        "«|ab»c",
        "a|b|c",
        "«x|»y«|z»",
        "é|\n|x",
    ] {
        let (text, sel) = parse(s);
        assert_eq!(render(&text, &sel), s, "round trip of {s:?}");
    }
}

#[test]
fn dsl_primary_is_the_last_range() {
    let (_, sel) = parse("a|b|c");
    assert_eq!(sel.primary().head, 2);
}

#[test]
fn dsl_bare_selection_is_forward() {
    let (text, sel) = parse("«ab»");
    assert_eq!(render(&text, &sel), "«ab|»");
}

#[test]
fn dsl_marks_a_primary_that_is_not_the_last_range() {
    let (text, sel) = parse("a‖b|c");
    assert_eq!(sel.primary().head, 1);
    assert_eq!(render(&text, &sel), "a‖b|c");
    let (text, sel) = parse("«a‖»b«|c»");
    assert_eq!(sel.primary_index(), 0);
    assert_eq!(render(&text, &sel), "«a‖»b«|c»");
    // A primary that is the last range renders as a plain `|`.
    let (text, sel) = parse("a|b‖c");
    assert_eq!(render(&text, &sel), "a|b|c");
}

#[test]
fn dsl_escapes_its_marks() {
    let (text, sel) = parse(r"a\|\|b|\\\«\»\‖");
    assert_eq!(text, r"a||b\«»‖");
    assert_eq!(sel.primary().head, 4);
    assert_eq!(render(&text, &sel), r"a\|\|b|\\\«\»\‖");
}

#[test]
#[should_panic(expected = "head inside a selection")]
fn dsl_rejects_a_head_inside_a_selection() {
    parse("«a|b»");
}

#[test]
#[should_panic(expected = "nested «")]
fn dsl_rejects_nested_selections() {
    parse("«a«b»|»");
}

#[test]
#[should_panic(expected = "two heads in one selection")]
fn dsl_rejects_two_heads_in_one_selection() {
    parse("«|a|»");
}

#[test]
#[should_panic(expected = "bad escape")]
fn dsl_rejects_an_unknown_escape() {
    parse(r"\n|");
}
