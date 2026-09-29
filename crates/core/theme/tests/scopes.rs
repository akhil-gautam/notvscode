use nv_theme::{Rgba, Theme, known_captures, scopes_for_capture};

fn fg(t: &Theme, capture: &str) -> Option<Rgba> {
    t.style_for_capture(capture).foreground
}

#[test]
fn dark_modern_colours_captures_like_vs_code() {
    let t = Theme::dark_modern();
    let hex = |s| Rgba::parse(s);
    assert_eq!(fg(&t, "keyword"), hex("#569CD6"));
    assert_eq!(fg(&t, "keyword.control"), hex("#C586C0"));
    assert_eq!(fg(&t, "function"), hex("#DCDCAA"));
    assert_eq!(fg(&t, "function.macro"), hex("#DCDCAA"));
    assert_eq!(fg(&t, "string"), hex("#CE9178"));
    assert_eq!(fg(&t, "comment"), hex("#6A9955"));
    assert_eq!(fg(&t, "type"), hex("#4EC9B0"));
    assert_eq!(fg(&t, "number"), hex("#B5CEA8"));
    assert_eq!(fg(&t, "variable"), hex("#9CDCFE"));
    assert_eq!(fg(&t, "string.special.key"), hex("#9CDCFE"));
    assert_eq!(fg(&t, "constant"), hex("#4FC1FF"));
    assert_eq!(fg(&t, "boolean"), hex("#569CD6"));
    assert_eq!(
        fg(&t, "punctuation.bracket"),
        None,
        "falls back to editor.foreground"
    );
}

#[test]
fn dark_2026_overrides_apply() {
    let t = Theme::dark_2026();
    assert_eq!(fg(&t, "keyword"), Rgba::parse("#FF7B72"));
    assert_eq!(fg(&t, "string"), Rgba::parse("#A5D6FF"));
}

#[test]
fn every_capture_has_scopes_and_unknown_is_empty() {
    assert_eq!(known_captures().count(), 37);
    for c in known_captures() {
        assert!(!scopes_for_capture(c).is_empty(), "{c}");
    }
    assert!(scopes_for_capture("nope").is_empty());
    assert_eq!(
        Theme::dark_modern().style_for_capture("nope").foreground,
        None
    );
}
