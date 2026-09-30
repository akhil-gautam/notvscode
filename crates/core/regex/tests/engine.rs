//! The engine choice: `regex` first, `fancy-regex` only for syntax `regex` lacks.
use nv_regex::SearchRegex;

#[test]
fn plain_patterns_stay_on_the_linear_engine() {
    assert!(!SearchRegex::new("a+b", false).unwrap().is_fancy());
    assert!(SearchRegex::new("a(?=b)", false).unwrap().is_fancy());
    assert!(SearchRegex::new("(a)\\1", false).unwrap().is_fancy());
    // Too big for `regex` is not handed to the backtracker.
    assert!(SearchRegex::new("a{1000}{1000}", false).is_err());
    // Broken for both: `regex`'s message.
    let err = SearchRegex::new("(?<=a", false).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn both_engines_share_flags_and_group_access() {
    for source in ["^B(\\w)$", "^B(\\w)$(?!x)"] {
        let re = SearchRegex::new(source, true).unwrap();
        let hay = "bc\r\nBd\nbe";
        let found: Vec<_> = re.find_iter(hay).collect();
        assert_eq!(found, [0..2, 4..6, 7..9], "{source}");
        let caps: Vec<_> = re.captures_iter(hay).map(|c| c.strings()).collect();
        assert_eq!(caps[1], [Some("Bd".to_string()), Some("d".to_string())]);
        assert!(re.is_match("xx\nbq"));
    }
}

#[test]
fn a_backtracking_blowup_ends_the_matches_instead_of_hanging() {
    let re = SearchRegex::new("(a*)*b(?=c)", false).unwrap();
    let hay = "a".repeat(40);
    assert_eq!(re.find_iter(&hay).count(), 0);
    assert!(!re.is_match(&hay));
}
