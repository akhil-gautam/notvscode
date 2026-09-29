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
